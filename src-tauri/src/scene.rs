//! Pictures that move, behind the desktop icons.
//!
//! A picture is read once and kept on the graphics card. A small program on that card draws it about
//! thirty times a second with what was chosen: waves, light, rain, snow and other colors. It can lean
//! in space, and follow the mouse. Nothing is decoded while it runs, so it costs little.
//! With none of the moving effects the picture is drawn once, and then costs nothing at all.

use crate::{
    behind,
    made::{self, Layer},
    model,
    rule::{Rule, Values},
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

use windows::Win32::Graphics::{
    Direct3D11::{
        ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11InputLayout, ID3D11RasterizerState, D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER,
        D3D11_CLEAR_DEPTH, D3D11_COMPARISON_LESS, D3D11_CULL_NONE, D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ALL, D3D11_FILL_SOLID, D3D11_INPUT_ELEMENT_DESC,
        D3D11_INPUT_PER_VERTEX_DATA, D3D11_RASTERIZER_DESC, D3D11_TEXTURE_ADDRESS_WRAP,
    },
    Dxgi::Common::{DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32_UINT},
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
    /// How much it follows the mouse. From 0 (not at all) to 1.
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

    /// Whether it follows the mouse. With only that, it is drawn when the mouse has moved.
    pub fn follows(&self) -> bool {
        self.mouse > 0.0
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
#[derive(Clone, Copy, Default)]
struct Numbers {
    from: [f32; 4],
    place: [f32; 4],
    effects: [f32; 4],
    colors: [f32; 4],
    clock: [f32; 4],
    more: [f32; 4],
    feel: [f32; 4],
    /// Only for a 3D model: how it is turned, how the camera sees it, the light, and the color of one of its parts.
    turn: [[f32; 4]; 3],
    lens: [f32; 4],
    sun: [f32; 4],
    tone: [f32; 4],
}

/// A 3D model on the graphics card: its points, its triangles, and the color and picture of each part.
struct Solid {
    points: ID3D11Buffer,
    corners: ID3D11Buffer,
    /// For each part: where its corners start, how many there are, its color, how its see-through
    /// part is meant (as `model::Part` says it, with where it is cut), and its picture if it has one.
    parts: Vec<(u32, u32, [f32; 4], [f32; 2], Option<ID3D11ShaderResourceView>)>,
    middle: [f32; 3],
    reach: f32,
}

impl Solid {
    unsafe fn new(device: &ID3D11Device, file: &Path) -> windows::core::Result<Self> {
        let none = windows::core::Error::empty;
        let read = model::read(file).map_err(|_| none())?;
        let held = |bytes: usize, what: u32, from: *const c_void| -> windows::core::Result<ID3D11Buffer> {
            let about = D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: what, ..Default::default() };
            let mut buffer = None;
            device.CreateBuffer(&about, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: from, SysMemPitch: 0, SysMemSlicePitch: 0 }), Some(&mut buffer))?;
            buffer.ok_or_else(none)
        };
        let points = held(read.points.len() * 4, D3D11_BIND_VERTEX_BUFFER.0 as u32, read.points.as_ptr() as *const c_void)?;
        let corners = held(read.corners.len() * 4, D3D11_BIND_INDEX_BUFFER.0 as u32, read.corners.as_ptr() as *const c_void)?;
        // A picture that can't be read leaves its part in its plain color.
        let pictures: Vec<Option<ID3D11ShaderResourceView>> = read.pictures.iter().map(|bytes| read_bytes(bytes).and_then(|(pixels, wide, high)| on_card(device, &pixels, wide, high)).ok()).collect();
        let parts = read.parts.iter().map(|part| (part.first, part.count, part.color, [part.mode as f32, part.cutoff], part.picture.and_then(|number| pictures.get(number).cloned().flatten()))).collect();
        Ok(Self { points, corners, parts, middle: read.middle, reach: read.reach })
    }

    /// The numbers for drawing it: turned as its layer says at this moment, seen by a camera whose
    /// picture has this shape, and lit from the side its layer says. The editor's preview works
    /// them out in the same way, in `edModelNumbers` in `src/editor.js`.
    fn numbers(&self, layer: &Layer, seconds: f32, wide: f32, high: f32) -> ([[f32; 4]; 3], [f32; 4], [f32; 4]) {
        let around = layer.angle.to_radians() + seconds * layer.turns * 0.8;
        let over = layer.above * 0.6;
        let (sa, ca, so, co) = (around.sin(), around.cos(), over.sin(), over.cos());
        // First around its upright axis, then tipped towards the camera.
        let rows = [[ca, 0.0, sa], [so * sa, co, -so * ca], [-co * sa, so, co * ca]];
        // Made as large as a ball of reach 1, with its middle in the middle.
        let small = 1.0 / self.reach;
        let turn = rows.map(|row| [row[0] * small, row[1] * small, row[2] * small, -(row[0] * self.middle[0] + row[1] * self.middle[1] + row[2] * self.middle[2]) * small]);
        // The camera stands this far away, and sees just a little more than the whole ball.
        let away = 3.2f32;
        let sees = 0.88 * (away * away - 1.0).sqrt();
        let shape = wide / high.max(1.0);
        let lens = if shape >= 1.0 { [sees / shape, sees, away, 0.0] } else { [sees, sees * shape, away, 0.0] };
        // The light comes from in front and above, and from the left or the right.
        let side = layer.light * 1.2;
        let from = [side.sin(), 0.6, side.cos()];
        let long = (from[0] * from[0] + from[1] * from[1] + from[2] * from[2]).sqrt();
        (turn, lens, [from[0] / long, from[1] / long, from[2] / long, 0.3])
    }
}

/// Where a 3D model is drawn before it is laid onto the scene's sheet like a picture. It has four
/// points for every point, which are evened out afterwards: that makes the model's edges smooth.
struct Smoothed {
    many: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    onto: ID3D11RenderTargetView,
    /// What says, for every point, how near the nearest thing drawn there is.
    deep: ID3D11DepthStencilView,
    evened: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    picture: ID3D11ShaderResourceView,
    size: (u32, u32),
    /// Whether the graphics card gives four points for each. Without, the edges stay as they are.
    four: bool,
}

impl Smoothed {
    unsafe fn new(device: &ID3D11Device, size: (u32, u32)) -> windows::core::Result<Self> {
        let none = windows::core::Error::empty;
        let four = device.CheckMultisampleQualityLevels(DXGI_FORMAT_B8G8R8A8_UNORM, 4).is_ok_and(|levels| levels > 0);
        let sheet = |format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, count: u32, used: u32| -> windows::core::Result<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D> {
            let about = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: count, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: used,
                ..Default::default()
            };
            let mut made = None;
            device.CreateTexture2D(&about, None, Some(&mut made))?;
            made.ok_or_else(none)
        };
        let count = if four { 4 } else { 1 };
        let many = sheet(DXGI_FORMAT_B8G8R8A8_UNORM, count, D3D11_BIND_RENDER_TARGET.0 as u32)?;
        let depths = sheet(DXGI_FORMAT_D32_FLOAT, count, D3D11_BIND_DEPTH_STENCIL.0 as u32)?;
        let evened = sheet(DXGI_FORMAT_B8G8R8A8_UNORM, 1, D3D11_BIND_SHADER_RESOURCE.0 as u32)?;
        let (mut onto, mut deep, mut picture) = (None, None, None);
        device.CreateRenderTargetView(&many, None, Some(&mut onto))?;
        device.CreateDepthStencilView(&depths, None, Some(&mut deep))?;
        device.CreateShaderResourceView(&evened, None, Some(&mut picture))?;
        Ok(Self { many, onto: onto.ok_or_else(none)?, deep: deep.ok_or_else(none)?, evened, picture: picture.ok_or_else(none)?, size, four })
    }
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
    /// The 3D model, when the layer is one.
    solid: Option<Solid>,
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
    /// Whether a rule asks where the mouse is.
    wants: bool,
    /// For 3D models: the sheet that each is drawn on first.
    smoothed: Option<Smoothed>,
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
    /// What draws a 3D model: the programs for its points and their colors, how a point is written,
    /// "the nearer hides the farther", "both sides of a surface are drawn", and "a picture repeats".
    shaper: ID3D11VertexShader,
    solider: ID3D11PixelShader,
    point_form: ID3D11InputLayout,
    nearer_hides: ID3D11DepthStencilState,
    /// For glass and the like: hidden by what is nearer, but hiding nothing itself.
    nearer_shows: ID3D11DepthStencilState,
    both_sides: ID3D11RasterizerState,
    repeating: ID3D11SamplerState,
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
    /// way. It glides, and never jumps.
    feel: [f32; 2],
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
        // For 3D models.
        let (mut shaper, mut solider, mut point_form, mut nearer_hides, mut both_sides, mut repeating) = (None, None, None, None, None, None);
        let points_program = compiled(s!("model_corners"), s!("vs_4_0"))?;
        device.CreateVertexShader(&points_program, None, Some(&mut shaper))?;
        device.CreatePixelShader(&compiled(s!("model_paint"), s!("ps_4_0"))?, None, Some(&mut solider))?;
        let part = |name, format, at| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, SemanticIndex: 0, Format: format, InputSlot: 0, AlignedByteOffset: at, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 };
        let form = [part(s!("POSITION"), DXGI_FORMAT_R32G32B32_FLOAT, 0), part(s!("NORMAL"), DXGI_FORMAT_R32G32B32_FLOAT, 12), part(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 24)];
        device.CreateInputLayout(&form, &points_program, Some(&mut point_form))?;
        device.CreateDepthStencilState(&D3D11_DEPTH_STENCIL_DESC { DepthEnable: true.into(), DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL, DepthFunc: D3D11_COMPARISON_LESS, ..Default::default() }, Some(&mut nearer_hides))?;
        let mut nearer_shows = None;
        let shows = D3D11_DEPTH_STENCIL_DESC { DepthEnable: true.into(), DepthWriteMask: windows::Win32::Graphics::Direct3D11::D3D11_DEPTH_WRITE_MASK_ZERO, DepthFunc: D3D11_COMPARISON_LESS, ..Default::default() };
        device.CreateDepthStencilState(&shows, Some(&mut nearer_shows))?;
        device.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut both_sides))?;
        let again = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
            AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        device.CreateSamplerState(&again, Some(&mut repeating))?;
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
            shaper: shaper.unwrap(),
            solider: solider.unwrap(),
            point_form: point_form.unwrap(),
            nearer_hides: nearer_hides.unwrap(),
            nearer_shows: nearer_shows.unwrap(),
            both_sides: both_sides.unwrap(),
            repeating: repeating.unwrap(),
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
            feel: [0.0; 2],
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
                // Only the mouse moves it: a look thirty times a second, and a drawing when it has moved.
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

    /// Looks where the mouse is, and lets what the picture feels glide towards that. Says whether it
    /// changed enough to be seen.
    unsafe fn feel_now(&mut self) -> bool {
        let look = self.look();
        let mut aim = [0.0f32; 2];
        if look.mouse > 0.0 || self.stage.as_ref().is_some_and(|stage| stage.wants) {
            let mut at = POINT::default();
            if GetCursorPos(&mut at).is_ok() {
                let (left, top, wide, high) = self.place();
                aim[0] = ((at.x - left) as f32 / wide as f32 * 2.0 - 1.0).clamp(-1.0, 1.0);
                aim[1] = ((at.y - top) as f32 / high as f32 * 2.0 - 1.0).clamp(-1.0, 1.0);
            }
        }
        let mut changed = false;
        for (now, aim) in self.feel.iter_mut().zip(aim) {
            // The mouse glides.
            let mut next = *now + (aim - *now) * 0.14;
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

    /// Whether it follows the mouse: by what lies over all of it, or by a rule.
    fn follows(&self) -> bool {
        self.look().follows() || self.stage.as_ref().is_some_and(|stage| stage.wants)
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
            if layer.kind == made::MODEL {
                // A 3D model. One that can't be read is left out.
                let Ok(solid) = Solid::new(&self.device, &folder.join(&layer.file)) else { continue };
                layers.push(Drawn { layer: layer.clone(), picture: self.everywhere.clone(), painted: None, shape: layer.shape.clamp(0.05, 20.0), kind, rules, solid: Some(solid) });
                continue;
            }
            if kind > 0.0 {
                // Drawn by the graphics card itself: there is no picture to read.
                layers.push(Drawn { layer: layer.clone(), picture: self.everywhere.clone(), painted: None, shape: layer.shape.clamp(0.05, 20.0), kind, rules, solid: None });
                continue;
            }
            // Each picture as large as it is shown. One that can't be read is left out.
            let shown = ((layer.wide * size.0 as f32).ceil() as u32).max(1);
            let Ok((pixels, wide, high)) = read(&folder.join(&layer.file), (shown, 1)) else { continue };
            let Ok(picture) = on_card(&self.device, &pixels, wide, high) else { continue };
            let painted = layer.painted.as_ref().and_then(|name| read(&folder.join(name), (8192, 8192)).ok()).and_then(|(pixels, wide, high)| on_card(&self.device, &pixels, wide, high).ok());
            layers.push(Drawn { layer: layer.clone(), picture, painted, shape: high as f32 / wide as f32, kind, rules, solid: None });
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
        // A model moves only while it turns. What the graphics card draws by itself always moves.
        let alive = asked(|_| true) || layers.iter().any(|drawn| if drawn.solid.is_some() { drawn.layer.turns > 0.0 } else { drawn.kind > 0.0 });
        let wants = asked(|rule| rule.mouse);
        // 3D models get a sheet of their own to be drawn on first: as large as the largest of their
        // boxes, and never more than 4096 points a side.
        let boxes = layers.iter().filter(|drawn| drawn.solid.is_some()).map(|drawn| (drawn.layer.wide * size.0 as f32, drawn.layer.wide * size.0 as f32 * drawn.shape));
        let largest = boxes.fold(None, |most: Option<(f32, f32)>, (wide, high)| Some(most.map_or((wide, high), |most| (most.0.max(wide), most.1.max(high)))));
        let smoothed = match largest {
            Some((wide, high)) => {
                let smaller = (4096.0 / wide.max(high)).min(1.0);
                Some(Smoothed::new(&self.device, (((wide * smaller).ceil() as u32).max(1), ((high * smaller).ceil() as u32).max(1)))?)
            }
            None => None,
        };
        self.stage = Some(Stage { look, layers, sheet: sheet.ok_or_else(none)?, size, alive, wants, smoothed });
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
            let values = Values { t: self.seconds, mouse_x: self.feel[0], mouse_y: self.feel[1] };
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
                    ..Default::default()
                };
                if let (Some(solid), Some(smoothed)) = (&drawn.solid, &stage.smoothed) {
                    // A 3D model. First it is drawn by itself, its nearer triangles hiding the farther
                    // ones: as large as its box, or as large as its own sheet lets it be.
                    let fits = (smoothed.size.0 as f32 / wide).min(smoothed.size.1 as f32 / high).min(1.0);
                    let (small_wide, small_high) = ((wide * fits).max(1.0), (high * fits).max(1.0));
                    let (turn, lens, sun) = solid.numbers(layer, self.seconds, wide, high);
                    context.OMSetRenderTargets(Some(&[Some(smoothed.onto.clone())]), &smoothed.deep);
                    context.ClearRenderTargetView(&smoothed.onto, &[0.0; 4]);
                    context.ClearDepthStencilView(&smoothed.deep, D3D11_CLEAR_DEPTH.0 as u32, 1.0, 0);
                    context.OMSetBlendState(None, None, u32::MAX);
                    context.OMSetDepthStencilState(&self.nearer_hides, 0);
                    context.RSSetState(&self.both_sides);
                    context.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: small_wide, Height: small_high, MinDepth: 0.0, MaxDepth: 1.0 }]));
                    context.IASetInputLayout(&self.point_form);
                    context.IASetVertexBuffers(0, 1, Some(&Some(solid.points.clone())), Some(&(model::POINT as u32 * 4)), Some(&0));
                    context.IASetIndexBuffer(&solid.corners, DXGI_FORMAT_R32_UINT, 0);
                    context.VSSetShader(&self.shaper, None);
                    context.VSSetConstantBuffers(0, Some(&[Some(self.numbers.clone())]));
                    context.PSSetShader(&self.solider, None);
                    context.PSSetSamplers(0, Some(&[Some(self.repeating.clone())]));
                    for (first, count, tone, how, picture) in &solid.parts {
                        // Glass and the like come last: drawn over the rest, and hiding nothing themselves.
                        let through = how[0] < 0.5;
                        context.OMSetBlendState(if through { Some(&self.over) } else { None }, None, u32::MAX);
                        context.OMSetDepthStencilState(if through { &self.nearer_shows } else { &self.nearer_hides }, 0);
                        let numbers = Numbers { effects: [how[0], how[1], 0.0, 0.0], turn, lens, sun, tone: *tone, ..Default::default() };
                        context.UpdateSubresource(&self.numbers, 0, None, &numbers as *const Numbers as *const c_void, 0, 0);
                        context.PSSetShaderResources(0, Some(&[Some(picture.clone().unwrap_or_else(|| self.everywhere.clone()))]));
                        context.DrawIndexed(*count, *first, 0);
                    }
                    // Then its four points for each are evened out, and it is laid onto the scene like a
                    // picture: with the layer's colors, and as solid as the layer is.
                    context.OMSetRenderTargets(Some(&[Some(stage.sheet.clone())]), None);
                    if smoothed.four {
                        context.ResolveSubresource(&smoothed.evened, 0, &smoothed.many, 0, DXGI_FORMAT_B8G8R8A8_UNORM);
                    } else {
                        context.CopyResource(&smoothed.evened, &smoothed.many);
                    }
                    context.OMSetBlendState(&self.over, None, u32::MAX);
                    context.OMSetDepthStencilState(None, 0);
                    context.RSSetState(None);
                    context.IASetInputLayout(None);
                    context.VSSetShader(&self.corners, None);
                    context.PSSetShader(&self.layerer, None);
                    context.PSSetSamplers(0, Some(&[Some(self.smooth.clone())]));
                    context.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: left, TopLeftY: top, Width: wide, Height: high, MinDepth: 0.0, MaxDepth: 1.0 }]));
                    let numbers = Numbers { from: [0.0, 0.0, small_wide / smoothed.size.0 as f32, small_high / smoothed.size.1 as f32], effects: [layer.waves, 0.0, 0.0, 0.0], ..numbers };
                    context.UpdateSubresource(&self.numbers, 0, None, &numbers as *const Numbers as *const c_void, 0, 0);
                    context.PSSetShaderResources(0, Some(&[Some(smoothed.picture.clone()), Some(self.everywhere.clone())]));
                    context.Draw(3, 0);
                    // Its picture is let go of, so that the next model can be drawn onto it.
                    context.PSSetShaderResources(0, Some(&[None, None]));
                    continue;
                }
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
                    more: [look.depth, 0.0, look.mouse, 0.0],
                    feel: [self.feel[0], self.feel[1], 0.0, 0.0],
                    ..Default::default()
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
/// `each` says whether to go on. The mouse is taken to be still.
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

/// Reads a picture that is held in memory, as a 3D model holds the pictures on its surfaces. Never
/// larger than 4096 points a side: more than that is of no use on a wallpaper. Unlike other pictures
/// here, its colors are not multiplied by how solid they are: the model's program does that, once it
/// knows whether the see-through part counts.
unsafe fn read_bytes(bytes: &[u8]) -> windows::core::Result<(Vec<u8>, u32, u32)> {
    let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let stream = imaging.CreateStream()?;
    stream.InitializeFromMemory(bytes)?;
    let frame = imaging.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
    let (mut wide, mut high) = (0, 0);
    frame.GetSize(&mut wide, &mut high)?;
    if wide == 0 || high == 0 {
        return Err(windows::core::Error::empty());
    }
    let colors = imaging.CreateFormatConverter()?;
    colors.Initialize(&frame, &windows::Win32::Graphics::Imaging::GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
    let smaller = (4096.0 / wide.max(high) as f64).min(1.0);
    let (wide, high) = (((wide as f64 * smaller).round() as u32).max(1), ((high as f64 * smaller).round() as u32).max(1));
    let scaler = imaging.CreateBitmapScaler()?;
    scaler.Initialize(&colors, wide, high, WICBitmapInterpolationModeFant)?;
    let mut pixels = vec![0u8; wide as usize * high as usize * 4];
    scaler.CopyPixels(std::ptr::null(), wide * 4, &mut pixels)?;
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
    let whole = format!("{PAINTER_START}{PAINTER}{PAINTER_END}");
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
    float4 more;     // 3D, nothing, mouse: how strong each is, from 0 to 1
    float4 feel;     // where the mouse is, from -1 to 1 each way
    float4 turn0;    // for a 3D model: how it is turned and sized and where its middle goes, row by row
    float4 turn1;
    float4 turn2;
    float4 lens;     // how much the camera sees across and down, and how far it stands from the model
    float4 sun;      // where the light comes from, and how light it is where none falls
    float4 tone;     // the color of this part of the model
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

// The colors of a layer, changed as was chosen for it: turned around the color wheel, made stronger
// or greyer, more or less contrast, lighter or darker, and as solid as the layer is. They come, and
// go out, multiplied by how solid each point is.
float4 adjusted(float4 color) {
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

// A 3D model. A direction, turned as the model is turned.
float3 turned(float3 way) {
    return float3(dot(turn0.xyz, way), dot(turn1.xyz, way), dot(turn2.xyz, way));
}

// Where one of the model's points goes in the layer's box. The camera stands before the model and
// looks at its middle: what is nearer to it is drawn larger, and hides what is behind it.
float4 placed(float3 spot) {
    float3 there = turned(spot) + float3(turn0.w, turn1.w, turn2.w);
    float away = lens.z - there.z;
    return float4(there.x * lens.x, there.y * lens.y, (away - lens.z + 1.0) * 0.5 * away, away);
}

// The color of a point of the model: its part's color and picture, lighter where it faces the light.
// The layer's own colors, and how solid it is, come later, when the drawn model is laid onto the scene.
// `effects.x` says how the part's see-through places are meant: 1 there are none, whatever its
// picture says, and 2 it is cut out where it is less solid than `effects.y`. A model's pictures come
// with their colors not yet multiplied by how solid they are. What goes out is multiplied.
float4 solid(float3 facing, float2 spot) {
    float lit = 0.5 + 0.5 * dot(normalize(facing), sun.xyz);
    float4 color = picture.Sample(smooth, spot) * tone;
    [branch] if (effects.x > 1.5) {
        if (color.a < effects.y) {
            discard;
        }
        color.a = 1.0;
    } else if (effects.x > 0.5) {
        color.a = 1.0;
    }
    color.rgb = min(color.rgb * (sun.w + (1.0 - sun.w) * lit * lit * 1.25), float3(1.0, 1.0, 1.0)) * color.a;
    return color;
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
        // `from` is the part of the picture that is the layer: all of it, but for a 3D model.
        color = picture.Sample(smooth, from.xy + spot * from.zw);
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
    return adjusted(color);
}

float4 paint(Corner corner) : SV_Target {
    float seconds = clock.x;
    // This point in the whole place.
    float2 here = place.xy + corner.at * place.zw;
    // How much of the picture one height of the place shows, and the picture's point at the place's corner.
    float2 per = from.zw / place.zw;
    float2 start = from.xy - place.xy * per;
    // The mouse, as strongly as it was chosen to be followed.
    float2 mouse = feel.xy * more.z;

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
    // and the mouse push it about.
    float2 reach = effects.x * 0.011 * per;
    float2 room = reach + more.z * 0.02 * per;
    spot = 0.5 + (spot - 0.5) * (1.0 - 2.0 * room);
    // The picture goes a little the other way than the mouse, as when you look around.
    spot += mouse * 0.02 * per;

    // Waves: every point takes its color from a little beside itself, and that little flows.
    [branch] if (effects.x > 0.0) {
        float2 flow = here * 4.5;
        float2 push = float2(cloud(flow + float2(0.0, seconds * 0.33)), cloud(flow * 1.3 + float2(31.7, -seconds * 0.27))) - 0.5;
        push += 0.3 * float2(sin(here.y * 19.0 + seconds * 1.3), cos(here.x * 15.0 + seconds * 1.05));
        spot += push * reach;
    }
    float3 color = picture.Sample(smooth, spot).rgb;

    // The colors.
    [branch] if (colors.w != 0.0) {
        float turn = radians(colors.w);
        float3 axis = float3(0.57735, 0.57735, 0.57735);
        color = color * cos(turn) + cross(axis, color) * sin(turn) + axis * dot(axis, color) * (1.0 - cos(turn));
    }
    float grey = dot(color, float3(0.299, 0.587, 0.114));
    color = lerp(float3(grey, grey, grey), color, 1.0 + colors.z);
    color = (color - 0.5) * (1.0 + colors.y) + 0.5;
    color = saturate(color * (1.0 + colors.x));

    // Light: beams from a sun above the picture, which drift and breathe. The sun moves a little with the
    // mouse.
    [branch] if (effects.y > 0.0) {
        float2 away = here - float2(clock.y * (0.2 + 0.1 * mouse.x), -0.32);
        float turn = atan2(away.x, away.y);
        float beams = cloud(float2(turn * 7.0 + seconds * 0.045, seconds * 0.09)) * 0.65 + cloud(float2(turn * 19.0 - seconds * 0.06, 9.0 + seconds * 0.15)) * 0.35;
        beams = smoothstep(0.36, 0.84, beams);
        float near = saturate(1.0 - length(away) / 1.75);
        float glow = (beams * near * near + 0.22 * near * near * near) * (0.86 + 0.14 * sin(seconds * 0.55));
        float3 shine = float3(1.0, 0.92, 0.76) * saturate(glow * effects.y * 0.75);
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

/// The third part is again only for the desktop: what takes the points of a 3D model in, and hands
/// each to the second part. The editor's preview has its own few lines for that.
const PAINTER_END: &str = r"
struct Shaped {
    float4 position : SV_Position;
    float3 facing : TEXCOORD0;
    float2 spot : TEXCOORD1;
};

Shaped model_corners(float3 spot : POSITION, float3 facing : NORMAL, float2 on_picture : TEXCOORD0) {
    Shaped shaped;
    shaped.position = placed(spot);
    shaped.facing = turned(facing);
    shaped.spot = on_picture;
    return shaped;
}

float4 model_paint(Shaped shaped) : SV_Target {
    return solid(shaped.facing, shaped.spot);
}
";

/// The second part of the programs, for the editor's preview.
pub fn programs() -> &'static str {
    PAINTER
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Not a check: draws a scene with a 3D model into pictures, to be looked at: the model from the
    /// front, turned, and from above with the light from the other side. Needs `MMW_SHOTS` (a folder)
    /// and `MMW_MODEL` (a model of the GLB kind). Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn draws_a_model_to_look_at() {
        use crate::made::{Layer, Made};
        let shots = std::path::PathBuf::from(std::env::var_os("MMW_SHOTS").expect("MMW_SHOTS"));
        let model = std::env::var("MMW_MODEL").expect("MMW_MODEL");
        let solid_file = model.clone();
        let all = shots.join("scenes");
        let stars = Layer { name: "Stars".into(), kind: "stars".into(), shape: 0.5625, ..Default::default() };
        let solid = Layer { name: "Model".into(), kind: made::MODEL.into(), file: model, wide: 0.5, shape: 1.0, ..Default::default() };
        let looks = [("front", solid.clone()), ("turned", Layer { angle: 130.0, x: 0.3, wide: 0.3, opacity: 0.6, hue: 120.0, ..solid.clone() }), ("above", Layer { above: 1.0, light: -1.0, turns: 1.0, ..solid })];
        for (name, layer) in looks {
            let made = Made { name: name.into(), size: (1920, 1080), look: Look { snow: 0.3, ..Default::default() }, layers: vec![stars.clone(), layer] };
            let file = made::write(&all, Some(name), made, &HashMap::new()).unwrap();
            render(&file, How { speed: 1.0, ..Default::default() }, (1280, 720), 2, 1.0, |frame, pixels| {
                if frame == 1 {
                    // SAFETY: the thread uses COM while `render` runs.
                    let of = Path::new(&solid_file).file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    unsafe { crate::export::png(&shots.join(format!("model-{of}-{name}.png")), pixels, (1280, 720)).unwrap() };
                }
                true
            })
            .unwrap();
        }
    }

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
            assert!(compiled(s!("model_corners"), s!("vs_4_0")).is_ok_and(|code| !code.is_empty()));
            assert!(compiled(s!("model_paint"), s!("ps_4_0")).is_ok_and(|code| !code.is_empty()));
        }
    }
}