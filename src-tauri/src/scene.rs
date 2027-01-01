//! Pictures that move, behind the desktop icons.
//!
//! A picture is read once and kept on the graphics card. A small program on that card draws it about
//! thirty times a second with what was chosen: waves, light, rain, snow and other colors. It can lean
//! in space, and follow the music and the mouse. Nothing is decoded while it runs, so it costs little.
//! With none of the moving effects the picture is drawn once, and then costs nothing at all.

use crate::{
    behind,
    made::{self, Layer},
    rule::{Rule, Values},
    sound::Listener,
    wallpaper::{desktop_window, output_of, pieces, screens, Event, Fit, Notify, Piece, Screen},
};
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
use windows::{
    core::{s, w, Interface, HSTRING, PCSTR},
    Win32::{
        Foundation::{GENERIC_READ, HMODULE, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Direct3D::{Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3}, ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE},
            Direct3D11::{
                D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState,
                ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC,
                D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_CPU_ACCESS_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_USAGE_STAGING,
                D3D11_COMPARISON_NEVER, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
                D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice, IDXGIFactory2, IDXGIOutput, IDXGISwapChain1, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
                DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapFrameDecode, IWICImagingFactory, WICBitmapCacheOnLoad,
                WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICBitmapTransformFlipHorizontal,
                WICBitmapTransformFlipVertical, WICBitmapTransformOptions, WICBitmapTransformRotate0, WICBitmapTransformRotate180, WICBitmapTransformRotate270,
                WICBitmapTransformRotate90, WICDecodeMetadataCacheOnDemand,
            },
        },
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            Variant::VT_UI2,
        },
        UI::WindowsAndMessaging::{
            DestroyWindow, DispatchMessageW, GetCursorPos, GetWindowRect, IsWindow, MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, ShowWindow,
            WaitMessage, MSG, PM_REMOVE, QS_ALLINPUT, SW_HIDE, SW_SHOWNA, WM_APP, WM_CLOSE, WM_QUIT,
        },
    },
};

/// What a picture is drawn with. It belongs to the picture, on whichever screen it is.
#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Look {
    /// How strong each effect is, from 0 (off) to 1.
    pub waves: f32,
    pub light: f32,
    pub rain: f32,
    pub snow: f32,
    /// 3D: the picture leans in space, slowly by itself, and towards the mouse when it follows the mouse.
    pub depth: f32,
    /// How much it follows the music that the PC plays, and the mouse. From 0 (not at all) to 1.
    pub music: f32,
    pub mouse: f32,
    /// From -1 to 1. At 0 the picture is as it is.
    pub brightness: f32,
    pub contrast: f32,
    /// How strong the colors are: -1 is grey.
    pub color: f32,
    /// All colors turned around the color wheel, in degrees from -180 to 180.
    pub hue: f32,
}

impl Look {
    /// Whether it moves all the time, by itself.
    pub fn flows(&self) -> bool {
        self.waves > 0.0 || self.light > 0.0 || self.rain > 0.0 || self.snow > 0.0 || self.depth > 0.0
    }

    /// Whether it follows the music or the mouse. With only that, it is drawn when one of them changes.
    pub fn follows(&self) -> bool {
        self.music > 0.0 || self.mouse > 0.0
    }

    /// The same look with every number inside its limits.
    pub fn tidy(self) -> Self {
        let within = |value: f32, low: f32, high: f32| if value.is_finite() { value.clamp(low, high) } else { 0.0 };
        Self {
            waves: within(self.waves, 0.0, 1.0),
            light: within(self.light, 0.0, 1.0),
            rain: within(self.rain, 0.0, 1.0),
            snow: within(self.snow, 0.0, 1.0),
            depth: within(self.depth, 0.0, 1.0),
            music: within(self.music, 0.0, 1.0),
            mouse: within(self.mouse, 0.0, 1.0),
            brightness: within(self.brightness, -1.0, 1.0),
            contrast: within(self.contrast, -1.0, 1.0),
            color: within(self.color, -1.0, 1.0),
            hue: within(self.hue, -180.0, 180.0),
        }
    }
}

/// How a picture is shown in its place.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct How {
    pub fit: Fit,
    /// How fast the effects move. 1 is their own speed.
    pub speed: f32,
    pub look: Look,
}

/// Show this picture. The file's name comes with the message, as a boxed `PathBuf`.
const OPEN: u32 = WM_APP + 31;
/// Show it this way. That comes with the message, as a boxed `How`.
const HOW: u32 = WM_APP + 32;
/// Hold the picture still, or let it move again. The message says which.
const PAUSE: u32 = WM_APP + 33;

/// The time from one drawing to the next: thirty a second.
const FRAME: Duration = Duration::from_millis(33);

pub struct Scenes {
    /// The places that have a picture.
    running: Mutex<HashMap<String, Running>>,
    notify: Notify,
}

struct Running {
    screens: Vec<Screen>,
    /// The handle of the window that takes the messages, as a number so that it can cross threads.
    window: isize,
    thread: thread::JoinHandle<()>,
    /// Set when the app itself takes the picture away, so that nobody is told it "stopped".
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

    /// Sends something to the thread that draws. It is given to that thread, or dropped here when it could not be sent.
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

impl Scenes {
    pub fn new(notify: impl Fn(&str, Event) + Send + Sync + 'static) -> Self {
        Self { running: Mutex::default(), notify: Arc::new(notify) }
    }

    /// Shows the picture behind the icons of a place, instead of any picture there now. The place is one
    /// screen, or all of them with one picture over them together. What happens to it is told later.
    pub fn play(&self, place: &str, screens: &[Screen], file: &Path, how: How) -> Result<(), ()> {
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
        running[place].send(HOW, how)?;
        running[place].send(OPEN, file.to_path_buf())
    }

    /// Changes how the picture of a place is shown, while it is there.
    pub fn set(&self, place: &str, how: How) {
        if let Some(running) = self.running.lock().unwrap().get(place) {
            let _ = running.send(HOW, how);
        }
    }

    /// Holds the picture of a place still, or lets it move again. A picture that is held still uses no processor.
    pub fn pause(&self, place: &str, paused: bool) {
        if let Some(running) = self.running.lock().unwrap().get(place) {
            // SAFETY: a handle of a window that is gone only makes the call fail.
            unsafe {
                let _ = PostMessageW(Some(HWND(running.window as *mut c_void)), PAUSE, WPARAM(paused as usize), LPARAM(0));
            }
        }
    }

    /// Takes the picture away from a place, which shows the old background again.
    pub fn reset(&self, place: &str) {
        let old = self.running.lock().unwrap().remove(place);
        if let Some(old) = old {
            old.close();
        }
    }

    /// Takes all pictures away.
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
        .name("scene".into())
        .spawn(move || {
            let tell = |event| notify(&place, event);
            // SAFETY: everything made here is used and dropped on this thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let drawer = Drawer::new(on).ok();
                let _ = ready.send(drawer.as_ref().map(|d| d.outputs[0].window.0 as isize));
                if let Some(mut drawer) = drawer {
                    drawer.run(&tell);
                    drop(drawer);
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

type Tell<'a> = &'a dyn Fn(Event);

/// One screen that a picture is drawn on.
struct Output {
    screen: Screen,
    window: HWND,
    swap_chain: IDXGISwapChain1,
    target: ID3D11RenderTargetView,
}

/// The numbers that the program on the graphics card is given for each drawing. `PAINTER` has the same list.
#[repr(C)]
struct Numbers {
    from: [f32; 4],
    place: [f32; 4],
    effects: [f32; 4],
    colors: [f32; 4],
    clock: [f32; 4],
    more: [f32; 4],
    feel: [f32; 4],
}

/// One layer of a scene, on the graphics card.
struct Drawn {
    layer: Layer,
    picture: ID3D11ShaderResourceView,
    /// Where its waves move. Without it they move everywhere.
    painted: Option<ID3D11ShaderResourceView>,
    /// The picture's height for a width of 1.
    shape: f32,
    /// What it is: 0 for a picture, or the number of what the graphics card draws by itself.
    kind: f32,
    /// The rules that move it: to the right, down, and how much it grows.
    rules: [Option<Rule>; 3],
}

/// A sheet of the graphics card to draw on without any window, for a video or a picture of what is drawn.
struct Off {
    sheet: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    /// A copy that the processor can read.
    copy: ID3D11Texture2D,
    size: (u32, u32),
}

impl Off {
    unsafe fn new(device: &ID3D11Device, size: (u32, u32)) -> windows::core::Result<Self> {
        let none = windows::core::Error::empty;
        let mut description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let (mut sheet, mut target, mut copy) = (None, None, None);
        device.CreateTexture2D(&description, None, Some(&mut sheet))?;
        let sheet = sheet.ok_or_else(none)?;
        device.CreateRenderTargetView(&sheet, None, Some(&mut target))?;
        description.Usage = D3D11_USAGE_STAGING;
        description.BindFlags = 0;
        description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        device.CreateTexture2D(&description, None, Some(&mut copy))?;
        Ok(Self { sheet, target: target.ok_or_else(none)?, copy: copy.ok_or_else(none)?, size })
    }
}

/// A scene that was made in the editor, ready to be drawn.
struct Stage {
    /// What lies over the whole scene.
    look: Look,
    /// The layers that can be seen, the bottom one first.
    layers: Vec<Drawn>,
    /// The sheet that the layers are drawn onto, one over the other. The desktop is then drawn from it,
    /// as from a plain picture.
    sheet: ID3D11RenderTargetView,
    size: (u32, u32),
    /// Something in it moves all the time by itself: a rule, or a layer that the graphics card draws.
    alive: bool,
    /// Whether a rule asks where the mouse is, or for the music's beat.
    wants: (bool, bool),
}

struct Drawer {
    /// The screens the picture is drawn on. The first one's window takes the messages.
    outputs: Vec<Output>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    corners: ID3D11VertexShader,
    painter: ID3D11PixelShader,
    /// Draws one layer of a scene, letting what is under it show through where it is see-through.
    layerer: ID3D11PixelShader,
    over: ID3D11BlendState,
    /// One white point: "the waves move everywhere", for a layer that nothing was painted on.
    everywhere: ID3D11ShaderResourceView,
    /// The scene, when the file is one. A plain picture has none.
    stage: Option<Stage>,
    /// Where it is drawn when there is no screen: see `render`.
    off: Option<Off>,
    /// For each screen, the small copy of what is drawn there, for the glass of that screen's widgets.
    /// Only drawn while widgets with glass are there.
    smalls: Vec<Option<behind::Small>>,
    /// This drawer's number among all that hand over small copies.
    owner: u64,
    smooth: ID3D11SamplerState,
    numbers: ID3D11Buffer,
    /// The first screen as the graphics card knows it, to wait for the moment it shows a new picture.
    pace: Option<IDXGIOutput>,
    /// The picture on the graphics card, with its width and height.
    picture: Option<(ID3D11ShaderResourceView, (u32, u32))>,
    how: How,
    /// For each screen, the part of the picture that it shows and where. Nothing where the picture does not reach.
    pieces: Vec<Option<Piece>>,
    /// The picture is on the desktop, and the app's window knows.
    shown: bool,
    paused: bool,
    failed: bool,
    /// Something changed, so it must be drawn again even when nothing moves.
    changed: bool,
    /// The effects' own time, in seconds. It stands still while the picture is held still.
    seconds: f32,
    /// What the picture follows, as it is drawn now: where the mouse is in the place, from -1 to 1 each
    /// way, then the beat and the loudness of the music, from 0 to 1. They glide, and never jump.
    feel: [f32; 4],
    /// Hears what the PC plays, while a picture follows the music.
    listener: Option<Listener>,
    /// Since when listening does not work. It is tried again now and then.
    deaf_since: Option<Instant>,
    drawn: Instant,
    /// When it was last made sure that the screens are still where they were.
    checked: Instant,
}

impl Drawer {
    unsafe fn new(screens: Vec<Screen>) -> windows::core::Result<Self> {
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.unwrap(), context.unwrap());

        let (mut corners, mut painter, mut layerer, mut over, mut smooth, mut numbers) = (None, None, None, None, None, None);
        device.CreateVertexShader(&compiled(s!("corners"), s!("vs_4_0"))?, None, Some(&mut corners))?;
        device.CreatePixelShader(&compiled(s!("paint"), s!("ps_4_0"))?, None, Some(&mut painter))?;
        device.CreatePixelShader(&compiled(s!("layer"), s!("ps_4_0"))?, None, Some(&mut layerer))?;
        // A layer's colors come already multiplied by how solid they are.
        let mut blend = D3D11_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        device.CreateBlendState(&blend, Some(&mut over))?;
        let everywhere = on_card(&device, &[255; 4], 1, 1)?;
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        device.CreateSamplerState(&sampler, Some(&mut smooth))?;
        let buffer = D3D11_BUFFER_DESC { ByteWidth: size_of::<Numbers>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
        device.CreateBuffer(&buffer, None, Some(&mut numbers))?;

        let mut outputs = Vec::new();
        if let Err(error) = Self::with_outputs(&device, &screens, &mut outputs) {
            for output in outputs {
                let _ = DestroyWindow(output.window);
            }
            return Err(error);
        }
        let pieces = vec![None; outputs.len()];
        Ok(Self {
            outputs,
            device,
            context,
            corners: corners.unwrap(),
            painter: painter.unwrap(),
            layerer: layerer.unwrap(),
            over: over.unwrap(),
            everywhere,
            stage: None,
            off: None,
            smalls: Vec::new(),
            owner: behind::owner(),
            smooth: smooth.unwrap(),
            numbers: numbers.unwrap(),
            pace: screens.first().and_then(|screen| output_of(screen)),
            picture: None,
            how: How { speed: 1.0, ..Default::default() },
            pieces,
            shown: false,
            paused: false,
            failed: false,
            changed: false,
            seconds: 0.0,
            feel: [0.0; 4],
            listener: None,
            deaf_since: None,
            drawn: Instant::now(),
            checked: Instant::now(),
        })
    }

    /// Makes a window for each screen, with a surface of the graphics card in it.
    unsafe fn with_outputs(device: &ID3D11Device, screens: &[Screen], outputs: &mut Vec<Output>) -> windows::core::Result<()> {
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
            let made = factory.CreateSwapChainForHwnd(device, window, &description, None, None).and_then(|swap_chain| {
                let mut target = None;
                device.CreateRenderTargetView(&swap_chain.GetBuffer::<ID3D11Texture2D>(0)?, None, Some(&mut target))?;
                Ok((swap_chain, target.ok_or_else(windows::core::Error::empty)?))
            });
            match made {
                Ok((swap_chain, target)) => {
                    let _ = factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER);
                    outputs.push(Output { screen: screen.clone(), window, swap_chain, target });
                }
                Err(error) => {
                    let _ = DestroyWindow(window);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Goes on until a window is closed, or the screens are no longer where they were.
    unsafe fn run(&mut self, tell: Tell) {
        let mut message = MSG::default();
        loop {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let mine = message.hwnd == self.outputs[0].window;
                match message.message {
                    WM_QUIT => return,
                    OPEN if mine => {
                        let file = Box::from_raw(message.lParam.0 as *mut PathBuf);
                        if self.open(&file).is_err() {
                            self.fail(tell);
                        }
                    }
                    HOW if mine => {
                        self.how = *Box::from_raw(message.lParam.0 as *mut How);
                        self.lay_out();
                    }
                    PAUSE if mine => {
                        self.paused = message.wParam.0 != 0;
                        self.drawn = Instant::now();
                        if self.paused {
                            // Nothing listens while nothing moves.
                            self.listener = None;
                        }
                    }
                    _ => {
                        DispatchMessageW(&message);
                    }
                }
            }
            let there = self.picture.is_some() && !self.failed;
            let flowing = there && !self.paused && self.flows();
            let following = there && !self.paused && self.follows();
            if !(flowing || following || (there && self.changed)) {
                let _ = WaitMessage();
                continue;
            }
            if self.checked.elapsed() > Duration::from_secs(2) {
                self.checked = Instant::now();
                if !self.in_place() {
                    return;
                }
            }
            if self.changed {
                self.draw(tell);
            } else if flowing {
                // The screen sets the pace, and every second or third of its pictures gets a new drawing.
                self.wait_for_screen();
                if self.drawn.elapsed() + Duration::from_millis(3) < FRAME {
                    continue;
                }
                if following {
                    self.feel_now();
                }
                self.draw(tell);
            } else {
                // Only the music and the mouse move it: a look thirty times a second, and a drawing when one of them changed.
                MsgWaitForMultipleObjects(None, false, FRAME.as_millis() as u32, QS_ALLINPUT);
                if self.feel_now() {
                    self.draw(tell);
                }
            }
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

    /// Looks where the mouse is and how loud the music is, and lets what the picture feels glide towards
    /// that. Says whether it changed enough to be seen.
    unsafe fn feel_now(&mut self) -> bool {
        let look = self.look();
        let (mouse, beat) = self.stage.as_ref().map_or((false, false), |stage| stage.wants);
        let mut aim = [0.0f32; 4];
        if look.mouse > 0.0 || mouse {
            let mut at = POINT::default();
            if GetCursorPos(&mut at).is_ok() {
                let (left, top, wide, high) = self.place();
                aim[0] = ((at.x - left) as f32 / wide as f32 * 2.0 - 1.0).clamp(-1.0, 1.0);
                aim[1] = ((at.y - top) as f32 / high as f32 * 2.0 - 1.0).clamp(-1.0, 1.0);
            }
        }
        if look.music > 0.0 || beat {
            if self.listener.is_none() && self.deaf_since.is_none_or(|since| since.elapsed() > Duration::from_secs(3)) {
                self.listener = Listener::open().ok();
                self.deaf_since = self.listener.is_none().then(Instant::now);
            }
            match self.listener.as_mut().map(|listener| listener.look()) {
                Some(Ok(bars)) => {
                    // The beat is in the low tones, which are the first bars.
                    aim[2] = bars[..8].iter().sum::<f32>() / 8.0;
                    aim[3] = bars.iter().sum::<f32>() / bars.len() as f32;
                }
                // The device is gone, or another one is the usual one now.
                Some(Err(_)) => self.listener = None,
                None => {}
            }
        } else {
            self.listener = None;
        }
        let mut changed = false;
        for (at, (now, aim)) in self.feel.iter_mut().zip(aim).enumerate() {
            // The mouse glides. A beat comes at once and fades slowly.
            let pull = match at {
                0 | 1 => 0.14,
                2 if aim > *now => 0.6,
                _ => 0.16,
            };
            let mut next = *now + (aim - *now) * pull;
            if (aim - next).abs() < 0.001 {
                next = aim;
            }
            changed |= (next - *now).abs() > 0.0004;
            *now = next;
        }
        changed
    }

    /// Waits until the screen has shown a picture.
    unsafe fn wait_for_screen(&self) {
        let before = Instant::now();
        let waited = self.pace.as_ref().is_some_and(|o| o.WaitForVBlank().is_ok());
        // A screen that is off answers at once.
        if !waited || before.elapsed() < Duration::from_millis(2) {
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// The smallest rectangle around all screens of the place: left, top, width, height.
    fn place(&self) -> (i32, i32, i32, i32) {
        if let Some(off) = self.off.as_ref().filter(|_| self.outputs.is_empty()) {
            return (0, 0, off.size.0 as i32, off.size.1 as i32);
        }
        let screens = self.outputs.iter().map(|output| &output.screen);
        let left = screens.clone().map(|s| s.left).min().unwrap_or(0);
        let top = screens.clone().map(|s| s.top).min().unwrap_or(0);
        let right = screens.clone().map(|s| s.left + s.width).max().unwrap_or(1);
        let bottom = screens.map(|s| s.top + s.height).max().unwrap_or(1);
        (left, top, (right - left).max(1), (bottom - top).max(1))
    }

    /// What lies over all of it: the scene's own, or what was chosen for a plain picture.
    fn look(&self) -> Look {
        self.stage.as_ref().map_or(self.how.look, |stage| stage.look)
    }

    /// Whether it moves all the time, by itself.
    fn flows(&self) -> bool {
        self.look().flows() || self.stage.as_ref().is_some_and(|stage| stage.alive || stage.layers.iter().any(|drawn| drawn.layer.waves > 0.0))
    }

    /// Whether it follows the music or the mouse: by what lies over all of it, or by a rule.
    fn follows(&self) -> bool {
        self.look().follows() || self.stage.as_ref().is_some_and(|stage| stage.wants.0 || stage.wants.1)
    }

    /// Reads the picture or the scene and puts it on the graphics card. Until then the old one stays.
    unsafe fn open(&mut self, file: &Path) -> windows::core::Result<()> {
        self.shown = false;
        self.failed = false;
        if made::is_scene(file) {
            return self.open_scene(file);
        }
        let (_, _, wide, high) = self.place();
        let (pixels, wide, high) = read(file, (wide as u32, high as u32))?;
        self.picture = Some((on_card(&self.device, &pixels, wide, high)?, (wide, high)));
        self.stage = None;
        self.lay_out();
        Ok(())
    }

    /// Reads a scene that was made in the editor: each layer's picture, and the sheet they are drawn onto.
    unsafe fn open_scene(&mut self, file: &Path) -> windows::core::Result<()> {
        let none = windows::core::Error::empty;
        let scene = made::read(file).ok_or_else(none)?;
        let folder = file.parent().ok_or_else(none)?;
        // The sheet: as large as the scene is when it fills the place, and never more than every graphics card can hold.
        let (_, _, place_wide, place_high) = self.place();
        let (wide, high) = (scene.size.0.max(1) as f64, scene.size.1.max(1) as f64);
        let smaller = (place_wide as f64 / wide).max(place_high as f64 / high).min(8192.0 / wide.max(high)).min(1.0);
        let size = (((wide * smaller).round() as u32).max(1), ((high * smaller).round() as u32).max(1));

        let mut layers = Vec::new();
        for layer in scene.layers.iter().filter(|layer| !layer.hidden && layer.opacity > 0.0) {
            let rules = [Rule::read(&layer.move_x), Rule::read(&layer.move_y), Rule::read(&layer.grow)];
            let kind = layer.number().unwrap_or(0.0);
            if kind > 0.0 {
                // Drawn by the graphics card itself: there is no picture to read.
                layers.push(Drawn { layer: layer.clone(), picture: self.everywhere.clone(), painted: None, shape: layer.shape.clamp(0.05, 20.0), kind, rules });
                continue;
            }
            // Each picture as large as it is shown. One that can't be read is left out.
            let shown = ((layer.wide * size.0 as f32).ceil() as u32).max(1);
            let Ok((pixels, wide, high)) = read(&folder.join(&layer.file), (shown, 1)) else { continue };
            let Ok(picture) = on_card(&self.device, &pixels, wide, high) else { continue };
            let painted = layer.painted.as_ref().and_then(|name| read(&folder.join(name), (8192, 8192)).ok()).and_then(|(pixels, wide, high)| on_card(&self.device, &pixels, wide, high).ok());
            layers.push(Drawn { layer: layer.clone(), picture, painted, shape: high as f32 / wide as f32, kind, rules });
        }
        if layers.is_empty() {
            return Err(none());
        }

        let description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut texture, mut sheet, mut view) = (None, None, None);
        self.device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(none)?;
        self.device.CreateRenderTargetView(&texture, None, Some(&mut sheet))?;
        self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
        self.picture = Some((view.ok_or_else(none)?, size));
        // The waves and colors belong to the layers. Over the whole scene lies only the rest.
        let look = Look { waves: 0.0, brightness: 0.0, contrast: 0.0, color: 0.0, hue: 0.0, ..scene.look.tidy() };
        let asked = |what: fn(&Rule) -> bool| layers.iter().any(|drawn| drawn.rules.iter().flatten().any(what));
        let alive = asked(|_| true) || layers.iter().any(|drawn| drawn.kind > 0.0);
        let wants = (asked(|rule| rule.mouse), asked(|rule| rule.beat));
        self.stage = Some(Stage { look, layers, sheet: sheet.ok_or_else(none)?, size, alive, wants });
        self.lay_out();
        Ok(())
    }

    /// Works out which part of the picture each screen shows.
    fn lay_out(&mut self) {
        if let Some((_, size)) = &self.picture {
            let mut screens: Vec<Screen> = self.outputs.iter().map(|output| output.screen.clone()).collect();
            if let Some(off) = self.off.as_ref().filter(|_| screens.is_empty()) {
                // Without a screen, the sheet stands in for one.
                screens.push(Screen { id: String::new(), number: 0, main: true, left: 0, top: 0, width: off.size.0 as i32, height: off.size.1 as i32 });
            }
            self.pieces = pieces(*size, self.how.fit, &screens);
            self.smalls.resize_with(self.pieces.len(), || None);
        }
        self.changed = true;
    }

    unsafe fn fail(&mut self, tell: Tell) {
        self.picture = None;
        self.stage = None;
        self.shown = false;
        self.failed = true;
        for output in &self.outputs {
            let _ = ShowWindow(output.window, SW_HIDE);
        }
        tell(Event::Failed);
    }

    /// Draws the picture on every screen, as it looks at this moment.
    unsafe fn draw(&mut self, tell: Tell) {
        if self.picture.is_none() {
            return;
        }
        let now = Instant::now();
        if !self.paused {
            // A long gap, as after a pause, does not make the effects jump. The time starts over every hour,
            // because the graphics card counts with few digits.
            let passed = now.duration_since(self.drawn).as_secs_f32().min(0.1);
            self.seconds = (self.seconds + passed * self.how.speed.clamp(0.25, 2.0)) % 3600.0;
        }
        self.drawn = now;
        self.changed = false;
        if self.paint() {
            return self.fail(tell);
        }
        if !self.shown {
            self.shown = true;
            for output in &self.outputs {
                let _ = ShowWindow(output.window, SW_SHOWNA);
            }
            tell(Event::Playing);
        }
    }

    /// The drawing itself, as things are at `self.seconds`: onto every screen, or onto the sheet that
    /// stands in for one. Says whether the graphics card was lost.
    unsafe fn paint(&mut self) -> bool {
        let Some((picture, _)) = self.picture.clone() else { return false };
        let look = self.look();
        let (left, top, wide, high) = self.place();
        let high = high as f32;
        let context = &self.context;
        context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.VSSetShader(&self.corners, None);
        context.PSSetSamplers(0, Some(&[Some(self.smooth.clone())]));
        context.PSSetConstantBuffers(0, Some(&[Some(self.numbers.clone())]));
        if let Some(stage) = &self.stage {
            // A scene: first its layers onto the sheet, each over the ones below it.
            context.PSSetShaderResources(0, Some(&[None, None]));
            context.OMSetRenderTargets(Some(&[Some(stage.sheet.clone())]), None);
            context.ClearRenderTargetView(&stage.sheet, &[0.0, 0.0, 0.0, 1.0]);
            context.OMSetBlendState(&self.over, None, u32::MAX);
            context.PSSetShader(&self.layerer, None);
            let (sheet_wide, sheet_high) = (stage.size.0 as f32, stage.size.1 as f32);
            // What the rules are worked out with.
            let values = Values { t: self.seconds, mouse_x: self.feel[0], mouse_y: self.feel[1], beat: self.feel[2] };
            let by = |rule: &Option<Rule>| rule.as_ref().map_or(0.0, |rule| rule.at(&values));
            for drawn in &stage.layers {
                let layer = &drawn.layer;
                let wide = layer.wide * (1.0 + by(&drawn.rules[2])).clamp(0.05, 8.0) * sheet_wide;
                let high = wide * drawn.shape;
                let (left, top) = ((layer.x + by(&drawn.rules[0])) * sheet_wide - wide / 2.0, (layer.y + by(&drawn.rules[1])) * sheet_high - high / 2.0);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: left, TopLeftY: top, Width: wide, Height: high, MinDepth: 0.0, MaxDepth: 1.0 }]));
                let numbers = Numbers {
                    from: [0.0, 0.0, 1.0, 1.0],
                    place: [left / sheet_high, top / sheet_high, wide / sheet_high, high / sheet_high],
                    effects: [layer.waves, drawn.kind, layer.amount, 0.0],
                    colors: [layer.brightness, layer.contrast, layer.color, layer.hue],
                    clock: [self.seconds, sheet_wide / sheet_high, layer.opacity, 0.0],
                    more: [0.0; 4],
                    feel: [0.0; 4],
                };
                context.UpdateSubresource(&self.numbers, 0, None, &numbers as *const Numbers as *const c_void, 0, 0);
                let painted = drawn.painted.clone().unwrap_or_else(|| self.everywhere.clone());
                context.PSSetShaderResources(0, Some(&[Some(drawn.picture.clone()), Some(painted)]));
                context.Draw(3, 0);
            }
            context.OMSetBlendState(None, None, u32::MAX);
        }
        context.PSSetShader(&self.painter, None);
        let mut lost = false;
        let mut copied = false;
        for at in 0..self.pieces.len() {
            // A screen, or the sheet that stands in for one.
            let output = self.outputs.get(at);
            let (target, corner) = match (output, &self.off) {
                (Some(output), _) => (&output.target, (output.screen.left, output.screen.top)),
                (None, Some(off)) => (&off.target, (0, 0)),
                (None, None) => break,
            };
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.PSSetShaderResources(0, Some(&[Some(picture.clone())]));
            // Black where the picture does not reach.
            context.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]);
            if let Some(Piece { from, to }) = self.pieces[at] {
                let (to_wide, to_high) = ((to.right - to.left) as f32, (to.bottom - to.top) as f32);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: to.left as f32, TopLeftY: to.top as f32, Width: to_wide, Height: to_high, MinDepth: 0.0, MaxDepth: 1.0 }]));
                let numbers = Numbers {
                    from: [from.left, from.top, from.right - from.left, from.bottom - from.top],
                    place: [(corner.0 + to.left - left) as f32 / high, (corner.1 + to.top - top) as f32 / high, to_wide / high, to_high / high],
                    effects: [look.waves, look.light, look.rain, look.snow],
                    colors: [look.brightness, look.contrast, look.color, look.hue],
                    clock: [self.seconds, wide as f32 / high, 0.0, 0.0],
                    more: [look.depth, look.music, look.mouse, 0.0],
                    feel: self.feel,
                };
                context.UpdateSubresource(&self.numbers, 0, None, &numbers as *const Numbers as *const c_void, 0, 0);
                context.Draw(3, 0);
            }
            // A small copy of the same drawing for the glass of this screen's widgets, while there are any.
            // Without a screen it goes under the name of no screen, which only tests ask for.
            let (name, whole) = match (output, &self.off) {
                (Some(output), _) => (output.screen.id.as_str(), (output.screen.width, output.screen.height)),
                (None, Some(off)) => ("", (off.size.0 as i32, off.size.1 as i32)),
                (None, None) => break,
            };
            if behind::wanted(name) {
                if self.smalls[at].is_none() {
                    self.smalls[at] = behind::Small::new(&self.device, whole.0, whole.1).ok();
                }
                if let Some(small) = &self.smalls[at] {
                    context.OMSetRenderTargets(Some(&[Some(small.target.clone())]), None);
                    context.ClearRenderTargetView(&small.target, &[0.0, 0.0, 0.0, 1.0]);
                    if let Some(Piece { to, .. }) = self.pieces[at] {
                        let (left, top, right, bottom) = small.part(whole, to.left, to.top, to.right, to.bottom);
                        context.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: left as f32, TopLeftY: top as f32, Width: (right - left) as f32, Height: (bottom - top) as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
                        // The numbers are still the ones of this screen's own drawing.
                        context.Draw(3, 0);
                    }
                    behind::drawn(name, self.owner, small);
                    copied = true;
                }
            } else if self.smalls[at].take().is_some() {
                behind::gone(self.owner, Some(name));
            }
            // This fails when the graphics card was taken away, as after a driver update.
            if let Some(output) = output {
                lost |= output.swap_chain.Present(0, DXGI_PRESENT(0)).is_err();
            }
        }
        if copied {
            // So that the widgets' own graphics card tools see the copies now.
            context.Flush();
        }
        lost
    }

    /// Copies what was drawn without a window into `pixels`, as rows of blue, green, red and alpha.
    unsafe fn read_off(&self, pixels: &mut [u8]) -> windows::core::Result<()> {
        let off = self.off.as_ref().ok_or_else(windows::core::Error::empty)?;
        self.context.CopyResource(&off.copy, &off.sheet);
        let mut read = D3D11_MAPPED_SUBRESOURCE::default();
        self.context.Map(&off.copy, 0, D3D11_MAP_READ, 0, Some(&mut read))?;
        let row = off.size.0 as usize * 4;
        for (number, into) in pixels.chunks_exact_mut(row).take(off.size.1 as usize).enumerate() {
            // The graphics card may keep its rows further apart than they are long.
            into.copy_from_slice(std::slice::from_raw_parts((read.pData as *const u8).add(number * read.RowPitch as usize), row));
        }
        self.context.Unmap(&off.copy, 0);
        Ok(())
    }
}

/// Draws a picture or a scene without any window: `frames` drawings of this size, `rate` of them for
/// each second of its time. Each one is handed to `each` as rows of blue, green, red and alpha, and
/// `each` says whether to go on. The music and the mouse are taken to be still.
pub fn render(file: &Path, how: How, size: (u32, u32), frames: u32, rate: f32, mut each: impl FnMut(u32, &[u8]) -> bool) -> Result<(), ()> {
    // SAFETY: everything made here is used and dropped on this thread, before it gives up its use of COM.
    unsafe {
        let mine = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let done = (|| -> windows::core::Result<bool> {
            let mut drawer = Drawer::new(Vec::new())?;
            drawer.off = Some(Off::new(&drawer.device, size)?);
            drawer.how = how;
            drawer.open(file)?;
            let mut pixels = vec![0u8; size.0 as usize * size.1 as usize * 4];
            for frame in 0..frames {
                drawer.seconds = frame as f32 / rate * how.speed.clamp(0.25, 2.0);
                if drawer.paint() {
                    return Ok(false);
                }
                drawer.read_off(&mut pixels)?;
                if !each(frame, &pixels) {
                    return Ok(false);
                }
            }
            Ok(true)
        })();
        if mine {
            CoUninitialize();
        }
        if matches!(done, Ok(true)) { Ok(()) } else { Err(()) }
    }
}

impl Drop for Drawer {
    fn drop(&mut self) {
        behind::gone(self.owner, None);
        // SAFETY: on the thread that made them.
        unsafe {
            for output in &self.outputs {
                if IsWindow(Some(output.window)).as_bool() {
                    let _ = DestroyWindow(output.window);
                }
            }
        }
    }
}

/// Reads a picture file as rows of blue, green, red and alpha, with its width and height. A picture
/// that is larger than its place needs is made smaller here, once and well, which also saves memory.
pub(crate) unsafe fn read(file: &Path, place: (u32, u32)) -> windows::core::Result<(Vec<u8>, u32, u32)> {
    let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let frame = imaging.CreateDecoderFromFilename(&HSTRING::from(file), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
    let (mut wide, mut high) = (0, 0);
    frame.GetSize(&mut wide, &mut high)?;
    if wide == 0 || high == 0 {
        return Err(windows::core::Error::empty());
    }
    let turn = turn_of(&frame);
    let colors = imaging.CreateFormatConverter()?;
    colors.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;

    // The place as the picture sees it before it is turned upright.
    let sideways = turn == WICBitmapTransformRotate90 || turn == WICBitmapTransformRotate270;
    let (place_wide, place_high) = if sideways { (place.1, place.0) } else { place };
    // As large as it is when it fills the place, and never more than every graphics card can hold.
    let smaller = (place_wide as f64 / wide as f64).max(place_high as f64 / high as f64).min(8192.0 / wide.max(high) as f64).min(1.0);
    let (wide, high) = (((wide as f64 * smaller).round() as u32).max(1), ((high as f64 * smaller).round() as u32).max(1));
    let scaler = imaging.CreateBitmapScaler()?;
    scaler.Initialize(&colors, wide, high, WICBitmapInterpolationModeFant)?;
    // Kept in memory first: turning asks for single points, which is slow straight from a file.
    let kept = imaging.CreateBitmapFromSource(&scaler, WICBitmapCacheOnLoad)?;
    let turned = imaging.CreateBitmapFlipRotator()?;
    turned.Initialize(&kept, turn)?;
    let (mut wide, mut high) = (0, 0);
    turned.GetSize(&mut wide, &mut high)?;
    let mut pixels = vec![0u8; wide as usize * high as usize * 4];
    turned.CopyPixels(std::ptr::null(), wide * 4, &mut pixels)?;
    Ok((pixels, wide, high))
}

/// Puts a picture on the graphics card, from rows of blue, green, red and alpha.
unsafe fn on_card(device: &ID3D11Device, pixels: &[u8], wide: u32, high: u32) -> windows::core::Result<ID3D11ShaderResourceView> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: wide,
        Height: high,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr() as *const c_void, SysMemPitch: wide * 4, SysMemSlicePitch: 0 };
    let (mut texture, mut view) = (None, None);
    device.CreateTexture2D(&description, Some(&data), Some(&mut texture))?;
    device.CreateShaderResourceView(&texture.ok_or_else(windows::core::Error::empty)?, None, Some(&mut view))?;
    view.ok_or_else(windows::core::Error::empty)
}

/// How a photo must be turned to stand upright. Cameras and phones write that into the file.
unsafe fn turn_of(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    let mut value = PROPVARIANT::default();
    let read = frame.GetMetadataQueryReader().and_then(|about| about.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value));
    // The number is a small whole one. Anything else is taken as "upright".
    let number = read.ok().filter(|_| value.Anonymous.Anonymous.vt == VT_UI2).map(|_| value.Anonymous.Anonymous.Anonymous.uiVal);
    match number {
        Some(2) => WICBitmapTransformFlipHorizontal,
        Some(3) => WICBitmapTransformRotate180,
        Some(4) => WICBitmapTransformFlipVertical,
        Some(6) => WICBitmapTransformRotate90,
        Some(8) => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

/// Makes one of the two programs in `PAINTER` ready for the graphics card.
unsafe fn compiled(name: PCSTR, kind: PCSTR) -> windows::core::Result<Vec<u8>> {
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let whole = format!("{PAINTER_START}{PAINTER}");
    let made = D3DCompile(whole.as_ptr() as *const c_void, whole.len(), PCSTR::null(), None, None, name, kind, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut errors));
    if cfg!(debug_assertions) {
        if let Some(errors) = &errors {
            eprintln!("{}", String::from_utf8_lossy(std::slice::from_raw_parts(errors.GetBufferPointer() as *const u8, errors.GetBufferSize())));
        }
    }
    made?;
    let code = code.ok_or_else(windows::core::Error::empty)?;
    Ok(std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()).to_vec())
}

/// The programs that run on the graphics card, in two parts. This first part is only for the desktop:
/// what the programs are given, and `corners`, which lays one big triangle over the part that is drawn.
const PAINTER_START: &str = r"
Texture2D picture : register(t0);
Texture2D painted : register(t1);
SamplerState smooth : register(s0);

cbuffer Numbers : register(b0) {
    float4 from;     // the part of the picture that is drawn here: left, top, width, height, from 0 to 1
    float4 place;    // where that part lies in the whole place: left, top, width, height, in heights of the place
    float4 effects;  // waves, light, rain, snow, each from 0 to 1
    float4 colors;   // brightness, contrast, color (each from -1 to 1), turn of the colors in degrees
    float4 clock;    // seconds, and the width of the place in its heights
    float4 more;     // 3D, music, mouse: how strong each is, from 0 to 1
    float4 feel;     // where the mouse is, from -1 to 1 each way, then the beat and the loudness of the music, from 0 to 1
};

struct Corner {
    float4 position : SV_Position;
    float2 at : TEXCOORD0;
};

Corner corners(uint number : SV_VertexID) {
    Corner corner;
    corner.at = float2((number << 1) & 2, number & 2);
    corner.position = float4(corner.at * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return corner;
}
";

/// The second part gives every point its color: `paint` for a picture or a finished scene, with what
/// lies over all of it, and `layer` for one layer of a scene, on the scene's sheet.
///
/// The editor's preview runs this very text, changed word for word into the browser's language (see
/// `edPrograms` in `src/editor.js`). So it keeps to what both understand: every number that is not whole
/// has its point, a whole number is turned with `float(...)` before it is counted with, and the words
/// `[branch]`, `.Sample(smooth, ` and ` : SV_Target` are written exactly like this.
const PAINTER: &str = r"
// A number from 0 to 1 that looks random, and is always the same for the same point.
float chance(float2 seed) {
    seed = frac(seed * float2(123.34, 456.21));
    seed += dot(seed, seed + 45.32);
    return frac(seed.x * seed.y);
}

// The same, but changing softly from point to point, like clouds.
float cloud(float2 seed) {
    float2 whole = floor(seed);
    float2 part = frac(seed);
    part = part * part * (3.0 - 2.0 * part);
    float above = lerp(chance(whole), chance(whole + float2(1.0, 0.0)), part.x);
    float below = lerp(chance(whole + float2(0.0, 1.0)), chance(whole + float2(1.0, 1.0)), part.x);
    return lerp(above, below, part.y);
}

// What follows is drawn without a picture. Each is given the point in its box, from 0 to 1 each way,
// the box's width and height, the seconds, and how much of it there is to be. The colors go out
// multiplied by how solid each point is.

// Sparks that rise from the bottom of their box, flicker and die out.
float4 sparks(float2 at, float2 size, float seconds, float amount) {
    float glow = 0.0;
    for (int sheet = 0; sheet < 3; sheet++) {
        float boxes = 6.0 + 4.0 * float(sheet);
        float2 grid = float2(at.x, at.y * size.y / size.x) * boxes;
        grid.y += seconds * (1.2 + 0.4 * float(sheet));
        float row = floor(grid.y);
        grid.x += 0.41 * row + 0.25 * sin(seconds * 1.7 + row * 1.9 + float(sheet));
        float2 box = floor(grid);
        float2 inside = frac(grid);
        float pick = chance(box + 23.0 * float(sheet));
        float2 middle = 0.5 + 0.6 * (float2(frac(pick * 57.13), frac(pick * 113.71)) - 0.5);
        float radius = 0.07 + 0.09 * frac(pick * 271.9);
        float alive = 0.65 + 0.35 * sin(seconds * (5.0 + 9.0 * frac(pick * 31.7)) + pick * 50.0);
        glow += (1.0 - smoothstep(radius * 0.15, radius, length(inside - middle))) * step(pick, 0.15 + 0.6 * amount) * alive;
    }
    // Strong at the bottom, gone at the top, and none at the sides.
    glow = saturate(glow) * smoothstep(0.0, 0.55, at.y) * sin(3.14159 * at.x);
    float3 fire = lerp(float3(1.0, 0.35, 0.05), float3(1.0, 0.9, 0.5), glow);
    return float4(fire * glow, glow * 0.7);
}

// Smoke that rises from the bottom middle of its box, spreads and thins out.
float4 smoke(float2 at, float2 size, float seconds, float amount) {
    float2 grid = float2(at.x, at.y * size.y / size.x) * 3.0;
    grid.y += seconds * 0.35;
    grid.x += 0.25 * sin(at.y * 4.0 + seconds * 0.4);
    float thick = cloud(grid) * 0.55 + cloud(grid * 2.1 + 7.0) * 0.3 + cloud(grid * 4.3 + 19.0) * 0.15;
    float reach = lerp(0.5, 0.12, at.y);
    float plume = 1.0 - smoothstep(0.0, reach, abs(at.x - 0.5));
    float fade = smoothstep(0.0, 0.4, at.y) * (1.0 - smoothstep(0.85, 1.0, at.y));
    float solid = saturate(smoothstep(0.2, 0.85, thick) * plume * fade * (0.5 + 0.9 * amount));
    return float4(float3(0.78, 0.78, 0.8) * solid, solid);
}

// A night sky, darker at the top.
float3 night(float2 at) {
    return lerp(float3(0.02, 0.03, 0.09), float3(0.07, 0.09, 0.2), at.y);
}

// The light of stars that twinkle, at a point of a sky that is one high.
float starlight(float2 sky, float seconds, float amount) {
    float light = 0.0;
    for (int sheet = 0; sheet < 3; sheet++) {
        float boxes = 18.0 + 14.0 * float(sheet);
        float2 grid = sky * boxes + float2(seconds * 0.01 * (1.0 + float(sheet)), 0.0);
        float2 box = floor(grid);
        float2 inside = frac(grid);
        float pick = chance(box + 29.0 * float(sheet));
        float2 middle = 0.5 + 0.7 * (float2(frac(pick * 57.13), frac(pick * 113.71)) - 0.5);
        float radius = 0.035 + 0.06 * frac(pick * 271.9);
        float twinkle = 0.55 + 0.45 * sin(seconds * (0.8 + 2.5 * frac(pick * 31.7)) + pick * 40.0);
        light += (1.0 - smoothstep(0.0, radius, length(inside - middle))) * step(pick, 0.1 + 0.6 * amount) * twinkle;
    }
    return saturate(light);
}

float4 stars(float2 at, float2 size, float seconds, float amount) {
    float light = starlight(float2(at.x * size.x / size.y, at.y), seconds, amount);
    return float4(saturate(night(at) + float3(light, light, light)), 1.0);
}

// Northern lights: three curtains of green that turns violet higher up, waving over a night sky.
float4 aurora(float2 at, float2 size, float seconds, float amount) {
    float2 sky = float2(at.x * size.x / size.y, at.y);
    float faint = 0.5 * starlight(sky, seconds, 0.3);
    float3 color = night(at) + float3(faint, faint, faint);
    for (int band = 0; band < 3; band++) {
        float shift = float(band);
        float foot = 0.62 - 0.14 * shift + 0.10 * (cloud(float2(sky.x * 1.6 + seconds * 0.05 + shift * 7.0, shift)) - 0.5) + 0.03 * sin(sky.x * 6.0 + seconds * 0.3 + shift);
        float above = foot - at.y;
        float rays = 0.55 + 0.45 * cloud(float2(sky.x * 26.0 + shift * 13.0, seconds * 0.25 + shift));
        float glow = smoothstep(-0.05, 0.01, above) * exp(-max(above, 0.0) * (3.5 + 1.5 * shift)) * rays;
        float3 tone = lerp(float3(0.15, 1.0, 0.45), float3(0.6, 0.3, 1.0), saturate(above * 5.0));
        color += tone * glow * (0.35 + 0.65 * amount) * (0.9 - 0.2 * shift);
    }
    return float4(saturate(color), 1.0);
}

// Large soft dots of light that float slowly upwards.
float4 dots(float2 at, float2 size, float seconds, float amount) {
    float2 sky = float2(at.x * size.x / size.y, at.y);
    float3 color = lerp(float3(0.06, 0.03, 0.16), float3(0.16, 0.06, 0.24), at.y);
    for (int sheet = 0; sheet < 3; sheet++) {
        float boxes = 3.5 + 2.5 * float(sheet);
        float2 grid = sky * boxes;
        grid.y += seconds * (0.12 + 0.05 * float(sheet));
        float row = floor(grid.y);
        grid.x += 0.37 * row + 0.2 * sin(seconds * 0.3 + row * 2.1 + float(sheet) * 1.3);
        float2 box = floor(grid);
        float2 inside = frac(grid);
        float pick = chance(box + 31.0 * float(sheet));
        float2 middle = 0.5 + 0.4 * (float2(frac(pick * 57.13), frac(pick * 113.71)) - 0.5);
        float radius = 0.12 + 0.16 * frac(pick * 271.9);
        float soft = (1.0 - smoothstep(radius * 0.55, radius, length(inside - middle))) * step(pick, 0.2 + 0.7 * amount);
        float3 tone = lerp(float3(1.0, 0.55, 0.75), float3(0.5, 0.7, 1.0), frac(pick * 7.3));
        color += tone * soft * (0.16 + 0.1 * frac(pick * 3.1));
    }
    return float4(saturate(color), 1.0);
}

// One layer of a scene. Here `place` is where the layer lies on the sheet, `effects.x` its waves,
// `effects.y` what it is (0 is a picture, the rest as in `made::KINDS`), `effects.z` how much of that
// there is, and `clock.z` how solid it is. Its colors come, and go out, multiplied by how solid each point is.
float4 layer(Corner corner) : SV_Target {
    float seconds = clock.x;
    float2 here = place.xy + corner.at * place.zw;
    float4 color;
    [branch] if (effects.y < 0.5) {
        float2 spot = corner.at;
        [branch] if (effects.x > 0.0) {
            // The waves move only where it was painted.
            float2 reach = effects.x * 0.011 / place.zw * painted.Sample(smooth, corner.at).r;
            float2 flow = here * 4.5;
            float2 push = float2(cloud(flow + float2(0.0, seconds * 0.33)), cloud(flow * 1.3 + float2(31.7, -seconds * 0.27))) - 0.5;
            push += 0.3 * float2(sin(here.y * 19.0 + seconds * 1.3), cos(here.x * 15.0 + seconds * 1.05));
            spot = 0.5 + (spot - 0.5) * (1.0 - 2.0 * reach) + push * reach;
        }
        color = picture.Sample(smooth, spot);
    } else if (effects.y < 1.5) {
        color = sparks(corner.at, place.zw, seconds, effects.z);
    } else if (effects.y < 2.5) {
        color = smoke(corner.at, place.zw, seconds, effects.z);
    } else if (effects.y < 3.5) {
        color = aurora(corner.at, place.zw, seconds, effects.z);
    } else if (effects.y < 4.5) {
        color = stars(corner.at, place.zw, seconds, effects.z);
    } else {
        color = dots(corner.at, place.zw, seconds, effects.z);
    }
    [branch] if (colors.w != 0.0) {
        float turn = radians(colors.w);
        float3 axis = float3(0.57735, 0.57735, 0.57735);
        color.rgb = color.rgb * cos(turn) + cross(axis, color.rgb) * sin(turn) + axis * dot(axis, color.rgb) * (1.0 - cos(turn));
    }
    float grey = dot(color.rgb, float3(0.299, 0.587, 0.114));
    color.rgb = lerp(float3(grey, grey, grey), color.rgb, 1.0 + colors.z);
    color.rgb = (color.rgb - 0.5 * color.a) * (1.0 + colors.y) + 0.5 * color.a;
    color.rgb = clamp(color.rgb * (1.0 + colors.x), 0.0, color.a);
    return color * clock.z;
}

float4 paint(Corner corner) : SV_Target {
    float seconds = clock.x;
    // This point in the whole place.
    float2 here = place.xy + corner.at * place.zw;
    // How much of the picture one height of the place shows, and the picture's point at the place's corner.
    float2 per = from.zw / place.zw;
    float2 start = from.xy - place.xy * per;
    // What it follows, each as strong as was chosen.
    float2 mouse = feel.xy * more.z;
    float beat = feel.z * more.y;
    float loud = feel.w * more.y;

    // 3D: the picture is a sheet in space. It leans slowly by itself, and towards the mouse. The side
    // that comes nearer grows, the other one shrinks, and it is drawn a little larger so that no edge shows.
    float2 seen = here;
    [branch] if (more.x > 0.0) {
        float2 middle = float2(clock.y, 1.0) * 0.5;
        float2 off = (here - middle) / middle;
        float2 lean = more.x * 0.08 * (0.5 * float2(sin(seconds * 0.31), cos(seconds * 0.23)) + mouse);
        float most = more.x * 0.08 * (1.0 + 2.0 * more.z);
        seen = middle + off / (1.0 + dot(off, lean)) * (1.0 - most) * middle;
    }
    float2 spot = start + seen * per;

    // Drawn a little larger, so that the edges never show what lies outside the picture when the waves
    // and the mouse push it about. A beat brings it nearer for a moment.
    float2 reach = effects.x * 0.011 * per;
    float2 room = reach * (1.0 + 1.5 * more.y) + more.z * 0.02 * per;
    spot = 0.5 + (spot - 0.5) * (1.0 - 2.0 * room) * (1.0 - 0.03 * beat);
    // The picture goes a little the other way than the mouse, as when you look around.
    spot += mouse * 0.02 * per;

    // Waves: every point takes its color from a little beside itself, and that little flows. Loud music makes them higher.
    [branch] if (effects.x > 0.0) {
        float2 flow = here * 4.5;
        float2 push = float2(cloud(flow + float2(0.0, seconds * 0.33)), cloud(flow * 1.3 + float2(31.7, -seconds * 0.27))) - 0.5;
        push += 0.3 * float2(sin(here.y * 19.0 + seconds * 1.3), cos(here.x * 15.0 + seconds * 1.05));
        spot += push * reach * (1.0 + 1.5 * loud);
    }
    float3 color = picture.Sample(smooth, spot).rgb;

    // The colors. A beat makes the picture brighter for a moment.
    [branch] if (colors.w != 0.0) {
        float turn = radians(colors.w);
        float3 axis = float3(0.57735, 0.57735, 0.57735);
        color = color * cos(turn) + cross(axis, color) * sin(turn) + axis * dot(axis, color) * (1.0 - cos(turn));
    }
    float grey = dot(color, float3(0.299, 0.587, 0.114));
    color = lerp(float3(grey, grey, grey), color, 1.0 + colors.z);
    color = (color - 0.5) * (1.0 + colors.y) + 0.5;
    color = saturate(color * (1.0 + colors.x) * (1.0 + 0.22 * beat));

    // Light: beams from a sun above the picture, which drift and breathe. The sun moves a little with the
    // mouse, and a beat makes the beams stronger.
    [branch] if (effects.y > 0.0) {
        float2 away = here - float2(clock.y * (0.2 + 0.1 * mouse.x), -0.32);
        float turn = atan2(away.x, away.y);
        float beams = cloud(float2(turn * 7.0 + seconds * 0.045, seconds * 0.09)) * 0.65 + cloud(float2(turn * 19.0 - seconds * 0.06, 9.0 + seconds * 0.15)) * 0.35;
        beams = smoothstep(0.36, 0.84, beams);
        float near = saturate(1.0 - length(away) / 1.75);
        float glow = (beams * near * near + 0.22 * near * near * near) * (0.86 + 0.14 * sin(seconds * 0.55));
        float3 shine = float3(1.0, 0.92, 0.76) * saturate(glow * effects.y * 0.75 * (1.0 + 1.5 * beat));
        color = 1.0 - (1.0 - color) * (1.0 - shine);
    }

    // Rain: three sheets of short streaks, the nearer ones larger and faster. What is nearer also goes
    // further aside when the mouse moves, which gives the picture depth.
    [branch] if (effects.z > 0.0) {
        float wet = 0.0;
        for (int sheet = 0; sheet < 3; sheet++) {
            float size = 1.6 - 0.4 * float(sheet);
            float2 aside = here + mouse * 0.035 * size;
            float2 grid = float2(aside.x + aside.y * 0.09, aside.y) * float2(105.0, 4.0) / size;
            float column = floor(grid.x);
            float lane = chance(float2(column, 3.0 + float(sheet)));
            grid.y -= seconds * 5.5 * (0.75 + 0.5 * lane) + 17.0 * frac(lane * 91.7);
            float2 box = floor(grid);
            float2 inside = frac(grid);
            float drop = chance(box + 37.0 * float(sheet));
            // A little rain is a few drops: how many there are starts from none.
            float there = step(drop, 0.5 * effects.z);
            float middle = 0.5 + 0.6 * (frac(drop * 61.3) - 0.5);
            float streak = 1.0 - smoothstep(0.02, 0.08, abs(inside.x - middle));
            float tail = smoothstep(0.58, 1.0, inside.y) * (1.0 - smoothstep(0.97, 1.0, inside.y));
            wet += streak * tail * there * (0.6 - 0.14 * float(sheet));
        }
        color = lerp(color, float3(0.80, 0.86, 0.93), saturate(wet) * (0.45 + 0.3 * effects.z));
    }

    // Snow: four sheets of round flakes that sink and sway, the nearer ones larger and faster.
    [branch] if (effects.w > 0.0) {
        float white = 0.0;
        for (int sheet = 0; sheet < 4; sheet++) {
            float boxes = 13.0 + 9.0 * float(sheet);
            float2 grid = here * boxes + mouse * 0.5;
            grid.y -= seconds * (1.5 + 0.3 * float(sheet));
            float row = floor(grid.y);
            grid.x += 0.37 * row + 0.22 * sin(seconds * 0.7 + row * 2.1 + float(sheet) * 1.3);
            float2 box = floor(grid);
            float2 inside = frac(grid);
            float pick = chance(box + 17.0 * float(sheet));
            float2 middle = 0.5 + 0.56 * (float2(frac(pick * 57.13), frac(pick * 113.71)) - 0.5);
            float radius = 0.06 + 0.10 * frac(pick * 271.9);
            float there = step(pick, 0.6 * effects.w);
            white += (1.0 - smoothstep(radius * 0.35, radius, length(inside - middle))) * there * (0.95 - 0.16 * float(sheet));
        }
        color = lerp(color, float3(1.0, 1.0, 1.0), saturate(white) * 0.92);
    }
    return float4(color, 1.0);
}
";

/// The second part of the programs, for the editor's preview.
pub fn programs() -> &'static str {
    PAINTER
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Not a check: draws a picture with light rain and snow as it looks after seconds, minutes and
    /// most of an hour, to see that the effects stay as they were chosen. Needs `MMW_SHOTS` and
    /// `MMW_PICTURE`. Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn draws_after_a_long_time() {
        let shots = std::path::PathBuf::from(std::env::var_os("MMW_SHOTS").expect("MMW_SHOTS"));
        let picture = std::path::PathBuf::from(std::env::var_os("MMW_PICTURE").expect("MMW_PICTURE"));
        let look = Look { waves: 0.62, light: 0.27, rain: 0.06, snow: 0.09, brightness: -0.14, ..Default::default() };
        for seconds in [5.0f32, 600.0, 1800.0, 3500.0] {
            // Two drawings, the second one at this time.
            render(&picture, How { fit: Fit::Fill, speed: 1.0, look }, (1280, 720), 2, 1.0 / seconds, |frame, pixels| {
                if frame == 1 {
                    // SAFETY: the thread uses COM while `render` runs.
                    unsafe { crate::export::png(&shots.join(format!("long-{seconds}.png")), pixels, (1280, 720)).unwrap() };
                }
                true
            })
            .unwrap();
        }
    }
    /// Not a check: draws the new kinds of layer into pictures, and saves a short video and a GIF, to
    /// be looked at. Needs `MMW_SHOTS` (a folder for them) and `MMW_PICTURE` (a picture to start from).
    /// Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn draws_what_can_be_looked_at() {
        use crate::{export, made::{Layer, Made}};
        let shots = std::path::PathBuf::from(std::env::var_os("MMW_SHOTS").expect("MMW_SHOTS"));
        let picture = std::env::var("MMW_PICTURE").expect("MMW_PICTURE");
        let all = shots.join("scenes");
        let _ = std::fs::remove_dir_all(&all);
        let over = |kind: &str, x: f32, y: f32, wide: f32, shape: f32| Layer { name: kind.into(), kind: kind.into(), x, y, wide, shape, amount: 0.7, ..Default::default() };
        let mut scenes: Vec<(&str, Made)> = ["aurora", "stars", "dots"]
            .into_iter()
            .map(|kind| (kind, Made { name: kind.into(), size: (1920, 1080), look: Look::default(), layers: vec![over(kind, 0.5, 0.5, 1.0, 0.5625)] }))
            .collect();
        let photo = Layer { name: "photo".into(), file: picture, ..Default::default() };
        let moved = Layer { move_x: "0.2 * sin(t)".into(), grow: "0.5".into(), ..over("sparks", 0.3, 0.6, 0.25, 1.4) };
        scenes.push(("particles", Made { name: "particles".into(), size: (1920, 1200), look: Look::default(), layers: vec![photo, moved, over("smoke", 0.7, 0.5, 0.3, 1.4)] }));
        for (name, made) in scenes {
            let file = made::write(&all, Some(name), made, &HashMap::new()).unwrap();
            for seconds in [2u32, 5] {
                // Sixty drawings a second of its time, of which only one is kept.
                let kept = seconds * 60;
                render(&file, How { speed: 1.0, ..Default::default() }, (960, 540), kept + 1, 60.0, |frame, pixels| {
                    if frame == kept {
                        // SAFETY: the thread uses COM while `render` runs.
                        unsafe { export::png(&shots.join(format!("{name}-{seconds}.png")), pixels, (960, 540)).unwrap() };
                    }
                    true
                })
                .unwrap();
            }
            if name == "particles" {
                let mut told = 0;
                export::save(&file, How { speed: 1.0, ..Default::default() }, &shots.join("clip.mp4"), export::Kind::Video, 2, |done, of| told = done * 100 / of).unwrap();
                export::save(&file, How { speed: 1.0, ..Default::default() }, &shots.join("clip.gif"), export::Kind::Gif, 2, |_, _| {}).unwrap();
                // Windows' own small picture of the video shows which way up it was written.
                if let Some(small) = crate::thumbs::jpeg(&shots.join("clip.mp4"), &shots.join("small")) {
                    std::fs::write(shots.join("clip-frame.jpg"), small).unwrap();
                }
                println!("video and GIF saved, progress reached {told}%");
            }
        }
    }
    #[test]
    fn the_graphics_card_takes_both_programs() {
        // SAFETY: only text is handed over, and bytes come back.
        unsafe {
            assert!(compiled(s!("corners"), s!("vs_4_0")).is_ok_and(|code| !code.is_empty()));
            assert!(compiled(s!("paint"), s!("ps_4_0")).is_ok_and(|code| !code.is_empty()));
            assert!(compiled(s!("layer"), s!("ps_4_0")).is_ok_and(|code| !code.is_empty()));
        }
    }
}