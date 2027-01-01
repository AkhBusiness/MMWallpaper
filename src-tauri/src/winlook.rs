//! What a theme changes of Windows itself: the accent color, dark or light, the icons of This PC and
//! the Recycle Bin, the mouse pointers, and where the taskbar's buttons sit.
//!
//! All of it is kept by Windows in the registry of the person who is signed in, and Windows is told
//! afterwards to look again. Before the first change, everything that may be changed is written
//! down in a file, so that "Put everything back" can restore it.
//!
//! A copy of the app that was made for testing never touches any of this: it reads and writes a
//! place of its own in the registry instead, and tells Windows nothing. So a test changes nothing
//! on the PC it runs on.

use serde::{Deserialize, Serialize};
use std::path::Path;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_ANY},
        UI::{
            Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
            WindowsAndMessaging::{SendMessageTimeoutW, SystemParametersInfoW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETCURSORS, WM_SETTINGCHANGE},
        },
    },
};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const CURSORS: &str = r"Control Panel\Cursors";
const COMPUTER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\DefaultIcon";
const BIN: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon";
/// Where a test copy keeps what it would have changed.
const PRETEND: &str = r"Software\MMWallpaper-Test\Pretend\";

/// The mouse pointers that a theme can set, by the names Windows keeps them under.
pub const POINTERS: [&str; 15] = ["Arrow", "Help", "AppStarting", "Wait", "Crosshair", "IBeam", "NWPen", "No", "SizeNS", "SizeWE", "SizeNWSE", "SizeNESW", "SizeAll", "UpArrow", "Hand"];
/// The icons that a theme can set: the name a theme knows each by, and where Windows keeps it.
pub const ICONS: [(&str, &str, &str); 3] = [("computer", COMPUTER, ""), ("bin_empty", BIN, "empty"), ("bin_full", BIN, "full")];

/// Everything that may be changed, as the place and the name of each value.
fn all_places() -> Vec<(&'static str, &'static str)> {
    let mut all = vec![
        (PERSONALIZE, "AppsUseLightTheme"),
        (PERSONALIZE, "SystemUsesLightTheme"),
        (PERSONALIZE, "ColorPrevalence"),
        (DWM, "AccentColor"),
        (DWM, "ColorizationColor"),
        (DWM, "ColorizationAfterglow"),
        (ACCENT, "AccentColorMenu"),
        (ACCENT, "StartColorMenu"),
        (ACCENT, "AccentPalette"),
        (ADVANCED, "TaskbarAl"),
        (CURSORS, ""),
        (CURSORS, "Scheme Source"),
        (COMPUTER, ""),
        (BIN, ""),
        (BIN, "empty"),
        (BIN, "full"),
    ];
    all.extend(POINTERS.iter().map(|pointer| (CURSORS, *pointer)));
    all
}

/// One value of the registry.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Value {
    Number(u32),
    Text(String),
    /// Text in which names such as %SystemRoot% stand for folders.
    Long(String),
    Bytes(Vec<u8>),
}

/// What was in one place before the first theme: a value, or none.
#[derive(Serialize, Deserialize)]
struct Before {
    key: String,
    name: String,
    value: Option<Value>,
}

/// What Windows looks like now, as far as a theme can set it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Now {
    /// The accent color, as "#rrggbb".
    pub color: Option<String>,
    pub dark: bool,
    /// Where the taskbar's buttons sit: "left" or "middle".
    pub taskbar: &'static str,
}

/// Which parts were changed, so that Windows is told to look again at just those.
#[derive(Default, Clone, Copy)]
pub struct Told {
    pub colors: bool,
    pub icons: bool,
    pub pointers: bool,
    pub taskbar: bool,
}

/// The look of Windows: the real one, or the pretended one of a test copy.
pub struct Windows {
    pretend: bool,
}

impl Windows {
    pub fn new(pretend: bool) -> Self {
        Self { pretend }
    }

    pub fn is_pretend(&self) -> bool {
        self.pretend
    }

    fn key(&self, key: &str) -> HSTRING {
        HSTRING::from(if self.pretend { format!("{PRETEND}{key}") } else { key.to_string() })
    }

    pub fn get(&self, key: &str, name: &str) -> Option<Value> {
        let (key, name) = (self.key(key), HSTRING::from(name));
        let mut kind = REG_VALUE_TYPE(0);
        let mut data = vec![0u8; 2048];
        let mut size = data.len() as u32;
        // SAFETY: the sizes given are those of the buffers.
        let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_ANY | RRF_NOEXPAND, Some(&mut kind), Some(data.as_mut_ptr().cast()), Some(&mut size)) };
        if read.is_err() {
            return None;
        }
        data.truncate(size as usize);
        let text = || {
            let units: Vec<u16> = data.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
        };
        match kind {
            REG_DWORD if data.len() >= 4 => Some(Value::Number(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))),
            REG_SZ => Some(Value::Text(text())),
            REG_EXPAND_SZ => Some(Value::Long(text())),
            REG_BINARY => Some(Value::Bytes(data)),
            _ => None,
        }
    }

    pub fn set(&self, key: &str, name: &str, value: &Value) -> bool {
        let (key, name) = (self.key(key), HSTRING::from(name));
        let wide = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(|unit| unit.to_le_bytes()).collect() };
        let (kind, data) = match value {
            Value::Number(number) => (REG_DWORD, number.to_le_bytes().to_vec()),
            Value::Text(text) => (REG_SZ, wide(text)),
            Value::Long(text) => (REG_EXPAND_SZ, wide(text)),
            Value::Bytes(bytes) => (REG_BINARY, bytes.clone()),
        };
        // SAFETY: the size given is that of the data.
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, kind.0, Some(data.as_ptr().cast()), data.len() as u32).is_ok() }
    }

    fn remove(&self, key: &str, name: &str) {
        // SAFETY: a value that is not there only makes the call fail.
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &self.key(key), &HSTRING::from(name));
        }
    }

    fn number(&self, key: &str, name: &str) -> Option<u32> {
        match self.get(key, name) {
            Some(Value::Number(number)) => Some(number),
            _ => None,
        }
    }

    fn text(&self, key: &str, name: &str) -> Option<String> {
        match self.get(key, name) {
            Some(Value::Text(text) | Value::Long(text)) => Some(text),
            _ => None,
        }
    }

    pub fn now(&self) -> Now {
        // Windows writes the color as alpha, blue, green, red.
        let color = self.number(DWM, "AccentColor").map(|color| format!("#{:02x}{:02x}{:02x}", color & 0xff, (color >> 8) & 0xff, (color >> 16) & 0xff));
        Now {
            color,
            dark: self.number(PERSONALIZE, "AppsUseLightTheme") == Some(0),
            // Without a word about it, Windows 11 puts them in the middle.
            taskbar: if self.number(ADVANCED, "TaskbarAl") == Some(0) { "left" } else { "middle" },
        }
    }

    /// The icon that Windows shows now for one of `ICONS`, as it is written there. Nothing when
    /// Windows uses its own.
    pub fn icon(&self, which: &str) -> Option<String> {
        let (_, key, name) = ICONS.iter().find(|(known, _, _)| *known == which)?;
        self.text(key, name).filter(|text| !text.is_empty())
    }

    /// The pointer that Windows shows now for one of `POINTERS`, as it is written there.
    pub fn pointer(&self, which: &str) -> Option<String> {
        self.text(CURSORS, which)
    }

    pub fn set_dark(&self, dark: bool) {
        let light = Value::Number(u32::from(!dark));
        self.set(PERSONALIZE, "AppsUseLightTheme", &light);
        self.set(PERSONALIZE, "SystemUsesLightTheme", &light);
    }

    /// Sets the accent color, also for the Start menu and the taskbar. Windows keeps the color in
    /// several places: as it is, and in lighter and darker shades.
    pub fn set_color(&self, color: [u8; 3]) {
        let [red, green, blue] = color;
        let mixed = |with: u8, part: f32| color.map(|one| (one as f32 + (with as f32 - one as f32) * part).round() as u8);
        // From the lightest to the darkest, the color itself in the middle.
        let shades = [mixed(255, 0.6), mixed(255, 0.4), mixed(255, 0.2), color, mixed(0, 0.2), mixed(0, 0.4), mixed(0, 0.6), mixed(0, 0.75)];
        let backwards = |shade: [u8; 3]| 0xff00_0000 | (shade[2] as u32) << 16 | (shade[1] as u32) << 8 | shade[0] as u32;
        let forwards = 0xc400_0000 | (red as u32) << 16 | (green as u32) << 8 | blue as u32;
        self.set(DWM, "AccentColor", &Value::Number(backwards(color)));
        self.set(DWM, "ColorizationColor", &Value::Number(forwards));
        self.set(DWM, "ColorizationAfterglow", &Value::Number(forwards));
        self.set(ACCENT, "AccentColorMenu", &Value::Number(backwards(color)));
        self.set(ACCENT, "StartColorMenu", &Value::Number(backwards(shades[4])));
        self.set(ACCENT, "AccentPalette", &Value::Bytes(shades.iter().flat_map(|shade| [shade[0], shade[1], shade[2], 0xff]).collect()));
        // The Start menu and the taskbar take the color too. Windows itself shows it only in dark mode.
        self.set(PERSONALIZE, "ColorPrevalence", &Value::Number(1));
    }

    pub fn set_taskbar(&self, middle: bool) {
        self.set(ADVANCED, "TaskbarAl", &Value::Number(u32::from(middle)));
    }

    /// Sets one of `ICONS` to what is written here: a file, or one of Windows' own.
    pub fn set_icon(&self, which: &str, written: &str) {
        if let Some((_, key, name)) = ICONS.iter().find(|(known, _, _)| *known == which) {
            self.set(key, name, &Value::Long(written.to_string()));
        }
    }

    /// Sets one of `POINTERS` to what is written here: a file, or nothing for Windows' own.
    pub fn set_pointer(&self, which: &str, written: &str) {
        if POINTERS.contains(&which) {
            self.set(CURSORS, which, &Value::Long(written.to_string()));
            // The pointers are no longer one of Windows' own sets.
            self.set(CURSORS, "", &Value::Text("MMWallpaper".into()));
            self.set(CURSORS, "Scheme Source", &Value::Number(1));
        }
    }

    /// Tells Windows to look again at what was changed. A test copy tells nothing.
    pub fn tell(&self, told: Told) {
        if self.pretend {
            return;
        }
        let everybody = |about: PCWSTR| {
            // SAFETY: the text lives longer than the call, which waits for every window or gives up on it.
            unsafe {
                let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(about.as_ptr() as isize), SMTO_ABORTIFHUNG, 300, None);
            }
        };
        if told.colors {
            everybody(w!("ImmersiveColorSet"));
        }
        if told.taskbar {
            everybody(w!("TraySettings"));
        }
        // SAFETY: both calls take no memory of ours.
        unsafe {
            if told.icons {
                SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            }
            if told.pointers {
                let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
            }
        }
    }

    /// Writes down everything that may be changed, unless that was done before. Says whether it is written down.
    pub fn keep_before(&self, file: &Path) -> bool {
        if file.is_file() {
            return true;
        }
        let before: Vec<Before> = all_places().into_iter().map(|(key, name)| Before { key: key.into(), name: name.into(), value: self.get(key, name) }).collect();
        serde_json::to_string_pretty(&before).ok().is_some_and(|text| std::fs::write(file, text).is_ok())
    }

    /// Puts everything back as it was written down, and forgets what was written down. Says whether
    /// there was anything to put back.
    pub fn put_back(&self, file: &Path) -> bool {
        let Some(before) = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<Vec<Before>>(&text).ok()) else { return false };
        let known = all_places();
        for place in before.iter().filter(|place| known.contains(&(place.key.as_str(), place.name.as_str()))) {
            match &place.value {
                Some(value) => {
                    self.set(&place.key, &place.name, value);
                }
                None => self.remove(&place.key, &place.name),
            }
        }
        let _ = std::fs::remove_file(file);
        self.tell(Told { colors: true, icons: true, pointers: true, taskbar: true });
        true
    }
}

/// A color written as "#rrggbb", as its three parts.
pub fn color(written: &str) -> Option<[u8; 3]> {
    let digits = written.strip_prefix('#').filter(|digits| digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()))?;
    let part = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// Whether what is written names one of Windows' own icons or pointers: nothing at all, or a file
/// in Windows' own folder. A theme from somebody else may name nothing else, so that it can't make
/// Windows fetch a file from another computer.
pub fn is_windows_own(written: &str) -> bool {
    if written.is_empty() {
        return true;
    }
    let lower = written.to_lowercase();
    let inside = lower.strip_prefix(r"%systemroot%\").or_else(|| lower.strip_prefix(r"%windir%\"));
    inside.is_some_and(|rest| !rest.contains("..") && !rest.contains('%') && rest.chars().all(|letter| letter.is_ascii_alphanumeric() || " _-.\\,".contains(letter)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_windows_own_files_are_told_apart() {
        assert_eq!(color("#ff8000"), Some([255, 128, 0]));
        assert_eq!(color("ff8000"), None);
        assert_eq!(color("#ff80"), None);
        assert_eq!(color("#gg8000"), None);
        assert!(is_windows_own(""));
        assert!(is_windows_own(r"%SystemRoot%\cursors\aero_arrow.cur"));
        assert!(is_windows_own(r"%SystemRoot%\System32\imageres.dll,-109"));
        assert!(!is_windows_own(r"\\somewhere\share\arrow.cur"));
        assert!(!is_windows_own(r"C:\Users\me\arrow.cur"));
        assert!(!is_windows_own(r"%SystemRoot%\..\..\arrow.cur"));
        assert!(!is_windows_own(r"%SystemRoot%\%TEMP%\arrow.cur"));
    }

    /// The pretended Windows of a test copy: what is set is read back, and "put back" restores it.
    /// Nothing of the real Windows is read or written here.
    #[test]
    fn a_pretended_windows_is_changed_and_put_back() {
        let windows = Windows::new(true);
        let file = std::env::temp_dir().join(format!("mmwallpaper-before-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        // How it starts: light, a blue accent, buttons in the middle, one pointer of Windows' own.
        windows.set_dark(false);
        windows.set_color([0, 120, 215]);
        windows.set_taskbar(true);
        windows.set(CURSORS, "Arrow", &Value::Long(r"%SystemRoot%\cursors\aero_arrow.cur".into()));
        windows.remove(CURSORS, "Hand");
        windows.remove(COMPUTER, "");
        let start = windows.now();
        assert_eq!(start, Now { color: Some("#0078d7".into()), dark: false, taskbar: "middle" });

        assert!(windows.keep_before(&file));
        windows.set_dark(true);
        windows.set_color([255, 128, 0]);
        windows.set_taskbar(false);
        windows.set_icon("computer", r"C:\themes\pc.ico");
        windows.set_pointer("Arrow", r"C:\themes\arrow.cur");
        windows.set_pointer("Hand", r"C:\themes\hand.cur");
        windows.set_pointer("Nothing", r"C:\themes\x.cur");
        assert_eq!(windows.now(), Now { color: Some("#ff8000".into()), dark: true, taskbar: "left" });
        assert_eq!(windows.icon("computer").as_deref(), Some(r"C:\themes\pc.ico"));
        assert_eq!(windows.pointer("Hand").as_deref(), Some(r"C:\themes\hand.cur"));
        assert_eq!(windows.pointer("Nothing"), None);
        // The shades: eight of them, the color itself the fourth.
        let Some(Value::Bytes(shades)) = windows.get(ACCENT, "AccentPalette") else { panic!("no shades") };
        assert_eq!((shades.len(), &shades[12..16]), (32, [255u8, 128, 0, 255].as_slice()));
        // Written down only once: a second theme does not overwrite what was there at first.
        assert!(windows.keep_before(&file));

        assert!(windows.put_back(&file));
        assert_eq!(windows.now(), start);
        assert_eq!(windows.pointer("Arrow").as_deref(), Some(r"%SystemRoot%\cursors\aero_arrow.cur"));
        assert_eq!((windows.pointer("Hand"), windows.icon("computer")), (None, None));
        assert!(!file.exists() && !windows.put_back(&file));
    }
}
