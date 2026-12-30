//! Notices what should hold the videos still, and which screens are connected. Looks once a second.

use crate::wallpaper::{self, Screen};
use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
use windows::{
    core::{w, BOOL, PWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::{
            LibraryLoader::GetModuleHandleW,
            Power::{GetSystemPowerStatus, RegisterPowerSettingNotification, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS},
            RemoteDesktop::{
                WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
            },
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClassNameW, GetMessageW, GetWindowLongW, GetWindowRect,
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
}

/// Windows tells when the screens go off and on, instead of being asked.
static SCREENS_OFF: AtomicBool = AtomicBool::new(false);

/// Reports what is seen, at the start and each time it changes.
pub fn start(report: impl Fn(Seen) + Send + 'static) {
    let _ = thread::Builder::new().name("watch".into()).spawn(move || {
        // SAFETY: the window is made, used and left on this thread, which runs as long as the app.
        unsafe {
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
    let _ = EnumWindows(Some(look_at), LPARAM(&mut seen as *mut Seen as isize));
    seen.covered.sort();
    seen.covered.dedup();
    seen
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
    if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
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
    }
}
