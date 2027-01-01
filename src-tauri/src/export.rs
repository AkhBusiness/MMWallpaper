//! Saves a picture or a scene as it moves: as a video (MP4), or as a GIF that plays again and again.
//!
//! The graphics card draws each picture of it without any window, and Windows' own parts write the
//! file: Media Foundation the video, the Imaging Component the GIF. Nothing else is needed.

use crate::scene::{self, How};
use std::path::Path;
use windows::{
    core::{w, Result, GUID, HSTRING},
    Win32::{
        Foundation::GENERIC_WRITE,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatGif, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat8bppIndexed, IWICBitmapEncoder, IWICImagingFactory,
            WICBitmapDitherTypeErrorDiffusion, WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom,
        },
        Media::MediaFoundation::{
            IMFSinkWriter, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Video, MFShutdown, MFStartup,
            MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive, MFSTARTUP_FULL, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
            MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_VERSION,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize,
                StructuredStorage::{CAUB, PROPVARIANT},
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
            },
            Variant::{VARENUM, VT_UI1, VT_UI2, VT_VECTOR},
        },
    },
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Video,
    Gif,
}

/// The size of the pictures and how many there are for each second. A GIF is small, and shows a
/// picture every eight hundredths of a second, because a large or fast one makes a very big file.
const VIDEO: ((u32, u32), u32) = ((1920, 1080), 30);
const GIF: ((u32, u32), u16) = ((480, 270), 8);

/// Saves `seconds` of the picture or scene in `file` into `to`. `progress` is told how many of its
/// pictures are done, and of how many. A file that could not be finished is deleted again.
pub fn save(file: &Path, how: How, to: &Path, kind: Kind, seconds: u32, mut progress: impl FnMut(u32, u32)) -> std::result::Result<(), ()> {
    // SAFETY: everything made here is used and dropped on this thread, before it gives up its use of COM.
    let saved = unsafe {
        let mine = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let saved = match kind {
            Kind::Video => {
                let (size, rate) = VIDEO;
                let frames = seconds.clamp(1, 60) * rate;
                let mut saved = Err(());
                if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() {
                    if let Ok(video) = Video::new(to, size, rate) {
                        let drawn = scene::render(file, how, size, frames, rate as f32, |frame, pixels| {
                            progress(frame + 1, frames);
                            video.add(frame, pixels).is_ok()
                        });
                        saved = drawn.and_then(|_| video.writer.Finalize().map_err(|_| ()));
                    }
                    let _ = MFShutdown();
                }
                saved
            }
            Kind::Gif => {
                let (size, hundredths) = GIF;
                let rate = 100.0 / hundredths as f32;
                let frames = (seconds.clamp(1, 15) as f32 * rate) as u32;
                match Gif::new(to) {
                    Ok(gif) => {
                        let drawn = scene::render(file, how, size, frames, rate, |frame, pixels| {
                            progress(frame + 1, frames);
                            gif.add(pixels, size, hundredths).is_ok()
                        });
                        drawn.and_then(|_| gif.encoder.Commit().map_err(|_| ()))
                    }
                    Err(_) => Err(()),
                }
            }
        };
        if mine {
            CoUninitialize();
        }
        saved
    };
    if saved.is_err() {
        let _ = std::fs::remove_file(to);
    }
    saved
}

/// Two numbers in one, as Media Foundation wants a size or a rate.
fn pair(first: u32, second: u32) -> u64 {
    (first as u64) << 32 | second as u64
}

struct Video {
    writer: IMFSinkWriter,
    stream: u32,
    size: (u32, u32),
    rate: u32,
}

impl Video {
    unsafe fn new(to: &Path, size: (u32, u32), rate: u32) -> Result<Self> {
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(to), None, None)?;
        let kind = |format: &GUID| -> Result<_> {
            let kind = MFCreateMediaType()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, format)?;
            kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(size.0, size.1))?;
            kind.SetUINT64(&MF_MT_FRAME_RATE, pair(rate, 1))?;
            kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            Ok(kind)
        };
        // What is written: H.264, which every player knows, at a rate that keeps rain and snow sharp.
        let written = kind(&MFVideoFormat_H264)?;
        written.SetUINT32(&MF_MT_AVG_BITRATE, 12_000_000)?;
        let stream = writer.AddStream(&written)?;
        // What is handed over: plain pictures, with the top row first.
        let given = kind(&MFVideoFormat_RGB32)?;
        given.SetUINT32(&MF_MT_DEFAULT_STRIDE, size.0 * 4)?;
        writer.SetInputMediaType(stream, &given, None)?;
        writer.BeginWriting()?;
        Ok(Self { writer, stream, size, rate })
    }

    unsafe fn add(&self, frame: u32, pixels: &[u8]) -> Result<()> {
        let length = self.size.0 * self.size.1 * 4;
        let buffer = MFCreateMemoryBuffer(length)?;
        let mut at = std::ptr::null_mut();
        buffer.Lock(&mut at, None, None)?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), at, (length as usize).min(pixels.len()));
        buffer.Unlock()?;
        buffer.SetCurrentLength(length)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        // Times are counted in ten-millionths of a second.
        sample.SetSampleTime(frame as i64 * 10_000_000 / self.rate as i64)?;
        sample.SetSampleDuration(10_000_000 / self.rate as i64)?;
        self.writer.WriteSample(self.stream, &sample)
    }
}

struct Gif {
    imaging: IWICImagingFactory,
    encoder: IWICBitmapEncoder,
}

impl Gif {
    unsafe fn new(to: &Path) -> Result<Self> {
        let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = imaging.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(to), GENERIC_WRITE.0)?;
        let encoder = imaging.CreateEncoder(&GUID_ContainerFormatGif, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        // The note that makes it play again and again, without end.
        let about = encoder.GetMetadataQueryWriter()?;
        let (mut name, mut times) = (*b"NETSCAPE2.0", [3u8, 1, 0, 0, 0]);
        // The values point into this function's own memory, so Windows must never be asked to free them.
        let (name, times) = (std::mem::ManuallyDrop::new(bytes(&mut name)), std::mem::ManuallyDrop::new(bytes(&mut times)));
        about.SetMetadataByName(w!("/appext/application"), &*name)?;
        about.SetMetadataByName(w!("/appext/data"), &*times)?;
        Ok(Self { imaging, encoder })
    }

    /// Adds one picture, which stays for so many hundredths of a second.
    unsafe fn add(&self, pixels: &[u8], size: (u32, u32), hundredths: u16) -> Result<()> {
        let picture = self.imaging.CreateBitmapFromMemory(size.0, size.1, &GUID_WICPixelFormat32bppBGRA, size.0 * 4, pixels)?;
        // A GIF has only 256 colors for each picture: the best ones for this picture are chosen.
        let colors = self.imaging.CreatePalette()?;
        colors.InitializeFromBitmap(&picture, 256, false)?;
        let few = self.imaging.CreateFormatConverter()?;
        few.Initialize(&picture, &GUID_WICPixelFormat8bppIndexed, WICBitmapDitherTypeErrorDiffusion, &colors, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut frame = None;
        self.encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        let mut stays = PROPVARIANT::default();
        (*stays.Anonymous.Anonymous).vt = VT_UI2;
        (*stays.Anonymous.Anonymous).Anonymous.uiVal = hundredths;
        frame.GetMetadataQueryWriter()?.SetMetadataByName(w!("/grctlext/Delay"), &stays)?;
        frame.WriteSource(&few, std::ptr::null())?;
        frame.Commit()
    }
}

/// A row of bytes as the Imaging Component wants a note's value. It points into `data`, which must outlive it.
unsafe fn bytes(data: &mut [u8]) -> PROPVARIANT {
    let mut value = PROPVARIANT::default();
    (*value.Anonymous.Anonymous).vt = VARENUM(VT_UI1.0 | VT_VECTOR.0);
    (*value.Anonymous.Anonymous).Anonymous.caub = CAUB { cElems: data.len() as u32, pElems: data.as_mut_ptr() };
    value
}

/// Writes one picture as a PNG, from rows of blue, green, red and alpha. Only the tests use it, to look at what was drawn.
#[cfg(test)]
pub unsafe fn png(to: &Path, pixels: &[u8], size: (u32, u32)) -> Result<()> {
    use windows::Win32::Graphics::Imaging::GUID_ContainerFormatPng;
    let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let stream = imaging.CreateStream()?;
    stream.InitializeFromFilename(&HSTRING::from(to), GENERIC_WRITE.0)?;
    let encoder = imaging.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let mut frame = None;
    encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
    let frame = frame.ok_or_else(windows::core::Error::empty)?;
    frame.Initialize(None)?;
    frame.WriteSource(&imaging.CreateBitmapFromMemory(size.0, size.1, &GUID_WICPixelFormat32bppBGRA, size.0 * 4, pixels)?, std::ptr::null())?;
    frame.Commit()?;
    encoder.Commit()
}
