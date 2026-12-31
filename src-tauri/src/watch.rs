//! Notices what should hold the videos still, and which screens are connected. Looks once a second.

use crate::wallpaper::{self, Screen};
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Media::Audio::{
            eConsole, eRender, Endpoints::IAudioMeterInformation, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        },
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
            LibraryLoader::GetModuleHandleW,
            Power::{GetSystemPowerStatus, RegisterPowerSettingNotification, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS},
            RemoteDesktop::{
                WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
            },
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClassNameW, GetMessageW, GetWindowLongW, GetWindowRect,
            GetWindowThreadProcessId,
            IsIconic, IsWindowVisible, IsZoomed, RegisterClassW, SetTimer, DEVICE_NOTIFY_WINDOW_HANDLE, GWL_EXSTYLE, HWND_MESSAGE, MSG,
            PBT_POWERSETTINGCHANGE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_POWERBROADCAST, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TRANSPARENT,
        },
    },
};

/// What was found at one look.
#[derive(Clone, Default, PartialEq)]
pub struct Seen {
    pub screens: Vec<Screen>,
    /// A game or another app fills a whole screen.
    pub full_screen: bool,
    /// The screens that a maximized window covers, by `id`.
    pub covered: Vec<String>,
    /// A laptop that is not plugged in.
    pub battery: bool,
    /// The screens are off, or the PC is locked.
    pub away: bool,
    /// Of the programs that were asked about, those that are open now.
    pub open: Vec<String>,
    /// And those of them that make sound now.
    pub sounding: Vec<String>,
}

/// The programs to look for, by the names of their files in small letters, and whether it matters which of them make sound.
static ASKED_ABOUT: Mutex<(Vec<String>, bool)> = Mutex::new((Vec::new(), false));

/// When each program was last heard. Music has short silences, so a program counts as making sound for a few seconds more.
static LAST_HEARD: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
const STILL_SOUNDING: Duration = Duration::from_secs(4);

/// Says which programs to look for from now on. Nothing is looked up while the list is empty.
pub fn look_for(programs: Vec<String>, sound: bool) {
    *ASKED_ABOUT.lock().unwrap() = (programs, sound);
}

/// For testing: windows are not looked at, as if nothing covered the desktop. Only a test copy can set it.
pub static SEES_NO_WINDOWS: AtomicBool = AtomicBool::new(false);

/// Windows tells when the screens go off and on, instead of being asked.
static SCREENS_OFF: AtomicBool = AtomicBool::new(false);

/// Reports what is seen, at the start and each time it changes.
pub fn start(report: impl Fn(Seen) + Send + 'static) {
    let _ = thread::Builder::new().name("watch".into()).spawn(move || {
        // SAFETY: the window is made, used and left on this thread, which runs as long as the app.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let class = w!("MMWallpaper.Watch");
            let module = GetModuleHandleW(None).unwrap_or_default();
            let _ = RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: class, ..Default::default() });
            // A window that is never shown, only to be told things and to have a timer.
            let window = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module.into()), None);
            if let Ok(window) = window {
                let _ = RegisterPowerSettingNotification(HANDLE(window.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
                SetTimer(Some(window), 1, 1000, None);
            }
            let mut last = None;
            let mut message = MSG::default();
            loop {
                let now = look();
                if last.as_ref() != Some(&now) {
                    last = Some(now.clone());
                    report(now);
                }
                // Comes back at each tick of the timer.
                if GetMessageW(&mut message, None, 0, 0).0 <= 0 {
                    break;
                }
                DispatchMessageW(&message);
            }
        }
    });
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_POWERBROADCAST && wparam.0 as u32 == PBT_POWERSETTINGCHANGE && lparam.0 != 0 {
        let setting = &*(lparam.0 as *const POWERBROADCAST_SETTING);
        if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
            SCREENS_OFF.store(setting.Data[0] == 0, Ordering::Relaxed);
        }
    }
    DefWindowProcW(window, message, wparam, lparam)
}

unsafe fn look() -> Seen {
    let mut seen = Seen {
        screens: wallpaper::screens(),
        battery: on_battery(),
        away: SCREENS_OFF.load(Ordering::Relaxed) || locked(),
        ..Default::default()
    };
    if !SEES_NO_WINDOWS.load(Ordering::Relaxed) {
        let _ = EnumWindows(Some(look_at), LPARAM(&mut seen as *mut Seen as isize));
    }
    seen.covered.sort();
    seen.covered.dedup();

    let (asked, sound) = ASKED_ABOUT.lock().unwrap().clone();
    if !asked.is_empty() {
        let running = programs();
        let loud = if sound { loud_programs() } else { Vec::new() };
        let mut heard = LAST_HEARD.lock().unwrap();
        let heard = heard.get_or_insert_with(HashMap::new);
        for name in asked {
            let mut mine = running.iter().filter(|(_, other)| *other == name);
            if sound && mine.clone().any(|(number, _)| loud.contains(number)) {
                heard.insert(name.clone(), Instant::now());
            }
            if heard.get(&name).is_some_and(|last| last.elapsed() < STILL_SOUNDING) {
                seen.sounding.push(name.clone());
            }
            if mine.next().is_some() {
                seen.open.push(name);
            }
        }
    }
    seen
}

/// All programs that run now: the number Windows gave each, and the name of its file in small letters.
unsafe fn programs() -> Vec<(u32, String)> {
    let mut all = Vec::new();
    let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
    let mut one = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = Process32FirstW(list, &mut one).is_ok();
    while more {
        let length = one.szExeFile.iter().position(|c| *c == 0).unwrap_or(one.szExeFile.len());
        all.push((one.th32ProcessID, String::from_utf16_lossy(&one.szExeFile[..length]).to_lowercase()));
        more = Process32NextW(list, &mut one).is_ok();
    }
    let _ = CloseHandle(list);
    all
}

/// The numbers of the programs that are heard right now, on the PC's usual sound device.
unsafe fn loud_programs() -> Vec<u32> {
    let mut loud = Vec::new();
    let found: windows::core::Result<()> = (|| {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let sessions: IAudioSessionManager2 = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let list = sessions.GetSessionEnumerator()?;
        for at in 0..list.GetCount()? {
            let session = list.GetSession(at)?;
            let peak = session.cast::<IAudioMeterInformation>().and_then(|meter| meter.GetPeakValue()).unwrap_or(0.0);
            if peak > 0.001 {
                if let Ok(number) = session.cast::<IAudioSessionControl2>().and_then(|more| more.GetProcessId()) {
                    loud.push(number);
                }
            }
        }
        Ok(())
    })();
    let _ = found;
    loud
}

/// The programs that have a window open now, to choose from: the names of their files, sorted, each once.
pub fn programs_with_windows() -> Vec<String> {
    unsafe extern "system" fn add(window: HWND, numbers: LPARAM) -> BOOL {
        if is_a_programs_window(window) {
            let mut number = 0u32;
            GetWindowThreadProcessId(window, Some(&mut number));
            (*(numbers.0 as *mut Vec<u32>)).push(number);
        }
        true.into()
    }
    let mut numbers: Vec<u32> = Vec::new();
    // SAFETY: `add` is only called during this call, with the list that lives here.
    let mut names: Vec<String> = unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&mut numbers as *mut Vec<u32> as isize));
        programs().into_iter().filter(|(number, _)| numbers.contains(number)).map(|(_, name)| name).collect()
    };
    let own = std::env::current_exe().ok().and_then(|file| file.file_name().map(|name| name.to_string_lossy().to_lowercase()));
    names.retain(|name| Some(name) != own.as_ref() && name != "explorer.exe");
    names.sort();
    names.dedup();
    names
}

/// Adds what one window on the screen means for the videos.
unsafe extern "system" fn look_at(window: HWND, seen: LPARAM) -> BOOL {
    let seen = &mut *(seen.0 as *mut Seen);
    let mut area = RECT::default();
    if is_real_window(window) && GetWindowRect(window, &mut area).is_ok() {
        // The screen that has the window's middle.
        let (x, y) = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
        let screen = seen.screens.iter().find(|s| (s.left..s.left + s.width).contains(&x) && (s.top..s.top + s.height).contains(&y));
        if let Some(screen) = screen {
            if IsZoomed(window).as_bool() {
                seen.covered.push(screen.id.clone());
            } else if area.left <= screen.left
                && area.top <= screen.top
                && area.right >= screen.left + screen.width
                && area.bottom >= screen.top + screen.height
            {
                seen.full_screen = true;
            }
        }
    }
    true.into()
}

/// A window that a person can see and use: not hidden, not minimized, not on another desktop, and not
/// the desktop itself or one of the see-through layers that some programs put over the whole screen.
unsafe fn is_real_window(window: HWND) -> bool {
    !IsIconic(window).as_bool() && is_a_programs_window(window)
}

/// The same, but a minimized window counts too.
unsafe fn is_a_programs_window(window: HWND) -> bool {
    if !IsWindowVisible(window).as_bool() {
        return false;
    }
    let layers = (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0;
    if GetWindowLongW(window, GWL_EXSTYLE) as u32 & layers != 0 {
        return false;
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4).is_ok() && cloaked != 0 {
        return false;
    }
    let mut class = [0u16; 64];
    let length = GetClassNameW(window, &mut class) as usize;
    !matches!(String::from_utf16_lossy(&class[..length]).as_str(), "Progman" | "WorkerW")
}

unsafe fn on_battery() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    // 0 is "not plugged in". A PC without a battery says 1.
    GetSystemPowerStatus(&mut power).is_ok() && power.ACLineStatus == 0
}

unsafe fn locked() -> bool {
    let (mut data, mut size) = (PWSTR::null(), 0u32);
    if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut data, &mut size).is_err() || data.is_null() {
        return false;
    }
    let info = &*(data.0 as *const WTSINFOEXW);
    let locked = info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK as i32;
    WTSFreeMemory(data.0 as *mut c_void);
    locked
}

#[cfg(test)]
mod tests {
    /// Not a check: prints what is seen on this PC right now. Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn prints_what_is_seen() {
        let seen = unsafe { super::look() };
        println!("screens: {:?}", seen.screens.iter().map(|s| (&s.id, s.main, s.width, s.height)).collect::<Vec<_>>());
        println!("full screen: {}, covered: {:?}, battery: {}, away: {}", seen.full_screen, seen.covered, seen.battery, seen.away);
        println!("programs with a window: {:?}", super::programs_with_windows());
        unsafe {
            let _ = super::CoInitializeEx(None, super::COINIT_MULTITHREADED);
            let all = super::programs();
            let loud: Vec<&String> = super::loud_programs().iter().filter_map(|number| all.iter().find(|(other, _)| other == number).map(|(_, name)| name)).collect();
            println!("programs heard now: {loud:?}");
        }
    }
}
