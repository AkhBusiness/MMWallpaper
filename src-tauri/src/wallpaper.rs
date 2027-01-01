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
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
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
    /// A picture of a web page was written, for the list of wallpapers.
    Pictured,
}

/// Told the place and what happened there. A place is a screen's `id`, or `ALL`.
pub(crate) type Notify = Arc<dyn Fn(&str, Event) + Send + Sync>;

/// The place of a video that lies over all screens together, as one big picture.
pub const ALL: &str = "*";

/// How a video fills its place.
#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// All of the place is covered, and what does not fit is cut off at the edges.
    #[default]
    Fill,
    /// All of the video is seen, with black beside it.
    Fit,
    /// All of the place is covered by all of the video, which changes its shape.
    Stretch,
}

/// What can be chosen for the video of a place.
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    pub fit: Fit,
    pub sound: bool,
    /// From 0 to 1.
    pub volume: f32,
    /// 1 is the video's own speed.
    pub speed: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self { fit: Fit::Fill, sound: false, volume: 0.5, speed: 1.0 }
    }
}

/// Play this file. The file's name comes with the message, as a boxed `Vec<u16>`.
const PLAY: u32 = WM_APP + 1;
/// News from the player, which speaks from threads of its own.
const PLAYER: u32 = WM_APP + 2;
/// Hold the video still, or let it go on. The message says which.
const PAUSE: u32 = WM_APP + 3;
/// Use these options. They come with the message, as a boxed `Options`.
const OPTIONS: u32 = WM_APP + 4;

pub struct Wallpaper {
    /// The places that have a video.
    running: Mutex<HashMap<String, Running>>,
    notify: Notify,
}

struct Running {
    /// The screens of the place: one, or all of them.
    screens: Vec<Screen>,
    /// The handle of the window that takes the messages, as a number so that it can cross threads.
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

    /// Sends something to the thread that plays. It is given to that thread, or dropped here when it could not be sent.
    fn send<T>(&self, message: u32, what: T) -> Result<(), ()> {
        let what = Box::into_raw(Box::new(what));
        // SAFETY: the box is taken back by the thread that reads the message, or here.
        unsafe {
            if PostMessageW(Some(HWND(self.window as *mut c_void)), message, WPARAM(0), LPARAM(what as isize)).is_err() {
                drop(Box::from_raw(what));
                return Err(());
            }
        }
        Ok(())
    }
}

impl Wallpaper {
    pub fn new(notify: impl Fn(&str, Event) + Send + Sync + 'static) -> Self {
        Self { running: Mutex::default(), notify: Arc::new(notify) }
    }

    /// Plays the file behind the icons of a place, instead of any video there now. The place is one
    /// screen, or all of them with one picture over them together. What happens to it is told later.
    pub fn play(&self, place: &str, screens: &[Screen], file: &Path, options: Options) -> Result<(), ()> {
        if screens.is_empty() {
            return Err(());
        }
        let mut running = self.running.lock().unwrap();
        // Start again when the old one ended by itself, or was made for the screens as they were before.
        if running.get(place).is_some_and(|r| r.thread.is_finished() || r.screens != screens) {
            if let Some(old) = running.remove(place) {
                old.close();
            }
        }
        if !running.contains_key(place) {
            running.insert(place.to_string(), start(place.to_string(), screens.to_vec(), self.notify.clone())?);
        }
        let name: Vec<u16> = file.as_os_str().encode_wide().collect();
        running[place].send(OPTIONS, options)?;
        running[place].send(PLAY, name)
    }

    /// Changes how the video of a place is shown and heard, while it plays.
    pub fn set(&self, place: &str, options: Options) {
        if let Some(running) = self.running.lock().unwrap().get(place) {
            let _ = running.send(OPTIONS, options);
        }
    }

    /// Holds the video of a place still, or lets it go on. A video that is held still uses no processor.
    pub fn pause(&self, place: &str, paused: bool) {
        if let Some(running) = self.running.lock().unwrap().get(place) {
            // SAFETY: a handle of a window that is gone only makes the call fail.
            unsafe {
                let _ = PostMessageW(Some(HWND(running.window as *mut c_void)), PAUSE, WPARAM(paused as usize), LPARAM(0));
            }
        }
    }

    /// Takes the video away from a place, which shows the old background again.
    pub fn reset(&self, place: &str) {
        let old = self.running.lock().unwrap().remove(place);
        if let Some(old) = old {
            old.close();
        }
    }

    /// Takes all videos away.
    pub fn stop(&self) {
        let all: Vec<Running> = self.running.lock().unwrap().drain().map(|(_, running)| running).collect();
        for running in all {
            running.close();
        }
    }
}

fn start(place: String, screens: Vec<Screen>, notify: Notify) -> Result<Running, ()> {
    let (ready, window) = mpsc::channel();
    let closing = Arc::new(AtomicBool::new(false));
    let (asked, on) = (closing.clone(), screens.clone());
    let thread = thread::Builder::new()
        .name("wallpaper".into())
        .spawn(move || {
            let tell = |event| notify(&place, event);
            // SAFETY: everything made here is used and dropped on this thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() {
                    let player = Player::new(on).ok();
                    let _ = ready.send(player.as_ref().map(|p| p.outputs[0].window.0 as isize));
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
        Ok(Some(window)) => Ok(Running { screens, window, thread, closing }),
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

/// One screen that a video is drawn on.
struct Output {
    screen: Screen,
    window: HWND,
    swap_chain: IDXGISwapChain1,
}

struct Player {
    /// The screens the video is drawn on. The first one's window takes the messages.
    outputs: Vec<Output>,
    /// For each screen, a small copy of the video's picture, for the glass of that screen's widgets.
    /// Only drawn while widgets with glass are there.
    smalls: Vec<Option<crate::behind::Small>>,
    /// This player's number among all that hand over small copies.
    owner: u64,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    engine: IMFMediaEngine,
    /// The first screen as the graphics card knows it, to wait for the moment it shows a new picture.
    pace: Option<IDXGIOutput>,
    options: Options,
    /// Width and height of the video, once it is open.
    video: (u32, u32),
    /// For each screen, the part of the video that it shows and where. Nothing where the video does not reach.
    pieces: Vec<Option<Piece>>,
    /// The video is open, so pictures may come.
    loaded: bool,
    /// The video's first picture is on the desktop, and the app's window knows.
    shown: bool,
    /// Held still for now.
    paused: bool,
    /// Windows could not play the file, so there is nothing to go on with.
    failed: bool,
    /// When it was last made sure that the screens are still where they were.
    checked: Instant,
}

impl Player {
    unsafe fn new(screens: Vec<Screen>) -> windows::core::Result<Self> {
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.unwrap(), context.unwrap());
        // The player uses the graphics card from its own threads.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);

        let mut outputs = Vec::new();
        let made = Self::with_outputs(&device, &screens, &mut outputs);
        match made {
            Ok(engine) => {
                let pieces = vec![None; outputs.len()];
                let pace = output_of(&screens[0]);
                let options = Options::default();
                let smalls = outputs.iter().map(|_| None).collect();
                Ok(Self { outputs, smalls, owner: crate::behind::owner(), device, context, engine, pace, options, video: (0, 0), pieces, loaded: false, shown: false, paused: false, failed: false, checked: Instant::now() })
            }
            Err(error) => {
                for output in outputs {
                    let _ = DestroyWindow(output.window);
                }
                Err(error)
            }
        }
    }

    /// Makes a window for each screen, and the player that tells the first of them its news.
    unsafe fn with_outputs(device: &ID3D11Device, screens: &[Screen], outputs: &mut Vec<Output>) -> windows::core::Result<IMFMediaEngine> {
        let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        for screen in screens {
            let window = desktop_window(screen)?;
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
            let swap_chain = match factory.CreateSwapChainForHwnd(device, window, &description, None, None) {
                Ok(swap_chain) => swap_chain,
                Err(error) => {
                    let _ = DestroyWindow(window);
                    return Err(error);
                }
            };
            let _ = factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER);
            outputs.push(Output { screen: screen.clone(), window, swap_chain });
        }

        let mut token = 0;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.unwrap();
        manager.ResetDevice(device, token)?;

        let news: IMFMediaEngineNotify = News { window: outputs[0].window.0 as isize }.into();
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
        Ok(engine)
    }

    /// Goes on until a window is closed, or the screens are no longer where they were.
    unsafe fn run(&mut self, tell: Tell) {
        let mut message = MSG::default();
        loop {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let mine = message.hwnd == self.outputs[0].window;
                match message.message {
                    WM_QUIT => return,
                    PLAY if mine => {
                        let name = Box::from_raw(message.lParam.0 as *mut Vec<u16>);
                        if self.open(&name).is_err() {
                            self.fail(tell);
                        }
                    }
                    OPTIONS if mine => {
                        self.options = *Box::from_raw(message.lParam.0 as *mut Options);
                        self.use_options();
                    }
                    PLAYER if mine => self.hear(message.wParam.0 as i32, tell),
                    PAUSE if mine => self.pause(message.wParam.0 != 0),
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

    /// Whether the screens are still connected, with the same size and place, and the windows still cover them.
    unsafe fn in_place(&self) -> bool {
        let connected = screens();
        self.outputs.iter().all(|output| {
            let screen = &output.screen;
            let mut now = RECT::default();
            connected.contains(screen)
                && GetWindowRect(output.window, &mut now).is_ok()
                && (now.left, now.top, now.right, now.bottom) == (screen.left, screen.top, screen.left + screen.width, screen.top + screen.height)
        })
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

    /// Puts the sound, the speed and the way the video fills its place in line with the options.
    unsafe fn use_options(&mut self) {
        let options = self.options;
        let _ = self.engine.SetMuted(!options.sound);
        let _ = self.engine.SetVolume(options.volume.clamp(0.0, 1.0) as f64);
        let speed = options.speed.clamp(0.25, 2.0) as f64;
        // The first is the speed that a video starts with, the second the speed right now.
        let _ = self.engine.SetDefaultPlaybackRate(speed);
        let _ = self.engine.SetPlaybackRate(speed);
        if self.video.0 > 0 {
            let screens: Vec<Screen> = self.outputs.iter().map(|output| output.screen.clone()).collect();
            self.pieces = pieces(self.video, options.fit, &screens);
        }
    }

    unsafe fn hear(&mut self, event: i32, tell: Tell) {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 {
            let (mut width, mut height) = (0, 0);
            let _ = self.engine.GetNativeVideoSize(Some(&mut width), Some(&mut height));
            if width == 0 || height == 0 {
                return self.fail(tell); // sound only
            }
            self.video = (width, height);
            self.use_options();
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
        for output in &self.outputs {
            let _ = ShowWindow(output.window, SW_HIDE);
        }
        tell(Event::Failed);
    }

    /// Waits until the screen has shown a picture, which is when the next one can be handed over.
    unsafe fn wait_for_screen(&self) {
        let before = Instant::now();
        let waited = self.pace.as_ref().is_some_and(|o| o.WaitForVBlank().is_ok());
        // A screen that is off answers at once.
        if !waited || before.elapsed() < Duration::from_millis(2) {
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// Draws the video's next picture on every screen, if it is time for it.
    unsafe fn draw(&mut self, tell: Tell) {
        let mut time = 0i64;
        // Called directly, because only this exact answer means that there is a new picture.
        if (Interface::vtable(&self.engine).OnVideoStreamTick)(Interface::as_raw(&self.engine), &mut time) != S_OK {
            return;
        }
        let mut copied = false;
        for (at, output) in self.outputs.iter().enumerate() {
            let Ok(target) = output.swap_chain.GetBuffer::<ID3D11Texture2D>(0) else { return };
            let whole = RECT { left: 0, top: 0, right: output.screen.width, bottom: output.screen.height };
            let piece = self.pieces[at];
            if piece.is_none_or(|piece| piece.to != whole) {
                // Black where the video does not reach.
                let mut view = None;
                if self.device.CreateRenderTargetView(&target, None, Some(&mut view)).is_ok() {
                    if let Some(view) = view {
                        self.context.ClearRenderTargetView(&view, &[0.0, 0.0, 0.0, 1.0]);
                    }
                }
            }
            if let Some(piece) = piece {
                if self.engine.TransferVideoFrame(&target, Some(&piece.from), &piece.to, Some(&MFARGB::default())).is_err() {
                    return;
                }
            }
            drop(target);
            // A small copy of the same picture for the glass of this screen's widgets, while there are any.
            let screen = &output.screen;
            if crate::behind::wanted(&screen.id) {
                if self.smalls[at].is_none() {
                    self.smalls[at] = crate::behind::Small::new(&self.device, screen.width, screen.height).ok();
                }
                if let Some(small) = &self.smalls[at] {
                    self.context.ClearRenderTargetView(&small.target, &[0.0, 0.0, 0.0, 1.0]);
                    if let Some(piece) = piece {
                        let (left, top, right, bottom) = small.part((screen.width, screen.height), piece.to.left, piece.to.top, piece.to.right, piece.to.bottom);
                        if right > left && bottom > top {
                            let _ = self.engine.TransferVideoFrame(&small.texture, Some(&piece.from), &RECT { left, top, right, bottom }, Some(&MFARGB::default()));
                        }
                    }
                    crate::behind::drawn(&screen.id, self.owner, small);
                    copied = true;
                }
            } else if self.smalls[at].take().is_some() {
                crate::behind::gone(self.owner, Some(&screen.id));
            }
            // Only the first screen is waited for. This fails when the graphics card was taken away, as after a driver update.
            if output.swap_chain.Present(u32::from(at == 0), DXGI_PRESENT(0)).is_err() {
                return self.fail(tell);
            }
        }
        if copied {
            // So that the widgets' own graphics card tools see the copies now.
            self.context.Flush();
        }
        if !self.shown {
            self.shown = true;
            for output in &self.outputs {
                let _ = ShowWindow(output.window, SW_SHOWNA);
            }
            tell(Event::Playing);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        crate::behind::gone(self.owner, None);
        // SAFETY: on the thread that made them.
        unsafe {
            let _ = self.engine.Shutdown();
            for output in &self.outputs {
                if IsWindow(Some(output.window)).as_bool() {
                    let _ = DestroyWindow(output.window);
                }
            }
        }
    }
}

/// The part of the video that a screen shows, from 0 to 1, and where on that screen, in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Piece {
    pub(crate) from: MFVideoNormalizedRect,
    pub(crate) to: RECT,
}

/// Lays a video over a place, which is all of these screens together, and says for each screen which
/// part of the video it shows and where. Nothing for a screen that the video does not reach.
pub(crate) fn pieces(video: (u32, u32), fit: Fit, screens: &[Screen]) -> Vec<Option<Piece>> {
    // The place: the smallest rectangle around all screens.
    let left = screens.iter().map(|s| s.left).min().unwrap_or(0) as f64;
    let top = screens.iter().map(|s| s.top).min().unwrap_or(0) as f64;
    let wide = screens.iter().map(|s| s.left + s.width).max().unwrap_or(0) as f64 - left;
    let high = screens.iter().map(|s| s.top + s.height).max().unwrap_or(0) as f64 - top;
    let (video_wide, video_high) = (video.0.max(1) as f64, video.1.max(1) as f64);
    // The video's size on the desktop, and its corner when its middle is on the place's middle.
    let (shown_wide, shown_high) = match fit {
        Fit::Fill => {
            let grow = (wide / video_wide).max(high / video_high);
            (video_wide * grow, video_high * grow)
        }
        Fit::Fit => {
            let grow = (wide / video_wide).min(high / video_high);
            (video_wide * grow, video_high * grow)
        }
        Fit::Stretch => (wide, high),
    };
    let (shown_left, shown_top) = (left + (wide - shown_wide) / 2.0, top + (high - shown_high) / 2.0);

    screens
        .iter()
        .map(|screen| {
            // Where the video and this screen overlap, on the desktop.
            let l = (screen.left as f64).max(shown_left);
            let t = (screen.top as f64).max(shown_top);
            let r = ((screen.left + screen.width) as f64).min(shown_left + shown_wide);
            let b = ((screen.top + screen.height) as f64).min(shown_top + shown_high);
            if r - l < 1.0 || b - t < 1.0 {
                return None;
            }
            Some(Piece {
                from: MFVideoNormalizedRect {
                    left: ((l - shown_left) / shown_wide) as f32,
                    top: ((t - shown_top) / shown_high) as f32,
                    right: ((r - shown_left) / shown_wide) as f32,
                    bottom: ((b - shown_top) / shown_high) as f32,
                },
                to: RECT {
                    left: (l - screen.left as f64).round() as i32,
                    top: (t - screen.top as f64).round() as i32,
                    right: (r - screen.left as f64).round() as i32,
                    bottom: (b - screen.top as f64).round() as i32,
                },
            })
        })
        .collect()
}

/// The screen as the graphics cards know it. A PC can have more than one card.
pub(crate) unsafe fn output_of(screen: &Screen) -> Option<IDXGIOutput> {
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
pub(crate) unsafe fn desktop_window(screen: &Screen) -> windows::core::Result<HWND> {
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

    fn screen(left: i32, top: i32, width: i32, height: i32) -> Screen {
        Screen { id: String::new(), number: 0, main: false, left, top, width, height }
    }

    fn parts(piece: Option<Piece>) -> ([f32; 4], [i32; 4]) {
        let piece = piece.expect("the video reaches this screen");
        let round = |part: f32| (part * 1000.0).round() / 1000.0;
        ([round(piece.from.left), round(piece.from.top), round(piece.from.right), round(piece.from.bottom)], [piece.to.left, piece.to.top, piece.to.right, piece.to.bottom])
    }

    #[test]
    fn a_video_is_laid_over_one_screen() {
        let one = [screen(2560, 362, 1920, 1080)];
        // The same shape: all of the video on all of the screen, whatever the way.
        for fit in [Fit::Fill, Fit::Fit, Fit::Stretch] {
            assert_eq!(parts(pieces((3840, 2160), fit, &one)[0]), ([0.0, 0.0, 1.0, 1.0], [0, 0, 1920, 1080]), "{fit:?}");
        }
        // A tall video: its middle fills the screen, or all of it stands in the middle, or it is pulled wide.
        assert_eq!(parts(pieces((1080, 1920), Fit::Fill, &one)[0]), ([0.0, 0.342, 1.0, 0.658], [0, 0, 1920, 1080]));
        assert_eq!(parts(pieces((1080, 1920), Fit::Fit, &one)[0]), ([0.0, 0.0, 1.0, 1.0], [656, 0, 1264, 1080]));
        assert_eq!(parts(pieces((1080, 1920), Fit::Stretch, &one)[0]), ([0.0, 0.0, 1.0, 1.0], [0, 0, 1920, 1080]));
    }

    #[test]
    fn a_video_is_laid_over_all_screens() {
        // Two screens side by side show the two halves of a video that is twice as wide as high.
        let two = [screen(0, 0, 1920, 1080), screen(1920, 0, 1920, 1080)];
        let laid = pieces((3840, 1080), Fit::Fill, &two);
        assert_eq!(parts(laid[0]), ([0.0, 0.0, 0.5, 1.0], [0, 0, 1920, 1080]));
        assert_eq!(parts(laid[1]), ([0.5, 0.0, 1.0, 1.0], [0, 0, 1920, 1080]));
        // A square video that must fit stands in the middle, half on each screen.
        let laid = pieces((1000, 1000), Fit::Fit, &two);
        assert_eq!(parts(laid[0]), ([0.0, 0.0, 0.5, 1.0], [1380, 0, 1920, 1080]));
        assert_eq!(parts(laid[1]), ([0.5, 0.0, 1.0, 1.0], [0, 0, 540, 1080]));
        // A third screen far to the right gets nothing of it.
        let three = [two[0].clone(), two[1].clone(), screen(3840, 0, 1920, 1080)];
        assert!(pieces((1000, 1000), Fit::Fit, &three)[2].is_none());
    }
}