//! Listens to what the PC plays and turns it into the heights of the sound bars.
//!
//! Windows hands out a copy of everything that goes to the speakers. Nothing is recorded or kept: each
//! look takes the last few hundredths of a second and only measures how loud the low, middle and high
//! tones are.

use std::f32::consts::PI;
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::E_FAIL,
        Media::Audio::{
            eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK, Endpoints::IAudioEndpointVolume, WAVEFORMATEXTENSIBLE,
        },
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
    },
};

/// How many bars there are.
pub const BARS: usize = 40;
/// How many samples one look takes. A power of two.
const LOOK: usize = 1024;
/// The lowest and the highest tone that the bars show, in hertz.
const TONES: (f32, f32) = (50.0, 16000.0);

/// The height of each bar, from 0 to 1, for a piece of sound. `rate` is its samples per second, and
/// `louder` is how many decibels the sound is to be counted louder than it is.
pub fn heights(sound: &[f32], rate: f32, louder: f32) -> [f32; BARS] {
    let mut real = [0f32; LOOK];
    let mut other = [0f32; LOOK];
    // Faded in and out, so that the cut at both ends does not sound like a click.
    for (i, sample) in sound.iter().take(LOOK).enumerate() {
        real[i] = sample * (0.5 - 0.5 * (2.0 * PI * i as f32 / (LOOK - 1) as f32).cos());
    }
    split_into_tones(&mut real, &mut other);

    let step = rate / LOOK as f32; // hertz from one tone to the next
    let edge = |bar: usize| TONES.0 * (TONES.1 / TONES.0).powf(bar as f32 / BARS as f32);
    let mut heights = [0f32; BARS];
    for (bar, height) in heights.iter_mut().enumerate() {
        let first = ((edge(bar) / step) as usize).clamp(1, LOOK / 2 - 1);
        let last = ((edge(bar + 1) / step).ceil() as usize).clamp(first + 1, LOOK / 2);
        let loudest = (first..last).map(|i| (real[i] * real[i] + other[i] * other[i]).sqrt()).fold(0f32, f32::max);
        // 1 is a tone as loud as sound can be. Counted in decibels, as ears do.
        let decibels = 20.0 * (loudest / (LOOK as f32 / 4.0) + 1e-7).log10();
        // Music has less in its high tones, so they get a little help to show at all.
        let help = 3.0 * (edge(bar).max(100.0) / 1000.0).log2();
        *height = ((decibels + louder + help + 60.0) / 60.0).clamp(0.0, 1.0);
    }
    heights
}

/// The fast Fourier transform: says how much of each tone is in the samples. The length is a power of two.
fn split_into_tones(real: &mut [f32], other: &mut [f32]) {
    let count = real.len();
    let mut j = 0;
    for i in 1..count {
        let mut bit = count >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            real.swap(i, j);
            other.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= count {
        let angle = -2.0 * PI / size as f32;
        let (turn_real, turn_other) = (angle.cos(), angle.sin());
        for start in (0..count).step_by(size) {
            let (mut now_real, mut now_other) = (1f32, 0f32);
            for k in 0..size / 2 {
                let (a, b) = (start + k, start + k + size / 2);
                let (part_real, part_other) = (real[b] * now_real - other[b] * now_other, real[b] * now_other + other[b] * now_real);
                real[b] = real[a] - part_real;
                other[b] = other[a] - part_other;
                real[a] += part_real;
                other[a] += part_other;
                (now_real, now_other) = (now_real * turn_real - now_other * turn_other, now_real * turn_other + now_other * turn_real);
            }
        }
        size <<= 1;
    }
}

/// How the samples are written.
#[derive(Clone, Copy, PartialEq)]
enum Samples {
    Float,
    Whole16,
    /// A kind that is not read. The bars then stay at rest.
    Other,
}

/// Hears what the PC's usual sound device plays.
pub struct Listener {
    devices: IMMDeviceEnumerator,
    /// Windows' name for the device, to notice when another one becomes the usual one.
    device: String,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    /// The device's volume knob, where the device lets it be read.
    knob: Option<IAudioEndpointVolume>,
    /// How many decibels the volume takes away from what is heard here.
    turned_down: f32,
    samples: Samples,
    channels: usize,
    bytes: usize,
    rate: f32,
    /// The newest samples, all channels mixed into one.
    heard: Vec<f32>,
    /// How many looks in a row brought nothing new: nothing is playing.
    quiet: u32,
    looks: u32,
}

unsafe fn usual_device(devices: &IMMDeviceEnumerator) -> windows::core::Result<(windows::Win32::Media::Audio::IMMDevice, String)> {
    let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let name: PWSTR = device.GetId()?;
    let text = name.to_string().unwrap_or_default();
    CoTaskMemFree(Some(name.0.cast()));
    Ok((device, text))
}

impl Listener {
    pub unsafe fn open() -> windows::core::Result<Self> {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (device, name) = usual_device(&devices)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        // A fifth of a second of room, in units of 100 nanoseconds.
        let started = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, format, None);
        let about = format.read_unaligned();
        let (tag, bits) = (about.wFormatTag, about.wBitsPerSample);
        // The longer form says in its own field what the short form says in its tag: 1 for whole numbers, 3 for floats.
        let kind = if tag == 0xFFFE { format.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned().SubFormat.data1 } else { tag as u32 };
        CoTaskMemFree(Some(format.cast()));
        started?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        Ok(Self {
            devices,
            device: name,
            client,
            capture,
            knob: device.Activate(CLSCTX_ALL, None).ok(),
            turned_down: 0.0,
            samples: match (kind, bits) {
                (3, 32) => Samples::Float,
                (1, 16) => Samples::Whole16,
                _ => Samples::Other,
            },
            channels: about.nChannels.max(1) as usize,
            bytes: about.nBlockAlign.max(1) as usize,
            rate: about.nSamplesPerSec as f32,
            heard: Vec::with_capacity(LOOK * 4),
            quiet: 0,
            looks: 0,
        })
    }

    /// The heights of the bars for what was played since the last look. An error means that the device is
    /// gone or no longer the usual one, and that listening has to start again.
    pub unsafe fn look(&mut self) -> windows::core::Result<[f32; BARS]> {
        if self.looks % 64 == 0 && usual_device(&self.devices)?.1 != self.device {
            return Err(E_FAIL.into());
        }
        if self.looks % 16 == 0 {
            self.turned_down = self.knob.as_ref().map_or(0.0, |knob| turned_down(knob));
        }
        self.looks += 1;
        let mut new = false;
        while self.capture.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
            self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            const SILENT: u32 = 2;
            for frame in 0..frames as usize {
                let mut sum = 0f32;
                if flags & SILENT == 0 {
                    let at = data.add(frame * self.bytes);
                    for channel in 0..self.channels {
                        sum += match self.samples {
                            Samples::Float => at.cast::<f32>().add(channel).read_unaligned(),
                            Samples::Whole16 => at.cast::<i16>().add(channel).read_unaligned() as f32 / 32768.0,
                            Samples::Other => 0.0,
                        };
                    }
                }
                self.heard.push(sum / self.channels as f32);
            }
            self.capture.ReleaseBuffer(frames)?;
            new |= frames > 0;
        }
        if self.heard.len() > LOOK {
            self.heard.drain(..self.heard.len() - LOOK);
        }
        // Windows sends nothing at all while nothing plays.
        self.quiet = if new { 0 } else { self.quiet + 1 };
        if self.quiet > 3 {
            self.heard.clear();
        }
        if self.heard.len() < LOOK {
            return Ok([0.0; BARS]);
        }
        Ok(heights(&self.heard, self.rate, self.turned_down))
    }
}

/// How many decibels the PC's volume takes away from what is heard here. On most PCs the volume is
/// turned down before the sound can be heard by this app, so the bars would shrink with the volume.
/// Where the device turns it down itself, afterwards, nothing is taken away.
unsafe fn turned_down(knob: &IAudioEndpointVolume) -> f32 {
    const DEVICE_HAS_ITS_OWN_VOLUME: u32 = 1;
    if knob.QueryHardwareSupport().is_ok_and(|can| can & DEVICE_HAS_ITS_OWN_VOLUME != 0) {
        return 0.0;
    }
    // The volume is given in decibels below "full", so it is zero or less. Never more than 40 is made up for.
    knob.GetMasterVolumeLevel().map_or(0.0, |level| (-level).clamp(0.0, 40.0))
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: on the thread that made it.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_raises_its_own_bar() {
        let rate = 48000.0;
        let tone: Vec<f32> = (0..LOOK).map(|i| 0.5 * (2.0 * PI * 1000.0 * i as f32 / rate).sin()).collect();
        let heights = heights(&tone, rate, 0.0);
        let highest = (0..BARS).max_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap();
        // 1000 hertz is a little over half of the way from 50 to 16000, counted the way the bars are.
        assert_eq!(highest, 20, "{heights:?}");
        assert!(heights[highest] > 0.85, "{heights:?}");
        assert!(heights[2] < 0.1 && heights[BARS - 2] < 0.1, "{heights:?}");
        assert_eq!(super::heights(&[0.0; LOOK], rate, 0.0), [0.0; BARS]);
        // A tone that the volume has turned down by 20 decibels is counted as loud as it was.
        let quiet: Vec<f32> = tone.iter().map(|sample| sample / 10.0).collect();
        assert!((super::heights(&quiet, rate, 20.0)[highest] - heights[highest]).abs() < 0.01);
    }

    /// Not a check: listens to this PC for three seconds and prints the highest bar of each half second. Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn prints_what_is_heard() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut listener = Listener::open().expect("no sound device");
            println!("samples: {} a second, {} channels, readable: {}", listener.rate, listener.channels, listener.samples != Samples::Other);
            for _ in 0..6 {
                let mut highest = 0f32;
                for _ in 0..15 {
                    std::thread::sleep(std::time::Duration::from_millis(33));
                    highest = listener.look().expect("the device went away").iter().copied().fold(highest, f32::max);
                }
                println!("highest bar: {highest:.2}");
            }
        }
    }
}
