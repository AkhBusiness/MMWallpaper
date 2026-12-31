//! A web page behind the desktop icons.
//!
//! The page is shown by the web view that Windows already has (WebView2, the engine of Edge), in a
//! window between the desktop's background and its icons. The page is a stranger: it gets no way to
//! reach this app or the PC. It cannot open windows, download, or ask for the camera, the microphone
//! or the place where the PC is.

use crate::wallpaper::{self, Event, Screen};
use std::{
    collections::HashMap,
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use webview2_com::{
    CapturePreviewCompletedHandler, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller, ICoreWebView2Environment,
        ICoreWebView2EnvironmentOptions, ICoreWebView2_3, ICoreWebView2_4, ICoreWebView2_8, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
        COREWEBVIEW2_PERMISSION_STATE_DENY,
    },
    NavigationCompletedEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler, TrySuspendCompletedHandler,
};
use windows::{
    core::{w, Interface, BOOL, HSTRING, PCWSTR},
    Win32::{
        Foundation::{E_POINTER, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::MapWindowPoints,
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, STGM_CREATE, STGM_WRITE},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            Shell::SHCreateStreamOnFileEx,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows, GetClassNameW, GetCursorPos, GetWindowRect,
                MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW, SetWindowPos, ShowWindow,
                TranslateMessage, WindowFromPoint, MSG, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA,
                WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
                WS_EX_NOACTIVATE,
            },
        },
    },
};

/// The page has finished loading. The message says whether that went well.
pub const LOADED: u32 = WM_APP + 21;
/// Open this address. It comes with the message, as a boxed `Asked`.
const OPEN: u32 = WM_APP + 22;
/// Hold the page still, or let it go on. The message says which.
const PAUSE: u32 = WM_APP + 23;
/// Let the page be heard, or not. The message says which.
const SOUND: u32 = WM_APP + 24;
/// The picture of the page has been written.
const PICTURED: u32 = WM_APP + 25;

/// Told the place and what happened there, as for videos.
type Notify = Arc<dyn Fn(&str, Event) + Send + Sync>;

/// A page to open, and where a picture of it is to be kept once it shows.
struct Asked {
    address: String,
    picture: PathBuf,
    sound: bool,
}

/// The web pages that play as wallpaper, each for a place: one screen, or all of them together.
pub struct Web {
    running: Mutex<HashMap<String, Running>>,
    notify: Notify,
    /// The folder where the web view keeps its own files.
    data: PathBuf,
}

struct Running {
    screens: Vec<Screen>,
    /// The window's handle, as a number so that it can cross threads.
    window: isize,
    thread: thread::JoinHandle<()>,
    /// Set when the app itself closes the page, so that nobody is told it "stopped".
    closing: Arc<AtomicBool>,
}

impl Running {
    fn post(&self, message: u32, what: usize) {
        // SAFETY: a handle of a window that is gone only makes the call fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as *mut c_void)), message, WPARAM(what), LPARAM(0));
        }
    }

    fn close(self) {
        self.closing.store(true, Ordering::Relaxed);
        self.post(WM_CLOSE, 0);
        let _ = self.thread.join();
    }
}

impl Web {
    pub fn new(data: PathBuf, notify: impl Fn(&str, Event) + Send + Sync + 'static) -> Self {
        Self { running: Mutex::default(), notify: Arc::new(notify), data }
    }

    /// Shows the page at this address behind the icons of a place, instead of any page there now. Once
    /// it shows, a picture of it is written to `picture`. What happens to it is told later.
    pub fn play(&self, place: &str, screens: &[Screen], address: &str, picture: &Path, sound: bool) -> Result<(), ()> {
        if screens.is_empty() {
            return Err(());
        }
        let mut running = self.running.lock().unwrap();
        if running.get(place).is_some_and(|r| r.thread.is_finished() || r.screens != screens) {
            if let Some(old) = running.remove(place) {
                old.close();
            }
        }
        if !running.contains_key(place) {
            running.insert(place.to_string(), start(place.to_string(), screens.to_vec(), self.data.clone(), self.notify.clone())?);
        }
        let asked = Box::into_raw(Box::new(Asked { address: address.to_string(), picture: picture.to_path_buf(), sound }));
        // SAFETY: the box is taken back by the thread that reads the message, or here when it was not sent.
        unsafe {
            if PostMessageW(Some(HWND(running[place].window as *mut c_void)), OPEN, WPARAM(0), LPARAM(asked as isize)).is_err() {
                drop(Box::from_raw(asked));
                return Err(());
            }
        }
        Ok(())
    }

    /// Holds the page of a place still, or lets it go on. A page that is held still is not shown and uses no processor.
    pub fn pause(&self, place: &str, paused: bool) {
        if let Some(running) = self.running.lock().unwrap().get(place) {
            running.post(PAUSE, paused as usize);
        }
    }

    pub fn set_sound(&self, place: &str, on: bool) {
        if let Some(running) = self.running.lock().unwrap().get(place) {
            running.post(SOUND, on as usize);
        }
    }

    /// Takes the page away from a place.
    pub fn reset(&self, place: &str) {
        let old = self.running.lock().unwrap().remove(place);
        if let Some(old) = old {
            old.close();
        }
    }

    /// Takes all pages away.
    pub fn stop(&self) {
        let all: Vec<Running> = self.running.lock().unwrap().drain().map(|(_, running)| running).collect();
        for running in all {
            running.close();
        }
    }
}

/// The smallest rectangle around these screens: left, top, width, height.
fn around(screens: &[Screen]) -> (i32, i32, i32, i32) {
    let left = screens.iter().map(|s| s.left).min().unwrap_or(0);
    let top = screens.iter().map(|s| s.top).min().unwrap_or(0);
    let right = screens.iter().map(|s| s.left + s.width).max().unwrap_or(0);
    let bottom = screens.iter().map(|s| s.top + s.height).max().unwrap_or(0);
    (left, top, right - left, bottom - top)
}

fn start(place: String, screens: Vec<Screen>, data: PathBuf, notify: Notify) -> Result<Running, ()> {
    let (ready, window) = mpsc::channel();
    let closing = Arc::new(AtomicBool::new(false));
    let (asked, on) = (closing.clone(), screens.clone());
    let thread = thread::Builder::new()
        .name("web wallpaper".into())
        .spawn(move || {
            let tell = |event| notify(&place, event);
            // SAFETY: everything made here is used and dropped on this thread. The web view wants this kind of thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let page = Page::new(around(&on), &data).ok();
                let _ = ready.send(page.as_ref().map(|page| page.window.0 as isize));
                if let Some(page) = page {
                    Shown { page, screens: on, picture: None, live: false, paused: false, mouse: POINT::default(), pressed: false, checked: Instant::now() }.run(&tell);
                    if !asked.load(Ordering::Relaxed) {
                        tell(Event::Stopped);
                    }
                }
                CoUninitialize();
            }
        })
        .map_err(|_| ())?;
    match window.recv() {
        Ok(Some(window)) => Ok(Running { screens, window, thread, closing }),
        _ => {
            let _ = thread.join();
            Err(())
        }
    }
}

/// A page with what its thread keeps about it.
struct Shown {
    page: Page,
    screens: Vec<Screen>,
    /// Where a picture of the page is to be written once it shows, and when it showed.
    picture: Option<(PathBuf, Instant)>,
    /// The page has loaded and is on the desktop.
    live: bool,
    paused: bool,
    /// Where the mouse was at the last look, and whether its button was down.
    mouse: POINT,
    pressed: bool,
    /// When it was last made sure that the screens are still where they were.
    checked: Instant,
}

impl Shown {
    /// Goes on until the window is closed, or the screens are no longer where they were.
    unsafe fn run(&mut self, tell: &dyn Fn(Event)) {
        let mut message = MSG::default();
        loop {
            // While the page shows, the mouse is looked at sixty times a second. Otherwise only messages wake the thread.
            let watching = self.live && !self.paused;
            MsgWaitForMultipleObjects(None, false, if watching { 16 } else { u32::MAX }, QS_ALLINPUT);
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let mine = message.hwnd == self.page.window;
                match message.message {
                    WM_QUIT => return,
                    OPEN if mine => {
                        let asked = Box::from_raw(message.lParam.0 as *mut Asked);
                        self.live = false;
                        self.picture = Some((asked.picture, Instant::now()));
                        self.page.set_sound(asked.sound);
                        if self.page.open(&asked.address).is_err() {
                            self.fail(tell);
                        }
                    }
                    LOADED if mine => {
                        if message.wParam.0 == 0 {
                            self.fail(tell);
                        } else {
                            self.live = true;
                            if let Some((_, since)) = self.picture.as_mut() {
                                *since = Instant::now();
                            }
                            self.show(!self.paused);
                            tell(Event::Playing);
                        }
                    }
                    PAUSE if mine => {
                        self.paused = message.wParam.0 != 0;
                        if self.live {
                            self.show(!self.paused);
                        }
                    }
                    SOUND if mine => self.page.set_sound(message.wParam.0 != 0),
                    PICTURED if mine => tell(Event::Pictured),
                    _ => {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
            if !self.live || self.paused {
                continue;
            }
            if self.checked.elapsed() > Duration::from_secs(2) {
                self.checked = Instant::now();
                if !self.in_place() {
                    return;
                }
            }
            // A picture of the page, for the list of wallpapers, once it has had a moment to draw itself.
            if self.picture.as_ref().is_some_and(|(_, since)| since.elapsed() > Duration::from_secs(3)) {
                let (file, _) = self.picture.take().unwrap();
                self.page.take_picture(&file);
            }
            self.pass_mouse();
        }
    }

    unsafe fn fail(&mut self, tell: &dyn Fn(Event)) {
        self.live = false;
        self.picture = None;
        self.show(false);
        tell(Event::Failed);
    }

    /// Shows the page, or hides it and lets its work rest.
    unsafe fn show(&self, visible: bool) {
        let _ = self.page.show(visible);
        let _ = ShowWindow(self.page.window, if visible { SW_SHOWNA } else { SW_HIDE });
        self.page.rest(!visible);
    }

    /// Whether the screens are still connected, with the same size and place, and the window still covers them.
    unsafe fn in_place(&self) -> bool {
        let connected = wallpaper::screens();
        let (left, top, width, height) = around(&self.screens);
        let mut now = RECT::default();
        self.screens.iter().all(|screen| connected.contains(screen))
            && GetWindowRect(self.page.window, &mut now).is_ok()
            && (now.left, now.top, now.right, now.bottom) == (left, top, left + width, top + height)
    }

    /// The icons lie over the page and take the mouse, so the page is told where the mouse is and when
    /// its button goes down and up, as long as the mouse is over the desktop and not over a window.
    unsafe fn pass_mouse(&mut self) {
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_err() {
            return;
        }
        let pressed = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0;
        let moved = (at.x, at.y) != (self.mouse.x, self.mouse.y);
        if !moved && pressed == self.pressed {
            return;
        }
        let was_pressed = std::mem::replace(&mut self.pressed, pressed);
        self.mouse = at;
        let (left, top, width, height) = around(&self.screens);
        let (x, y) = (at.x - left, at.y - top);
        if x < 0 || y < 0 || x >= width || y >= height || !over_desktop(at) {
            return;
        }
        let Some(target) = self.page.mouse_window() else { return };
        let place = LPARAM((((y as u32) << 16) | (x as u32 & 0xFFFF)) as isize);
        const BUTTON_DOWN: usize = 1;
        if moved {
            let _ = PostMessageW(Some(target), WM_MOUSEMOVE, WPARAM(if pressed { BUTTON_DOWN } else { 0 }), place);
        }
        if pressed != was_pressed {
            let _ = PostMessageW(Some(target), if pressed { WM_LBUTTONDOWN } else { WM_LBUTTONUP }, WPARAM(if pressed { BUTTON_DOWN } else { 0 }), place);
        }
    }
}

/// Whether the desktop, and not a window on it, is what lies at this place of the screens.
unsafe fn over_desktop(at: POINT) -> bool {
    let window = WindowFromPoint(at);
    let mut class = [0u16; 64];
    let length = GetClassNameW(window, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..length]);
    matches!(class.as_str(), "SysListView32" | "SHELLDLL_DefView" | "Progman" | "WorkerW") || class.starts_with("MMWallpaper.") || class.starts_with("Chrome_")&& is_ours(window)
}

/// Whether a window is somewhere inside the desktop's own window.
unsafe fn is_ours(window: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    let mut class = [0u16; 64];
    let length = GetClassNameW(GetAncestor(window, GA_ROOT), &mut class) as usize;
    matches!(String::from_utf16_lossy(&class[..length]).as_str(), "Progman" | "WorkerW")
}

type Fallible<T> = windows::core::Result<T>;

/// One web page in its window on the desktop. Made, used and dropped on one thread.
pub struct Page {
    pub window: HWND,
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
}

impl Page {
    /// Makes the window over this part of the screens (left, top, width, height) and the web view in
    /// it. `data` is the folder where the web view keeps its own files.
    pub unsafe fn new(area: (i32, i32, i32, i32), data: &Path) -> Fallible<Self> {
        let (parent, icons) = wallpaper::desktop()?;
        let class = w!("MMWallpaper.Web");
        let module = GetModuleHandleW(None)?;
        let _ = RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: class, ..Default::default() });
        let mut corner = [POINT { x: area.0, y: area.1 }];
        MapWindowPoints(None, Some(parent), &mut corner);
        let style = WS_CHILD | WS_CLIPCHILDREN;
        let window = CreateWindowExW(WS_EX_NOACTIVATE, class, w!(""), style, corner[0].x, corner[0].y, area.2, area.3, Some(parent), None, Some(module.into()), None)?;
        if icons.is_some() {
            let _ = SetWindowPos(window, icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let made = Self::in_window(window, area, data);
        if made.is_err() {
            let _ = DestroyWindow(window);
        }
        made
    }

    unsafe fn in_window(window: HWND, area: (i32, i32, i32, i32), data: &Path) -> Fallible<Self> {
        let options = CoreWebView2EnvironmentOptions::default();
        // A wallpaper is not clicked first, so what moves in a page may start by itself.
        options.set_additional_browser_arguments("--autoplay-policy=no-user-gesture-required".into());
        let (made, environment) = mpsc::channel();
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(data),
            &ICoreWebView2EnvironmentOptions::from(options),
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |error, environment| {
                let _ = made.send(error.and(environment.ok_or_else(|| E_POINTER.into())));
                Ok(())
            })),
        )?;
        let environment: ICoreWebView2Environment = wait(environment)?;

        let (made, controller) = mpsc::channel();
        environment.CreateCoreWebView2Controller(
            window,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |error, controller| {
                let _ = made.send(error.and(controller.ok_or_else(|| E_POINTER.into())));
                Ok(())
            })),
        )?;
        let controller: ICoreWebView2Controller = wait(controller)?;
        controller.SetBounds(RECT { left: 0, top: 0, right: area.2, bottom: area.3 })?;
        let view = controller.CoreWebView2()?;

        let settings = view.Settings()?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        // No boxes that a page could pop up over the desktop.
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        if let Ok(sound) = view.cast::<ICoreWebView2_8>() {
            sound.SetIsMuted(true)?;
        }

        let mut token = 0;
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, asked| {
                if let Some(asked) = asked {
                    asked.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, asked| {
                if let Some(asked) = asked {
                    asked.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        if let Ok(downloads) = view.cast::<ICoreWebView2_4>() {
            downloads.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, asked| {
                    if let Some(asked) = asked {
                        asked.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        let tell = window.0 as isize;
        view.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, done| {
                let mut well = BOOL(0);
                if let Some(done) = done {
                    done.IsSuccess(&mut well)?;
                }
                let _ = PostMessageW(Some(HWND(tell as *mut _)), LOADED, WPARAM(well.as_bool() as usize), LPARAM(0));
                Ok(())
            })),
            &mut token,
        )?;
        Ok(Self { window, controller, view })
    }

    /// Opens an address: a link, or a file's place written as a link.
    pub unsafe fn open(&self, address: &str) -> Fallible<()> {
        self.view.Navigate(&HSTRING::from(address))
    }

    pub unsafe fn show(&self, visible: bool) -> Fallible<()> {
        self.controller.SetIsVisible(visible)
    }

    pub unsafe fn set_sound(&self, on: bool) {
        if let Ok(sound) = self.view.cast::<ICoreWebView2_8>() {
            let _ = sound.SetIsMuted(!on);
        }
    }

    /// Lets the page's work rest while it is not shown, or wakes it again.
    unsafe fn rest(&self, rest: bool) {
        let Ok(page) = self.view.cast::<ICoreWebView2_3>() else { return };
        if rest {
            let _ = page.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
        } else {
            let _ = page.Resume();
        }
    }

    /// Writes a picture of the page as it shows now into a file, and tells when it is there.
    unsafe fn take_picture(&self, file: &Path) {
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let Ok(stream) = SHCreateStreamOnFileEx(&HSTRING::from(file), (STGM_CREATE | STGM_WRITE).0, 0, true, None) else { return };
        let window = self.window.0 as isize;
        let _ = self.view.CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
            &stream,
            &CapturePreviewCompletedHandler::create(Box::new(move |_| {
                let _ = PostMessageW(Some(HWND(window as *mut c_void)), PICTURED, WPARAM(0), LPARAM(0));
                Ok(())
            })),
        );
    }

    /// The window inside the web view that takes the mouse. It is made a moment after the page opens.
    pub unsafe fn mouse_window(&self) -> Option<HWND> {
        unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
            let mut class = [0u16; 64];
            let length = GetClassNameW(window, &mut class) as usize;
            if String::from_utf16_lossy(&class[..length]) == "Chrome_RenderWidgetHostHWND" {
                *(found.0 as *mut isize) = window.0 as isize;
                return false.into();
            }
            true.into()
        }
        let mut found = 0isize;
        let _ = EnumChildWindows(Some(self.window), Some(look), LPARAM(&mut found as *mut isize as isize));
        (found != 0).then_some(HWND(found as *mut _))
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: on the thread that made them.
        unsafe {
            let _ = self.controller.Close();
            let _ = DestroyWindow(self.window);
        }
    }
}

/// Waits for an answer of the web view, which comes as a message to this thread.
fn wait<T>(answer: mpsc::Receiver<Fallible<T>>) -> Fallible<T> {
    webview2_com::wait_with_pump(answer).map_err(|_| windows::core::Error::from(E_POINTER))?
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    DefWindowProcW(window, message, wparam, lparam)
}
