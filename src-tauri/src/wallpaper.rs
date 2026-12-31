//! The videos behind the desktop icons, one for each screen.
//!
//! Windows' own player (Media Foundation) reads a video and decodes it on the graphics card. Each
//! picture is drawn into a window that sits between the desktop's background and its icons. Every
//! screen with a video has one thread of its own for all of this, so the app's window is never held
//! up, and each screen is drawn at its own pace.

use std::{
    collections::HashMap,
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{implement, w, Interface, BOOL, BSTR},
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, S_OK, WPARAM},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11Multithread, ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, IDXGIFactory2, IDXGIOutput, IDXGISwapChain1, DXGI_MWA_NO_ALT_ENTER,
                DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
                DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Gdi::{EnumDisplayMonitors, GetMonitorInfoW, MapWindowPoints, ValidateRect, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW},
        },
        Media::MediaFoundation::{
            IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine, IMFMediaEngineClassFactory, IMFMediaEngineNotify,
            IMFMediaEngineNotify_Impl, MFCreateAttributes, MFCreateDXGIDeviceManager, MFShutdown, MFStartup, MFVideoNormalizedRect,
            CLSID_MFMediaEngineClassFactory, MFARGB, MFSTARTUP_LITE, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
            MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
        },
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW,
            GetWindowRect, IsWindow, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageTimeoutW, SetWindowPos,
            ShowWindow, WaitMessage, MSG, PM_REMOVE, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA,
            WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_QUIT, WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE,
        },
    },
};

/// One of the PC's screens.
#[derive(Clone, PartialEq, serde::Serialize)]
pub struct Screen {
    /// Windows' own name for it, such as `\\.\DISPLAY2`.
    pub id: String,
    /// The number in that name, which is the one Windows shows in its display settings.
    pub number: u32,
    pub main: bool,
    /// Where it is among the screens, and its size, in pixels.
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// The screens that are connected now, by number.
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let id = String::from_utf16_lossy(&info.szDevice).trim_end_matches('\0').to_string();
            let digits = id.trim_end_matches(|c: char| !c.is_ascii_digit());
            let number = digits[digits.trim_end_matches(|c: char| c.is_ascii_digit()).len()..].parse().unwrap_or(0);
            let area = info.monitorInfo.rcMonitor;
            const MAIN: u32 = 1;
            (*(list.0 as *mut Vec<Screen>)).push(Screen {
                id,
                number,
                main: info.monitorInfo.dwFlags & MAIN != 0,
                left: area.left,
                top: area.top,
                width: area.right - area.left,
                height: area.bottom - area.top,
            });
        }
        true.into()
    }
    let mut list: Vec<Screen> = Vec::new();
    // SAFETY: `add` is only called during this call, with the list that lives here.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut Vec<Screen> as isize));
    }
    list.sort_by_key(|screen| screen.number);
    list
}

/// What the app's window is told about a screen.
pub enum Event {
    /// The first picture of the video is on the desktop.
    Playing,
    /// Windows could not play the file.
    Failed,
    /// The video was taken away without being asked for: the screen was unplugged or changed, or Explorer was started again.
    Stopped,
}

/// Told the screen's `id` and what happened there.
type Notify = Arc<dyn Fn(&str, Event) + Send + Sync>;

/// Play this file. The file's name comes with the message, as a boxed `Vec<u16>`.
const PLAY: u32 = WM_APP + 1;
/// News from the player, which speaks from threads of its own.
const PLAYER: u32 = WM_APP + 2;
/// Hold the video still, or let it go on. The message says which.
const PAUSE: u32 = WM_APP + 3;

pub struct Wallpaper {
    /// The screens that have a video, by `id`.
    running: Mutex<HashMap<String, Running>>,
    notify: Notify,
}

struct Running {
    screen: Screen,
    /// The window's handle, as a number so that it can cross threads.
    window: isize,
    thread: thread::JoinHandle<()>,
    /// Set when the app itself closes the video, so that nobody is told it "stopped".
    closing: Arc<AtomicBool>,
}

impl Running {
    fn close(self) {
        self.closing.store(true, Ordering::Relaxed);
        // SAFETY: a handle of a window that is gone only makes the call fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let _ = self.thread.join();
    }
}

impl Wallpaper {
    pub fn new(notify: impl Fn(&str, Event) + Send + Sync + 'static) -> Self {
        Self { running: Mutex::default(), notify: Arc::new(notify) }
    }

    /// Plays the file behind the icons of this screen, in place of any video there now. What happens to it is told later.
    pub fn play(&self, screen: &Screen, file: &Path) -> Result<(), ()> {
        let mut running = self.running.lock().unwrap();
        // Start again when the old one ended by itself, or was made for the screen as it was before.
        if running.get(&screen.id).is_some_and(|r| r.thread.is_finished() || r.screen != *screen) {
            if let Some(old) = running.remove(&screen.id) {
                old.close();
            }
        }
        if !running.contains_key(&screen.id) {
            running.insert(screen.id.clone(), start(screen.clone(), self.notify.clone())?);
        }
        let window = HWND(running[&screen.id].window as *mut c_void);
        let name: Vec<u16> = file.as_os_str().encode_wide().collect();
        let name = Box::into_raw(Box::new(name));
        // SAFETY: the box is taken back by the thread that reads the message, or here when it was not sent.
        unsafe {
            if PostMessageW(Some(window), PLAY, WPARAM(0), LPARAM(name as isize)).is_err() {
                drop(Box::from_raw(name));
                return Err(());
            }
        }
        Ok(())
    }

    /// Holds the video of one screen still, or lets it go on. A video that is held still uses no processor.
    pub fn pause(&self, screen: &str, paused: bool) {
        if let Some(running) = self.running.lock().unwrap().get(screen) {
            // SAFETY: a handle of a window that is gone only makes the call fail.
            unsafe {
                let _ = PostMessageW(Some(HWND(running.window as *mut c_void)), PAUSE, WPARAM(paused as usize), LPARAM(0));
            }
        }
    }

    /// Takes the video away from one screen, which shows its old background again.
    pub fn reset(&self, screen: &str) {
        let old = self.running.lock().unwrap().remove(screen);
        if let Some(old) = old {
            old.close();
        }
    }

    /// Takes the videos away from all screens.
    pub fn stop(&self) {
        let all: Vec<Running> = self.running.lock().unwrap().drain().map(|(_, running)| running).collect();
        for running in all {
            running.close();
        }
    }
}

fn start(screen: Screen, notify: Notify) -> Result<Running, ()> {
    let (ready, window) = mpsc::channel();
    let closing = Arc::new(AtomicBool::new(false));
    let (asked, place) = (closing.clone(), screen.clone());
    let thread = thread::Builder::new()
        .name("wallpaper".into())
        .spawn(move || {
            let tell = |event| notify(&place.id, event);
            // SAFETY: everything made here is used and dropped on this thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() {
                    let player = Player::new(place.clone()).ok();
                    let _ = ready.send(player.as_ref().map(|p| p.window.0 as isize));
                    if let Some(mut player) = player {
                        player.run(&tell);
                        drop(player);
                        if !asked.load(Ordering::Relaxed) {
                            tell(Event::Stopped);
                        }
                    }
                    let _ = MFShutdown();
                }
                CoUninitialize();
            }
        })
        .map_err(|_| ())?;
    match window.recv() {
        Ok(Some(window)) => Ok(Running { screen, window, thread, closing }),
        _ => {
            let _ = thread.join();
            Err(())
        }
    }
}

/// Passes the player's news on to the wallpaper thread.
#[implement(IMFMediaEngineNotify)]
struct News {
    window: isize,
}

impl IMFMediaEngineNotify_Impl for News_Impl {
    fn EventNotify(&self, event: u32, param1: usize, _param2: u32) -> windows::core::Result<()> {
        // SAFETY: a handle of a window that is gone only makes the call fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as *mut c_void)), PLAYER, WPARAM(event as usize), LPARAM(param1 as isize));
        }
        Ok(())
    }
}

type Tell<'a> = &'a dyn Fn(Event);

struct Player {
    screen: Screen,
    window: HWND,
    engine: IMFMediaEngine,
    swap_chain: IDXGISwapChain1,
    /// The screen as the graphics card knows it, to wait for the moment it shows a new picture.
    output: Option<IDXGIOutput>,
    /// The part of the video that is shown, so that it fills the screen without being stretched.
    crop: MFVideoNormalizedRect,
    /// The video is open, so pictures may come.
    loaded: bool,
    /// The video's first picture is on the desktop, and the app's window knows.
    shown: bool,
    /// Held still for now.
    paused: bool,
    /// Windows could not play the file, so there is nothing to go on with.
    failed: bool,
    /// When it was last made sure that the screen is still where it was.
    checked: Instant,
}

impl Player {
    unsafe fn new(screen: Screen) -> windows::core::Result<Self> {
        let window = desktop_window(&screen)?;
        let made = Self::with_window(window, screen);
        if made.is_err() {
            let _ = DestroyWindow(window);
        }
        made
    }

    unsafe fn with_window(window: HWND, screen: Screen) -> windows::core::Result<Self> {
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.unwrap();
        // The player uses the graphics card from its own threads.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);

        let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: screen.width as u32,
            Height: screen.height as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let swap_chain = factory.CreateSwapChainForHwnd(&device, window, &description, None, None)?;
        let _ = factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER);

        let mut token = 0;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.unwrap();
        manager.ResetDevice(&device, token)?;

        let news: IMFMediaEngineNotify = News { window: window.0 as isize }.into();
        let mut settings: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut settings, 3)?;
        let settings = settings.unwrap();
        settings.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &news)?;
        settings.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
        settings.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let maker: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine = maker.CreateInstance(0, &settings)?;
        engine.SetLoop(true)?;
        engine.SetMuted(true)?;

        let output = output_of(&screen);
        Ok(Self { screen, window, engine, swap_chain, output, crop: WHOLE, loaded: false, shown: false, paused: false, failed: false, checked: Instant::now() })
    }

    /// Goes on until the window is closed, or the screen is no longer where it was.
    unsafe fn run(&mut self, tell: Tell) {
        let mut message = MSG::default();
        loop {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                match message.message {
                    WM_QUIT => return,
                    PLAY if message.hwnd == self.window => {
                        let name = Box::from_raw(message.lParam.0 as *mut Vec<u16>);
                        if self.open(&name).is_err() {
                            self.fail(tell);
                        }
                    }
                    PLAYER if message.hwnd == self.window => self.hear(message.wParam.0 as i32, tell),
                    PAUSE if message.hwnd == self.window => self.pause(message.wParam.0 != 0),
                    _ => {
                        DispatchMessageW(&message);
                    }
                }
            }
            if !self.loaded || self.paused {
                let _ = WaitMessage();
                continue;
            }
            if self.checked.elapsed() > Duration::from_secs(2) {
                self.checked = Instant::now();
                if !self.in_place() {
                    return;
                }
            }
            self.wait_for_screen();
            self.draw(tell);
        }
    }

    /// Whether the screen is still connected, with the same size and place, and the window still covers it.
    unsafe fn in_place(&self) -> bool {
        let screen = &self.screen;
        let mut now = RECT::default();
        screens().contains(screen)
            && GetWindowRect(self.window, &mut now).is_ok()
            && (now.left, now.top, now.right, now.bottom) == (screen.left, screen.top, screen.left + screen.width, screen.top + screen.height)
    }

    /// Until the new video's first picture comes, the old video's last one stays.
    unsafe fn open(&mut self, name: &[u16]) -> windows::core::Result<()> {
        self.loaded = false;
        self.shown = false;
        self.failed = false;
        self.engine.SetSource(&BSTR::from_wide(name))?;
        self.engine.Play()?;
        if self.paused {
            // It still gets ready, and its first picture comes when it may go on.
            self.engine.Pause()?;
        }
        Ok(())
    }

    unsafe fn pause(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if !self.failed {
            let _ = if paused { self.engine.Pause() } else { self.engine.Play() };
        }
    }

    unsafe fn hear(&mut self, event: i32, tell: Tell) {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 {
            let (mut width, mut height) = (0, 0);
            let _ = self.engine.GetNativeVideoSize(Some(&mut width), Some(&mut height));
            if width == 0 || height == 0 {
                return self.fail(tell); // sound only
            }
            self.crop = fill((width, height), (self.screen.width, self.screen.height));
            self.loaded = true;
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 {
            self.fail(tell);
        }
    }

    unsafe fn fail(&mut self, tell: Tell) {
        self.loaded = false;
        self.shown = false;
        self.failed = true;
        let _ = self.engine.Pause(); // a file with only sound would go on
        let _ = ShowWindow(self.window, SW_HIDE);
        tell(Event::Failed);
    }

    /// Waits until the screen has shown a picture, which is when the next one can be handed over.
    unsafe fn wait_for_screen(&self) {
        let before = Instant::now();
        let waited = self.output.as_ref().is_some_and(|o| o.WaitForVBlank().is_ok());
        // A screen that is off answers at once.
        if !waited || before.elapsed() < Duration::from_millis(2) {
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// Draws the video's next picture, if it is time for it.
    unsafe fn draw(&mut self, tell: Tell) {
        let mut time = 0i64;
        // Called directly, because only this exact answer means that there is a new picture.
        if (Interface::vtable(&self.engine).OnVideoStreamTick)(Interface::as_raw(&self.engine), &mut time) != S_OK {
            return;
        }
        let Ok(target) = self.swap_chain.GetBuffer::<ID3D11Texture2D>(0) else { return };
        let whole = RECT { left: 0, top: 0, right: self.screen.width, bottom: self.screen.height };
        if self.engine.TransferVideoFrame(&target, Some(&self.crop), &whole, Some(&MFARGB::default())).is_err() {
            return;
        }
        drop(target);
        // This fails when the graphics card was taken away, as after a driver update.
        if self.swap_chain.Present(1, DXGI_PRESENT(0)).is_err() {
            return self.fail(tell);
        }
        if !self.shown {
            self.shown = true;
            let _ = ShowWindow(self.window, SW_SHOWNA);
            tell(Event::Playing);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: on the thread that made them.
        unsafe {
            let _ = self.engine.Shutdown();
            if IsWindow(Some(self.window)).as_bool() {
                let _ = DestroyWindow(self.window);
            }
        }
    }
}

const WHOLE: MFVideoNormalizedRect = MFVideoNormalizedRect { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };

/// The middle part of a video that has the screen's shape.
fn fill(video: (u32, u32), screen: (i32, i32)) -> MFVideoNormalizedRect {
    let video = video.0 as f32 / video.1 as f32;
    let screen = screen.0 as f32 / screen.1 as f32;
    if video > screen {
        let side = (1.0 - screen / video) / 2.0;
        MFVideoNormalizedRect { left: side, right: 1.0 - side, ..WHOLE }
    } else {
        let edge = (1.0 - video / screen) / 2.0;
        MFVideoNormalizedRect { top: edge, bottom: 1.0 - edge, ..WHOLE }
    }
}

/// The screen as the graphics cards know it. A PC can have more than one card.
unsafe fn output_of(screen: &Screen) -> Option<IDXGIOutput> {
    let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
    (0..).map_while(|i| factory.EnumAdapters1(i).ok()).flat_map(|adapter| (0..).map_while(move |i| adapter.EnumOutputs(i).ok())).find(|output| {
        output.GetDesc().is_ok_and(|d| String::from_utf16_lossy(&d.DeviceName).trim_end_matches('\0') == screen.id)
    })
}

/// Where a window must be to show between the desktop's background and its icons: the window to put it
/// in and, when the icons are in that same window, the icons, so that it can go right under them.
pub unsafe fn desktop() -> windows::core::Result<(HWND, Option<HWND>)> {
    let desktop = FindWindowW(w!("Progman"), None)?;
    // Asks the desktop to put its background into a window of its own, called WorkerW.
    let _ = SendMessageTimeoutW(desktop, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);

    // Since Windows 11 24H2 the icons and the background are both inside the desktop window, and the
    // video goes between them. Before that the background is a window beside it, and the video goes into it.
    let icons = FindWindowExW(Some(desktop), None, w!("SHELLDLL_DefView"), None).ok();
    if icons.is_some() && FindWindowExW(Some(desktop), None, w!("WorkerW"), None).is_ok() {
        Ok((desktop, icons))
    } else {
        Ok((background_beside().ok_or_else(windows::core::Error::empty)?, None))
    }
}

/// Makes the window for the video on this screen, between the desktop's background and its icons.
unsafe fn desktop_window(screen: &Screen) -> windows::core::Result<HWND> {
    let (parent, icons) = desktop()?;
    let class = w!("MMWallpaper.Video");
    let module = GetModuleHandleW(None)?;
    let _ = RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: class, ..Default::default() });
    // The parent covers all screens, so a place inside it is counted from the corner of them all.
    let mut corner = [POINT { x: screen.left, y: screen.top }];
    MapWindowPoints(None, Some(parent), &mut corner);
    let (x, y) = (corner[0].x, corner[0].y);
    let window = CreateWindowExW(WS_EX_NOACTIVATE, class, w!(""), WS_CHILD, x, y, screen.width, screen.height, Some(parent), None, Some(module.into()), None)?;
    if icons.is_some() {
        // Right under the icons. The widgets put themselves over it again.
        let _ = SetWindowPos(window, icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    Ok(window)
}

/// The background window of Windows before 11 24H2: the one that comes after the window holding the icons.
unsafe fn background_beside() -> Option<HWND> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None).is_ok() {
            if let Ok(next) = FindWindowExW(None, Some(window), w!("WorkerW"), None) {
                *(found.0 as *mut isize) = next.0 as isize;
            }
        }
        true.into()
    }
    let mut found = 0isize;
    let _ = EnumWindows(Some(look), LPARAM(&mut found as *mut isize as isize));
    (found != 0).then_some(HWND(found as *mut c_void))
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        // The video covers all of it.
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(Some(window), None);
            LRESULT(0)
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_the_screen_with_the_middle_of_the_video() {
        let same = fill((1920, 1080), (2560, 1440));
        assert_eq!((same.left, same.top, same.right, same.bottom), (0.0, 0.0, 1.0, 1.0));
        let tall = fill((1080, 1920), (1920, 1080));
        assert!((tall.left, tall.right) == (0.0, 1.0) && (tall.top - 0.3418).abs() < 0.001 && (tall.bottom - 0.6582).abs() < 0.001);
        let wide = fill((3840, 1080), (1920, 1080));
        assert_eq!((wide.left, wide.top, wide.right, wide.bottom), (0.25, 0.0, 0.75, 1.0));
    }
}
