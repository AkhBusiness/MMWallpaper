//! The video behind the desktop icons.
//!
//! Windows' own player (Media Foundation) reads the video and decodes it on the graphics card. Each
//! picture is drawn into a window that sits between the desktop's background and its icons. All of it
//! happens on one thread of its own, so the app's window is never held up.

use std::{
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
                IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGIOutput, IDXGISwapChain1, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
                DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Gdi::{MapWindowPoints, ValidateRect},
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
            GetSystemMetrics, IsWindow, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageTimeoutW,
            SetWindowPos, ShowWindow, WaitMessage, MSG, PM_REMOVE, SMTO_NORMAL, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_QUIT,
            WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE,
        },
    },
};

/// What the app's window is told.
pub enum Event {
    /// The first picture of the video is on the desktop.
    Playing,
    /// Windows could not play the file.
    Failed,
    /// The desktop took the video away, as when Explorer is started again.
    Stopped,
}

type Notify = Arc<dyn Fn(Event) + Send + Sync>;

/// Play this file. The file's name comes with the message, as a boxed `Vec<u16>`.
const PLAY: u32 = WM_APP + 1;
/// News from the player, which speaks from threads of its own.
const PLAYER: u32 = WM_APP + 2;

pub struct Wallpaper {
    running: Mutex<Option<Running>>,
    notify: Notify,
}

struct Running {
    /// The window's handle, as a number so that it can cross threads.
    window: isize,
    thread: thread::JoinHandle<()>,
    /// Set when the app itself closes the video, so that nobody is told it "stopped".
    closing: Arc<AtomicBool>,
}

impl Wallpaper {
    pub fn new(notify: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self { running: Mutex::default(), notify: Arc::new(notify) }
    }

    /// Plays the file behind the desktop icons, in place of any video playing now. What happens to it is told later.
    pub fn play(&self, file: &Path) -> Result<(), ()> {
        let mut running = self.running.lock().unwrap();
        if running.as_ref().is_some_and(|r| r.thread.is_finished()) {
            *running = None;
        }
        if running.is_none() {
            *running = Some(start(self.notify.clone())?);
        }
        let window = HWND(running.as_ref().unwrap().window as *mut c_void);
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

    /// Takes the video away, which shows the old background again.
    pub fn stop(&self) {
        let Some(running) = self.running.lock().unwrap().take() else { return };
        running.closing.store(true, Ordering::Relaxed);
        // SAFETY: a handle of a window that is gone only makes the call fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(running.window as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let _ = running.thread.join();
    }
}

fn start(notify: Notify) -> Result<Running, ()> {
    let (ready, window) = mpsc::channel();
    let closing = Arc::new(AtomicBool::new(false));
    let asked = closing.clone();
    let thread = thread::Builder::new()
        .name("wallpaper".into())
        .spawn(move || {
            // SAFETY: everything made here is used and dropped on this thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() {
                    let player = Player::new().ok();
                    let _ = ready.send(player.as_ref().map(|p| p.window.0 as isize));
                    if let Some(mut player) = player {
                        player.run(&notify);
                        drop(player);
                        if !asked.load(Ordering::Relaxed) {
                            notify(Event::Stopped);
                        }
                    }
                    let _ = MFShutdown();
                }
                CoUninitialize();
            }
        })
        .map_err(|_| ())?;
    match window.recv() {
        Ok(Some(window)) => Ok(Running { window, thread, closing }),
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

struct Player {
    window: HWND,
    engine: IMFMediaEngine,
    swap_chain: IDXGISwapChain1,
    /// The screen, to wait for the moment it shows a new picture.
    output: Option<IDXGIOutput>,
    /// Width and height of the screen, in pixels.
    size: (i32, i32),
    /// The part of the video that is shown, so that it fills the screen without being stretched.
    crop: MFVideoNormalizedRect,
    /// The video is open, so pictures may come.
    loaded: bool,
    /// The video's first picture is on the desktop, and the app's window knows.
    shown: bool,
}

impl Player {
    unsafe fn new() -> windows::core::Result<Self> {
        let size = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let window = desktop_window(size)?;
        let made = Self::with_window(window, size);
        if made.is_err() {
            let _ = DestroyWindow(window);
        }
        made
    }

    unsafe fn with_window(window: HWND, size: (i32, i32)) -> windows::core::Result<Self> {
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

        let adapter: IDXGIAdapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0 as u32,
            Height: size.1 as u32,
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

        Ok(Self { window, engine, swap_chain, output: main_screen(&adapter), size, crop: WHOLE, loaded: false, shown: false })
    }

    /// Goes on until the window is closed.
    unsafe fn run(&mut self, notify: &Notify) {
        let mut message = MSG::default();
        loop {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                match message.message {
                    WM_QUIT => return,
                    PLAY if message.hwnd == self.window => {
                        let name = Box::from_raw(message.lParam.0 as *mut Vec<u16>);
                        if self.open(&name).is_err() {
                            self.fail(notify);
                        }
                    }
                    PLAYER if message.hwnd == self.window => self.hear(message.wParam.0 as i32, notify),
                    _ => {
                        DispatchMessageW(&message);
                    }
                }
            }
            if self.loaded {
                self.wait_for_screen();
                self.draw(notify);
            } else {
                let _ = WaitMessage();
            }
        }
    }

    /// Until the new video's first picture comes, the old video's last one stays.
    unsafe fn open(&mut self, name: &[u16]) -> windows::core::Result<()> {
        self.loaded = false;
        self.shown = false;
        self.engine.SetSource(&BSTR::from_wide(name))?;
        self.engine.Play()
    }

    unsafe fn hear(&mut self, event: i32, notify: &Notify) {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 {
            let (mut width, mut height) = (0, 0);
            let _ = self.engine.GetNativeVideoSize(Some(&mut width), Some(&mut height));
            if width == 0 || height == 0 {
                return self.fail(notify); // sound only
            }
            self.crop = fill((width, height), self.size);
            self.loaded = true;
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 {
            self.fail(notify);
        }
    }

    unsafe fn fail(&mut self, notify: &Notify) {
        self.loaded = false;
        self.shown = false;
        let _ = self.engine.Pause(); // a file with only sound would go on
        let _ = ShowWindow(self.window, SW_HIDE);
        notify(Event::Failed);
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
    unsafe fn draw(&mut self, notify: &Notify) {
        let mut time = 0i64;
        // Called directly, because only this exact answer means that there is a new picture.
        if (Interface::vtable(&self.engine).OnVideoStreamTick)(Interface::as_raw(&self.engine), &mut time) != S_OK {
            return;
        }
        let Ok(target) = self.swap_chain.GetBuffer::<ID3D11Texture2D>(0) else { return };
        let whole = RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 };
        if self.engine.TransferVideoFrame(&target, Some(&self.crop), &whole, Some(&MFARGB::default())).is_err() {
            return;
        }
        drop(target);
        // This fails when the graphics card was taken away, as after a driver update.
        if self.swap_chain.Present(1, DXGI_PRESENT(0)).is_err() {
            return self.fail(notify);
        }
        if !self.shown {
            self.shown = true;
            let _ = ShowWindow(self.window, SW_SHOWNA);
            notify(Event::Playing);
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

/// The main screen, as the graphics card knows it.
unsafe fn main_screen(adapter: &IDXGIAdapter) -> Option<IDXGIOutput> {
    (0..).map_while(|i| adapter.EnumOutputs(i).ok()).find(|output| {
        output.GetDesc().is_ok_and(|d| d.DesktopCoordinates.left == 0 && d.DesktopCoordinates.top == 0)
    })
}

/// Makes the window for the video on the main screen, between the desktop's background and its icons.
unsafe fn desktop_window(size: (i32, i32)) -> windows::core::Result<HWND> {
    let desktop = FindWindowW(w!("Progman"), None)?;
    // Asks the desktop to put its background into a window of its own, called WorkerW.
    let _ = SendMessageTimeoutW(desktop, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);

    // Since Windows 11 24H2 the icons and the background are both inside the desktop window, and the
    // video goes between them. Before that the background is a window beside it, and the video goes into it.
    let icons = FindWindowExW(Some(desktop), None, w!("SHELLDLL_DefView"), None).ok();
    let inside = icons.is_some() && FindWindowExW(Some(desktop), None, w!("WorkerW"), None).is_ok();
    let parent = if inside { desktop } else { background_beside().ok_or_else(windows::core::Error::empty)? };

    let class = w!("MMWallpaper.Video");
    let module = GetModuleHandleW(None)?;
    let _ = RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: class, ..Default::default() });
    // The parent covers all screens, and its corner is not always the main screen's corner.
    let mut corner = [POINT { x: 0, y: 0 }];
    MapWindowPoints(None, Some(parent), &mut corner);
    let (x, y) = (corner[0].x, corner[0].y);
    let window = CreateWindowExW(WS_EX_NOACTIVATE, class, w!(""), WS_CHILD, x, y, size.0, size.1, Some(parent), None, Some(module.into()), None)?;
    if inside {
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
