//! Small pictures of the videos, for the list of wallpapers.
//!
//! Windows makes them, as it does for Explorer. Each one is kept as a JPEG file, so that it is made only once.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{GENERIC_WRITE, SIZE},
        Graphics::{
            Gdi::{DeleteObject, HPALETTE},
            Imaging::{
                CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, IWICImagingFactory, WICBitmapEncoderNoCache, WICBitmapIgnoreAlpha,
            },
        },
        System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
        UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY},
    },
};

/// The size asked for. Windows keeps the video's shape inside it.
const SIZE_ASKED: SIZE = SIZE { cx: 320, cy: 180 };

/// Where the picture of this file is kept. A changed file gets a new picture.
pub fn kept(file: &Path, folder: &Path) -> PathBuf {
    let mut hash = DefaultHasher::new();
    file.hash(&mut hash);
    if let Ok(about) = fs::metadata(file) {
        about.len().hash(&mut hash);
        about.modified().ok().hash(&mut hash);
    }
    folder.join(format!("{:016x}.jpg", hash.finish()))
}

/// The picture of a video as a JPEG, or nothing when Windows has none for it.
pub fn jpeg(file: &Path, folder: &Path) -> Option<Vec<u8>> {
    let kept = kept(file, folder);
    if let Ok(bytes) = fs::read(&kept) {
        return Some(bytes);
    }
    fs::create_dir_all(folder).ok()?;
    let new = kept.with_extension("new");
    // SAFETY: everything made here is dropped before the thread gives up its use of COM.
    let made = unsafe {
        let mine = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let made = make(file, &new);
        if mine {
            CoUninitialize();
        }
        made
    };
    if made.is_err() {
        let _ = fs::remove_file(&new);
        return None;
    }
    fs::rename(&new, &kept).ok()?;
    fs::read(&kept).ok()
}

unsafe fn make(file: &Path, to: &Path) -> windows::core::Result<()> {
    let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(file), None)?;
    let picture = item.GetImage(SIZE_ASKED, SIIGBF_THUMBNAILONLY)?;
    let written = (|| {
        let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let source = imaging.CreateBitmapFromHBITMAP(picture, HPALETTE::default(), WICBitmapIgnoreAlpha)?;
        let stream = imaging.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(to), GENERIC_WRITE.0)?;
        let encoder = imaging.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.WriteSource(&source, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
        // The file is closed when these are dropped, at the end of this block.
    })();
    let _ = DeleteObject(picture.into());
    written
}

/// Deletes the kept picture of a file that left the list.
pub fn forget(file: &Path, folder: &Path) {
    let _ = fs::remove_file(kept(file, folder));
}
