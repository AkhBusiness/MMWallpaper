//! The widgets on top of the wallpaper: a clock, sound bars, how busy the processor and the memory
//! are, and the weather, each on a plate of glass.
//!
//! Every screen with a widget has one see-through window between the wallpaper and the desktop's icons.
//! Inside the desktop, Windows shows nothing but what the graphics card draws, so each widget is a small
//! surface on the graphics card that is laid into that window. All of it is drawn by one thread.
//!
//! The glass shows, blurred, what is behind it. A window can't look through itself, so the wallpaper's
//! own drawer hands over a small copy of what it draws (see `behind.rs`), and where Windows' own
//! background shows, its picture is read here. Over a web page there is no copy: the glass is then
//! only see-through. The clock's digits roll when the time changes.

use crate::{
    behind,
    sound::{Listener, BARS},
    wallpaper::{self, Fit, Screen},
    weather,
};
use std::{
    ffi::c_void,
    path::Path,
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, PCWSTR},
    Win32::{
        Foundation::{FILETIME, HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_LONGDATE, TIME_NOSECONDS},
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BORDER_MODE_HARD, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U},
                D2D1CreateFactory, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Effect, ID2D1Factory1, ID2D1ImageBrush, ID2D1SolidColorBrush, CLSID_D2D1GaussianBlur,
                D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
                D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_IMAGE_BRUSH_PROPERTIES, D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT, D2D1_ROUNDED_RECT,
            },
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{D3D11CreateDevice, ID3D11Device, ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION},
            DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual},
            DirectWrite::{
                DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS, DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Gdi::MapWindowPoints,
        },
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED},
            LibraryLoader::GetModuleHandleW,
            SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{GetCurrentThreadId, GetSystemTimes},
        },
        UI::{
            Shell::{DesktopWallpaper, IDesktopWallpaper, DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsWindow, KillTimer, PeekMessageW, PostThreadMessageW,
                RegisterClassW, SetTimer, SetWindowPos, HWND_TOP, MSG, PM_NOREMOVE, SWP_NOACTIVATE, WM_APP, WM_QUIT, WM_TIMER, WM_USER, WNDCLASSW, WS_CHILD,
                WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_VISIBLE,
            },
        },
    },
};
use windows_numerics::Matrix3x2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Clock,
    Bars,
    /// How busy the processor is, and how full the memory.
    Meter,
    Weather,
}

/// Whether a widget is shown on a screen, and where its middle is: 0 is the left or top edge of the screen, 1 the right or bottom one.
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    pub on: bool,
    pub x: f32,
    pub y: f32,
}

/// The widgets of one screen.
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Chosen {
    pub clock: Place,
    pub bars: Place,
    pub meter: Place,
    pub weather: Place,
    /// Whether each widget lies on a plate of glass.
    pub glass: bool,
}

impl Default for Chosen {
    fn default() -> Self {
        Self {
            clock: Place { on: false, x: 0.5, y: 0.22 },
            bars: Place { on: false, x: 0.5, y: 0.84 },
            meter: Place { on: false, x: 0.16, y: 0.5 },
            weather: Place { on: false, x: 0.84, y: 0.5 },
            glass: true,
        }
    }
}

impl Chosen {
    pub fn of(&mut self, kind: Kind) -> &mut Place {
        match kind {
            Kind::Clock => &mut self.clock,
            Kind::Bars => &mut self.bars,
            Kind::Meter => &mut self.meter,
            Kind::Weather => &mut self.weather,
        }
    }

    pub fn all(&self) -> [(Kind, Place); 4] {
        [(Kind::Clock, self.clock), (Kind::Bars, self.bars), (Kind::Meter, self.meter), (Kind::Weather, self.weather)]
    }
}

/// What to show on one screen.
#[derive(Clone, PartialEq)]
pub struct Layout {
    pub screen: Screen,
    pub chosen: Chosen,
    /// Whether the bars may move. They rest while nobody can see them, and while the PC should be left alone.
    pub live: bool,
    /// The screen shows a web page. Nothing is known of what it looks like, so the glass over it is not blurred.
    pub page: bool,
}

/// The size of what a widget shows, without its plate, in pixels. It grows with the screen.
fn inner(kind: Kind, screen: &Screen) -> (i32, i32) {
    let (width, height) = (screen.width as f32, screen.height as f32);
    match kind {
        Kind::Clock => ((clock_text_size(screen) * 5.4).min(width) as i32, (clock_text_size(screen) * 1.85) as i32),
        Kind::Bars => ((width * 0.36) as i32, (height * 0.15) as i32),
        Kind::Meter => ((width * 0.17) as i32, (height * 0.1) as i32),
        Kind::Weather => ((width * 0.19) as i32, (height * 0.1) as i32),
    }
}

/// The room between the edge of a glass plate and what lies on it. None without glass.
fn room(screen: &Screen, glass: bool) -> i32 {
    if glass { (screen.height as f32 * 0.018).round() as i32 } else { 0 }
}

/// The size of a widget on a screen, with its plate if it has one, in pixels.
pub fn size(kind: Kind, screen: &Screen, glass: bool) -> (i32, i32) {
    let (width, height) = inner(kind, screen);
    let room = room(screen, glass);
    ((width + 2 * room).min(screen.width.max(1)), height + 2 * room)
}

/// The height of the clock's digits.
fn clock_text_size(screen: &Screen) -> f32 {
    screen.height as f32 * 0.085
}

/// Where a widget is on its screen, in pixels from the screen's corner. It never leaves the screen.
fn corner(kind: Kind, place: Place, screen: &Screen, glass: bool) -> (i32, i32) {
    let (width, height) = size(kind, screen, glass);
    let left = (place.x * screen.width as f32) as i32 - width / 2;
    let top = (place.y * screen.height as f32) as i32 - height / 2;
    (left.clamp(0, (screen.width - width).max(0)), top.clamp(0, (screen.height - height).max(0)))
}

/// Where a widget is and how big, all as parts of its screen from 0 to 1: the middle's x and y, the width and the height.
pub fn shape(kind: Kind, place: Place, screen: &Screen, glass: bool) -> [f32; 4] {
    let (width, height) = size(kind, screen, glass);
    let (left, top) = corner(kind, place, screen, glass);
    let (all_wide, all_high) = (screen.width.max(1) as f32, screen.height.max(1) as f32);
    [(left as f32 + width as f32 / 2.0) / all_wide, (top as f32 + height as f32 / 2.0) / all_high, width as f32 / all_wide, height as f32 / all_high]
}

/// Show these widgets, and no others. The list comes with the message, as a boxed `Vec<Layout>`.
const SHOW: u32 = WM_APP + 10;
/// How often things that move are drawn, in milliseconds: the bars, a digit that rolls, glass over a video.
const FAST: u32 = 33;
/// How long a digit of the clock takes to roll.
const ROLL: f32 = 0.5;

pub struct Widgets {
    /// The number of the thread that draws, to send it messages.
    thread: u32,
    running: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Widgets {
    pub fn start() -> Self {
        let (ready, number) = mpsc::channel();
        let running = thread::Builder::new()
            .name("widgets".into())
            .spawn(move || {
                // SAFETY: everything made here is used and dropped on this thread.
                unsafe {
                    // Makes the thread able to get messages, before anybody is told its number.
                    let mut message = MSG::default();
                    let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
                    let _ = ready.send(GetCurrentThreadId());
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    Drawer::default().run();
                    CoUninitialize();
                }
            })
            .ok();
        Self { thread: number.recv().unwrap_or(0), running: Mutex::new(running) }
    }

    /// Shows the widgets of these screens, and takes all others away.
    pub fn show(&self, layouts: Vec<Layout>) {
        let layouts = Box::into_raw(Box::new(layouts));
        // SAFETY: the box is taken back by the thread that reads the message, or here when it was not sent.
        unsafe {
            if self.thread == 0 || PostThreadMessageW(self.thread, SHOW, WPARAM(0), LPARAM(layouts as isize)).is_err() {
                drop(Box::from_raw(layouts));
            }
        }
    }

    /// Takes all widgets away, for good.
    pub fn stop(&self) {
        let Some(running) = self.running.lock().unwrap().take() else { return };
        // SAFETY: a thread that is gone only makes the call fail.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = running.join();
    }
}

/// What is needed to draw on the graphics card. Made when the first widget is shown.
struct Tools {
    card: ID3D11Device,
    surfaces: IDXGIFactory2,
    pen: ID2D1DeviceContext,
    white: ID2D1SolidColorBrush,
    shadow: ID2D1SolidColorBrush,
    /// The glass: a little dark over what shows through, darker where nothing shows through, and a light edge.
    tint: ID2D1SolidColorBrush,
    dark: ID2D1SolidColorBrush,
    edge: ID2D1SolidColorBrush,
    letters: IDWriteFactory,
    /// Lays the surfaces into the windows.
    layers: IDCompositionDevice,
}

impl Tools {
    unsafe fn new() -> windows::core::Result<Self> {
        let mut card: Option<ID3D11Device> = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut card), None, None)?;
        let card = card.unwrap();
        let shared: IDXGIDevice = card.cast()?;
        let shapes: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let pen = shapes.CreateDevice(&shared)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let color = |r: f32, g: f32, b: f32, a: f32| pen.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None);
        Ok(Self {
            surfaces: shared.GetAdapter()?.GetParent()?,
            white: color(1.0, 1.0, 1.0, 0.96)?,
            shadow: color(0.0, 0.0, 0.0, 0.32)?,
            tint: color(0.03, 0.04, 0.07, 0.24)?,
            dark: color(0.03, 0.04, 0.07, 0.46)?,
            edge: color(1.0, 1.0, 1.0, 0.26)?,
            pen,
            letters: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            layers: DCompositionCreateDevice(&shared)?,
            card,
        })
    }
}

/// What the small copy behind a screen's widgets was made from, to notice when that changes.
#[derive(PartialEq)]
enum Source {
    /// The sheet of a wallpaper of ours.
    Ours(isize),
    /// Windows' own background: its file, when that was last changed, and how it is laid out.
    Windows(String),
}

/// The small copy of what is behind a screen's widgets, ready to be drawn blurred.
struct Behind {
    source: Source,
    size: (u32, u32),
    picture: ID2D1Bitmap1,
    blur: ID2D1Effect,
    /// Paints the blurred copy. Its place is set for each widget before it is used.
    brush: ID2D1ImageBrush,
    /// How often the copy had been drawn when the glass was last drawn from it.
    drawn: u64,
}

impl Behind {
    unsafe fn new(tools: &Tools, source: Source, picture: ID2D1Bitmap1, size: (u32, u32), drawn: u64) -> windows::core::Result<Self> {
        let blur = tools.pen.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        blur.SetInput(0, &picture, true);
        // The copy is eight times smaller than the screen, so this is a wide, soft blur.
        blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &2.4f32.to_le_bytes())?;
        // Without this the blur would fade out towards the edges of the screen.
        blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_BORDER_MODE_HARD.0 as u32).to_le_bytes())?;
        let look = D2D1_IMAGE_BRUSH_PROPERTIES {
            sourceRectangle: D2D_RECT_F { left: 0.0, top: 0.0, right: size.0 as f32, bottom: size.1 as f32 },
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let brush = tools.pen.CreateImageBrush(&blur.GetOutput()?, &look, None)?;
        Ok(Self { source, size, picture, blur, brush, drawn })
    }

    /// Opens the small copy that a wallpaper of ours draws.
    unsafe fn ours(tools: &Tools, copy: behind::Copy) -> windows::core::Result<Self> {
        let mut sheet: Option<ID3D11Texture2D> = None;
        tools.card.OpenSharedResource(HANDLE(copy.sheet as *mut c_void), &mut sheet)?;
        let surface: IDXGISurface = sheet.ok_or_else(windows::core::Error::empty)?.cast()?;
        let as_it_is = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        let picture = tools.pen.CreateBitmapFromDxgiSurface(&surface, Some(&as_it_is))?;
        Self::new(tools, Source::Ours(copy.sheet), picture, copy.size, copy.drawn)
    }

    /// Makes the small copy of Windows' own background for a screen: its picture, laid out as Windows
    /// lays it out. Nothing when the background is a plain color, or can't be read.
    unsafe fn windows(tools: &Tools, screen: &Screen, all: &[Screen], known: Option<&Source>) -> Option<Result<Self, ()>> {
        let (file, position) = windows_background(screen)?;
        let changed = std::fs::metadata(&file).and_then(|about| about.modified()).ok();
        let source = Source::Windows(format!("{file}|{changed:?}|{}", position.0));
        if known == Some(&source) {
            // Still the same: nothing is read again.
            return Some(Err(()));
        }
        let size = ((screen.width / 8).max(16) as u32, (screen.height / 8).max(16) as u32);
        // A quarter of the screen is plenty for a picture that is only shown blurred.
        let (pixels, wide, high) = crate::scene::read(Path::new(&file), ((screen.width / 4).max(1) as u32, (screen.height / 4).max(1) as u32)).ok()?;
        let plain = |options| D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            ..Default::default()
        };
        let whole = tools.pen.CreateBitmap(D2D_SIZE_U { width: wide, height: high }, Some(pixels.as_ptr() as *const c_void), wide * 4, &plain(D2D1_BITMAP_OPTIONS_NONE)).ok()?;
        let small = tools.pen.CreateBitmap(D2D_SIZE_U { width: size.0, height: size.1 }, None, 0, &plain(D2D1_BITMAP_OPTIONS_TARGET)).ok()?;
        // Fill is Windows' usual way. A picture over all screens is one picture that fills them together.
        // "Center" and "Tile" are drawn as "Fill": close enough under a blur.
        let (fit, over): (Fit, Vec<Screen>) = match position {
            DWPOS_FIT => (Fit::Fit, vec![screen.clone()]),
            DWPOS_STRETCH => (Fit::Stretch, vec![screen.clone()]),
            DWPOS_SPAN => (Fit::Fill, all.to_vec()),
            _ => (Fit::Fill, vec![screen.clone()]),
        };
        let mine = over.iter().position(|one| one == screen).unwrap_or(0);
        let piece = wallpaper::pieces((wide, high), fit, &over).get(mine).copied().flatten();
        let (across, down) = (size.0 as f32 / screen.width.max(1) as f32, size.1 as f32 / screen.height.max(1) as f32);
        tools.pen.SetTarget(&small);
        tools.pen.BeginDraw();
        tools.pen.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
        if let Some(piece) = piece {
            let to = D2D_RECT_F { left: piece.to.left as f32 * across, top: piece.to.top as f32 * down, right: piece.to.right as f32 * across, bottom: piece.to.bottom as f32 * down };
            let from = D2D_RECT_F { left: piece.from.left * wide as f32, top: piece.from.top * high as f32, right: piece.from.right * wide as f32, bottom: piece.from.bottom * high as f32 };
            tools.pen.DrawBitmap(&whole, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&from), None);
        }
        let drawn = tools.pen.EndDraw(None, None);
        tools.pen.SetTarget(None);
        drawn.ok()?;
        Some(Self::new(tools, source, small, size, 0).map_err(|_| ()))
    }
}

/// The file of Windows' own background on a screen, and how Windows lays it out.
unsafe fn windows_background(screen: &Screen) -> Option<(String, windows::Win32::UI::Shell::DESKTOP_WALLPAPER_POSITION)> {
    let desk: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
    let mut file = None;
    for at in 0..desk.GetMonitorDevicePathCount().ok()? {
        let Ok(monitor) = desk.GetMonitorDevicePathAt(at) else { continue };
        let here = desk.GetMonitorRECT(PCWSTR(monitor.0)).is_ok_and(|area| (area.left, area.top, area.right - area.left, area.bottom - area.top) == (screen.left, screen.top, screen.width, screen.height));
        if here {
            if let Ok(name) = desk.GetWallpaper(PCWSTR(monitor.0)) {
                file = name.to_string().ok().filter(|name| !name.is_empty());
                CoTaskMemFree(Some(name.0 as *const c_void));
            }
        }
        CoTaskMemFree(Some(monitor.0 as *const c_void));
    }
    Some((file?, desk.GetPosition().ok()?))
}

/// The see-through window of one screen, in which that screen's widgets lie.
struct Layer {
    screen: Screen,
    window: HWND,
    /// Kept, because the window shows nothing without it.
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    items: Vec<Item>,
    /// What is behind the widgets, for their glass. Nothing over a web page, or when it can't be had.
    behind: Option<Behind>,
    /// When Windows' own background was last looked at. It is looked at again every few seconds.
    looked: Option<Instant>,
}

/// One widget.
struct Item {
    kind: Kind,
    /// Its size with its plate, the size of what lies on the plate, and the room around that.
    size: (i32, i32),
    inner: (i32, i32),
    room: i32,
    surface: IDXGISwapChain1,
    /// The surface, as something the pen can draw on.
    paper: ID2D1Bitmap1,
    /// The surface, as something that can be laid into the window and moved.
    piece: IDCompositionVisual,
    corner: (i32, i32),
    /// The clock's text as it is drawn now, and the text before with the moment it changed, while the digits roll.
    text: String,
    was: Option<(String, Instant)>,
    /// The bars' heights as they are drawn now.
    heights: [f32; BARS],
    live: bool,
    /// How busy the processor is and how full the memory, each from 0 to 1, as the meter shows them now.
    load: [f32; 2],
    /// The weather as it is drawn now.
    report: Option<weather::Report>,
    /// Something about it has changed, so it must be drawn again.
    stale: bool,
}

#[derive(Default)]
struct Drawer {
    tools: Option<Tools>,
    layers: Vec<Layer>,
    layouts: Vec<Layout>,
    listener: Option<Listener>,
    /// When listening was last tried in vain. It is tried again after a while.
    deaf_since: Option<Instant>,
    /// The fast timer, while anything moves.
    fast: Option<usize>,
    /// The processor's times at the last look, to tell how busy it was since, and when that look was.
    times: Option<(u64, u64, Instant)>,
    /// How busy the processor is and how full the memory, each from 0 to 1.
    load: [f32; 2],
}

impl Drawer {
    unsafe fn run(&mut self) {
        let module = GetModuleHandleW(None).unwrap_or_default();
        let _ = RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() });
        // Once a second: the clocks, and whether the windows are still there and over the wallpaper.
        let slow = SetTimer(None, 0, 1000, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            match message.message {
                SHOW if message.hwnd.is_invalid() => {
                    self.layouts = *Box::from_raw(message.lParam.0 as *mut Vec<Layout>);
                    self.arrange();
                }
                WM_TIMER if message.hwnd.is_invalid() && message.wParam.0 == slow => self.arrange(),
                WM_TIMER if message.hwnd.is_invalid() && Some(message.wParam.0) == self.fast => self.step(),
                _ => {
                    DispatchMessageW(&message);
                }
            }
        }
        self.drop_all();
        behind::want(Vec::new());
    }

    unsafe fn drop_all(&mut self) {
        for layer in self.layers.drain(..) {
            let _ = DestroyWindow(layer.window);
        }
    }

    /// Puts the windows and surfaces in line with what was asked for, and draws what has changed. When the
    /// graphics card fails on the way, everything is dropped and made anew at the next try, a second later.
    unsafe fn arrange(&mut self) {
        if self.arrange_or_fail().is_err() {
            self.drop_all();
            self.tools = None;
        }
        self.pace();
    }

    /// The fast timer runs while anything moves: bars, a digit that rolls, or glass over a wallpaper of ours.
    unsafe fn pace(&mut self) {
        let items = || self.layers.iter().flat_map(|layer| &layer.items);
        let bars = items().any(|item| item.kind == Kind::Bars && item.live);
        let rolling = items().any(|item| item.was.is_some());
        let glass = self.layers.iter().any(|layer| layer.items.iter().any(|item| item.room > 0) && matches!(&layer.behind, Some(Behind { source: Source::Ours(_), .. })));
        if (bars || rolling || glass) && self.fast.is_none() {
            self.fast = Some(SetTimer(None, 0, FAST, None));
        } else if !(bars || rolling || glass) {
            if let Some(timer) = self.fast.take() {
                let _ = KillTimer(None, timer);
            }
        }
        if !bars {
            // Nothing listens while no bars move.
            self.listener = None;
            self.deaf_since = None;
        }
    }

    unsafe fn arrange_or_fail(&mut self) -> windows::core::Result<()> {
        let wanted: Vec<&Layout> = self.layouts.iter().filter(|layout| layout.chosen.all().iter().any(|(_, place)| place.on)).collect();
        // The wallpapers draw their small copies only for screens that have glass.
        behind::want(wanted.iter().filter(|layout| layout.chosen.glass && !layout.page).map(|layout| layout.screen.id.clone()).collect());
        // Away with the windows of screens that have no widgets any more, or have changed. A window is
        // also gone when Explorer was started again.
        self.layers.retain(|layer| {
            let keep = IsWindow(Some(layer.window)).as_bool() && wanted.iter().any(|layout| layout.screen == layer.screen);
            if !keep {
                let _ = DestroyWindow(layer.window);
            }
            keep
        });
        if wanted.is_empty() {
            return Ok(());
        }
        if self.tools.is_none() {
            self.tools = Some(Tools::new()?);
        }
        // The processor and the memory are only looked at while a meter shows them, about once a second.
        if wanted.iter().any(|layout| layout.chosen.meter.on) {
            Self::measure(&mut self.times, &mut self.load);
        } else {
            self.times = None;
        }
        let load = self.load;
        let report = weather::now();
        let tools = self.tools.as_ref().unwrap();
        let (parent, icons) = wallpaper::desktop()?;
        let screens: Vec<Screen> = self.layouts.iter().map(|layout| layout.screen.clone()).collect();
        let mut changed = false;
        for layout in wanted {
            let at = match self.layers.iter().position(|layer| layer.screen == layout.screen) {
                Some(at) => at,
                None => {
                    self.layers.push(make_layer(tools, parent, &layout.screen)?);
                    changed = true;
                    self.layers.len() - 1
                }
            };
            let layer = &mut self.layers[at];
            // Right under the icons, which is over the wallpaper. Without icons in the same window, on top.
            let mut place = [POINT { x: layout.screen.left, y: layout.screen.top }];
            MapWindowPoints(None, Some(parent), &mut place);
            let _ = SetWindowPos(layer.window, icons.or(Some(HWND_TOP)), place[0].x, place[0].y, layout.screen.width, layout.screen.height, SWP_NOACTIVATE);

            let glass = layout.chosen.glass;
            let new_behind = glass && look_behind(tools, layer, layout.page, &screens);
            for (kind, place) in layout.chosen.all() {
                let mut found = layer.items.iter().position(|item| item.kind == kind);
                // A widget whose plate came or went has another size: it is made anew.
                if let Some(at) = found.filter(|at| !place.on || layer.items[*at].size != size(kind, &layout.screen, glass)) {
                    layer.root.RemoveVisual(&layer.items.remove(at).piece)?;
                    changed = true;
                    found = None;
                }
                if !place.on {
                    continue;
                }
                let found = match found {
                    Some(found) => found,
                    None => {
                        let item = make_item(tools, kind, &layout.screen, glass)?;
                        layer.root.AddVisual(&item.piece, true, None)?;
                        layer.items.push(item);
                        changed = true;
                        layer.items.len() - 1
                    }
                };
                let item = &mut layer.items[found];
                let corner = corner(kind, place, &layout.screen, glass);
                if corner != item.corner {
                    item.corner = corner;
                    item.piece.SetOffsetX2(corner.0 as f32)?;
                    item.piece.SetOffsetY2(corner.1 as f32)?;
                    changed = true;
                    // Glass shows what is behind it, which is something else in another place.
                    item.stale |= glass;
                }
                item.stale |= new_behind;
                match kind {
                    Kind::Clock => {
                        let text = clock_text();
                        if text != item.text {
                            let before = std::mem::replace(&mut item.text, text);
                            // The first time there is nothing to roll away.
                            item.was = (!before.is_empty()).then(|| (before, Instant::now()));
                            item.stale = true;
                        }
                    }
                    Kind::Bars => {
                        let was = std::mem::replace(&mut item.live, layout.live);
                        if was && !item.live {
                            // Put to rest.
                            item.heights = [0.0; BARS];
                            item.stale = true;
                        }
                    }
                    Kind::Meter => {
                        // Drawn again when a number on it would read differently.
                        if (0..2).any(|at| (load[at] * 100.0).round() != (item.load[at] * 100.0).round()) {
                            item.load = load;
                            item.stale = true;
                        }
                    }
                    Kind::Weather => {
                        if item.report != report {
                            item.report = report.clone();
                            item.stale = true;
                        }
                    }
                }
            }
            draw_stale(tools, layer)?;
        }
        if changed {
            tools.layers.Commit()?;
        }
        Ok(())
    }

    /// Looks how busy the processor has been since the last look, and how full the memory is.
    unsafe fn measure(times: &mut Option<(u64, u64, Instant)>, load: &mut [f32; 2]) {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
            return;
        }
        let whole = |time: FILETIME| (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64;
        // The second number counts the time spent idle too.
        let (idle, all) = (whole(idle), whole(kernel) + whole(user));
        match *times {
            // Not more often than about once a second: over a shorter time the number jumps about.
            Some((_, _, when)) if when.elapsed() < Duration::from_millis(900) => return,
            Some((idle_before, all_before, _)) if all > all_before => {
                let idle_part: f32 = idle.saturating_sub(idle_before) as f32 / (all - all_before) as f32;
                load[0] = (1.0 - idle_part).clamp(0.0, 1.0);
            }
            _ => {}
        }
        *times = Some((idle, all, Instant::now()));
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut memory).is_ok() {
            load[1] = memory.dwMemoryLoad as f32 / 100.0;
        }
    }

    /// One step of what moves: the bars follow the sound, a digit rolls on, and glass follows the wallpaper behind it.
    unsafe fn step(&mut self) {
        let hearing = self.layers.iter().flat_map(|layer| &layer.items).any(|item| item.kind == Kind::Bars && item.live);
        let mut heard = [0.0; BARS];
        if hearing {
            if self.listener.is_none() && self.deaf_since.is_none_or(|since| since.elapsed() > Duration::from_secs(3)) {
                self.listener = Listener::open().ok();
                self.deaf_since = self.listener.is_none().then(Instant::now);
            }
            match self.listener.as_mut().map(|listener| listener.look()) {
                Some(Ok(heights)) => heard = heights,
                // The sound device is gone or another one is used now. Start again at the next step.
                Some(Err(_)) => self.listener = None,
                None => {}
            }
        }
        let Some(tools) = self.tools.as_ref() else { return };
        let mut failed = false;
        let mut rolled = false;
        for layer in &mut self.layers {
            // Glass over a wallpaper of ours is drawn again whenever that has drawn a new picture.
            let moved = match (&mut layer.behind, behind::of(&layer.screen.id)) {
                (Some(Behind { source: Source::Ours(sheet), drawn, .. }), Some(copy)) if *sheet == copy.sheet => {
                    let moved = *drawn != copy.drawn;
                    *drawn = copy.drawn;
                    moved
                }
                _ => false,
            };
            for item in &mut layer.items {
                item.stale |= moved && item.room > 0;
                if let Some((_, since)) = &item.was {
                    item.stale = true;
                    if since.elapsed().as_secs_f32() >= ROLL {
                        item.was = None;
                        rolled = true;
                    }
                }
                if item.kind == Kind::Bars && item.live {
                    for (now, new) in item.heights.iter_mut().zip(heard) {
                        // Up fast, down slowly.
                        let next = if new > *now { *now + (new - *now) * 0.55 } else { *now * 0.86 + new * 0.14 };
                        let next = if next < 0.004 { 0.0 } else { next };
                        // Bars that stand still are not drawn again.
                        item.stale |= (next - *now).abs() > 0.002;
                        *now = next;
                    }
                }
            }
            failed |= draw_stale(tools, layer).is_err();
        }
        if failed {
            // Made anew by `arrange`, within a second.
            self.drop_all();
            self.tools = None;
        }
        if rolled || failed {
            self.pace();
        }
    }
}

/// Finds what is behind a screen's widgets, for their glass: the small copy that a wallpaper of ours
/// draws, or else Windows' own background. Says whether it is another one than before.
unsafe fn look_behind(tools: &Tools, layer: &mut Layer, page: bool, all: &[Screen]) -> bool {
    if page {
        return layer.behind.take().is_some();
    }
    if let Some(copy) = behind::of(&layer.screen.id) {
        if matches!(&layer.behind, Some(Behind { source: Source::Ours(sheet), .. }) if *sheet == copy.sheet) {
            return false;
        }
        layer.behind = Behind::ours(tools, copy).ok();
        layer.looked = None;
        return true;
    }
    // No wallpaper of ours shows here. Windows' own background is looked at now and then, since it can change.
    let ours_before = matches!(&layer.behind, Some(Behind { source: Source::Ours(_), .. }));
    if !ours_before && layer.looked.is_some_and(|when| when.elapsed() < Duration::from_secs(4)) {
        return false;
    }
    layer.looked = Some(Instant::now());
    let known = layer.behind.as_ref().map(|behind| &behind.source).filter(|_| !ours_before);
    match Behind::windows(tools, &layer.screen, all, known) {
        // Still the same picture.
        Some(Err(())) if known.is_some() => false,
        Some(Ok(new)) => {
            layer.behind = Some(new);
            true
        }
        _ => layer.behind.take().is_some(),
    }
}

unsafe fn make_layer(tools: &Tools, parent: HWND, screen: &Screen) -> windows::core::Result<Layer> {
    let module = GetModuleHandleW(None)?;
    // A window with nothing of its own to show: only what is laid into it is seen.
    let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE;
    let window = CreateWindowExW(style, CLASS, w!(""), WS_CHILD | WS_VISIBLE, 0, 0, screen.width, screen.height, Some(parent), None, Some(module.into()), None)?;
    let made = (|| {
        let target = tools.layers.CreateTargetForHwnd(window, true)?;
        let root = tools.layers.CreateVisual()?;
        target.SetRoot(&root)?;
        Ok((target, root))
    })();
    match made {
        Ok((target, root)) => Ok(Layer { screen: screen.clone(), window, _target: target, root, items: Vec::new(), behind: None, looked: None }),
        Err(error) => {
            let _ = DestroyWindow(window);
            Err(error)
        }
    }
}

unsafe fn make_item(tools: &Tools, kind: Kind, screen: &Screen, glass: bool) -> windows::core::Result<Item> {
    let size = size(kind, screen, glass);
    let description = DXGI_SWAP_CHAIN_DESC1 {
        Width: size.0.max(1) as u32,
        Height: size.1.max(1) as u32,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        // See-through where nothing is drawn.
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        ..Default::default()
    };
    let surface = tools.surfaces.CreateSwapChainForComposition(&tools.card, &description, None)?;
    let paper = tools.pen.CreateBitmapFromDxgiSurface(
        &surface.GetBuffer::<IDXGISurface>(0)?,
        Some(&D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        }),
    )?;
    let piece = tools.layers.CreateVisual()?;
    piece.SetContent(&surface)?;
    // Drawn for the first time once its place is known.
    Ok(Item { kind, size, inner: inner(kind, screen), room: room(screen, glass), surface, paper, piece, corner: (i32::MIN, i32::MIN), text: String::new(), was: None, heights: [0.0; BARS], live: false, load: [0.0; 2], report: None, stale: true })
}

/// Draws again every widget of a screen that has changed, and shows the result.
unsafe fn draw_stale(tools: &Tools, layer: &mut Layer) -> windows::core::Result<()> {
    let Layer { items, behind, screen, .. } = layer;
    for item in items.iter_mut().filter(|item| item.stale) {
        item.stale = false;
        tools.pen.SetTarget(&item.paper);
        tools.pen.BeginDraw();
        tools.pen.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        let painted = paint(tools, behind.as_ref(), item, screen, (0.0, 0.0));
        let drawn = tools.pen.EndDraw(None, None);
        tools.pen.SetTarget(None);
        painted?;
        drawn?;
        item.surface.Present(0, DXGI_PRESENT(0)).ok()?;
    }
    Ok(())
}

/// Paints one widget with its corner at `at`: its plate of glass, and on it what it shows.
unsafe fn paint(tools: &Tools, behind: Option<&Behind>, item: &Item, screen: &Screen, at: (f32, f32)) -> windows::core::Result<()> {
    let pen = &tools.pen;
    pen.SetTransform(&Matrix3x2::translation(at.0, at.1));
    if item.room > 0 {
        let round = item.room as f32 * 1.15;
        let plate = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: 0.5, top: 0.5, right: item.size.0 as f32 - 0.5, bottom: item.size.1 as f32 - 0.5 }, radiusX: round, radiusY: round };
        match behind {
            Some(behind) => {
                // The copy may have been drawn anew since, by the wallpaper's own drawer.
                behind.blur.SetInput(0, &behind.picture, true);
                // The copy is laid out so that each of its points lies on the point of the screen it was made from.
                let (across, down) = (screen.width as f32 / behind.size.0.max(1) as f32, screen.height as f32 / behind.size.1.max(1) as f32);
                behind.brush.SetTransform(&Matrix3x2 { M11: across, M12: 0.0, M21: 0.0, M22: down, M31: -(item.corner.0 as f32), M32: -(item.corner.1 as f32) });
                pen.FillRoundedRectangle(&plate, &behind.brush);
                pen.FillRoundedRectangle(&plate, &tools.tint);
            }
            // Nothing is known of what is behind: only see-through, and darker, so that the widget can still be read.
            None => pen.FillRoundedRectangle(&plate, &tools.dark),
        }
        pen.DrawRoundedRectangle(&plate, &tools.edge, 1.0, None);
    }
    pen.SetTransform(&Matrix3x2::translation(at.0 + item.room as f32, at.1 + item.room as f32));
    let painted = match item.kind {
        Kind::Clock => paint_clock(tools, item, screen),
        Kind::Bars => {
            paint_bars(tools, item);
            Ok(())
        }
        Kind::Meter => paint_meter(tools, item, screen),
        Kind::Weather => paint_weather(tools, item, screen),
    };
    pen.SetTransform(&Matrix3x2::identity());
    painted
}

/// The clock: the time in large digits and the date under it. When the time has just changed, the
/// digits that differ roll: the old one goes up and fades, the new one comes up from below.
unsafe fn paint_clock(tools: &Tools, item: &Item, screen: &Screen) -> windows::core::Result<()> {
    let pen = &tools.pen;
    let big = clock_text_size(screen);
    let small = big * 0.27;
    let width = item.inner.0 as f32;
    let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
    let (time, date) = item.text.split_once('\n').unwrap_or((&item.text, ""));
    let (time, date) = (units(time), units(date));
    let (time_style, date_style) = (style(tools, big, true)?, style(tools, small, true)?);
    // One piece of text with its soft shadow, so that it can be read on a light wallpaper too. `lift`
    // moves it up or down, and `solid` fades it.
    let write = |text: &[u16], style: &IDWriteTextFormat, left: f32, right: f32, top: f32, bottom: f32, size: f32, lift: f32, solid: f32| {
        for (down, brush) in [(size * 0.07, &tools.shadow), (size * 0.03, &tools.shadow), (0.0, &tools.white)] {
            brush.SetOpacity(solid);
            let area = D2D_RECT_F { left, top: top + down + lift, right, bottom: bottom + down + lift };
            pen.DrawText(text, style, &area, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            brush.SetOpacity(1.0);
        }
    };
    write(&date, &date_style, 0.0, width, big * 1.28, big * 1.85, small, 0.0, 1.0);

    let (top, bottom) = (0.0, big * 1.3);
    let rolling = item.was.as_ref().map(|(before, since)| (units(before.split_once('\n').map_or(before.as_str(), |(time, _)| time)), (since.elapsed().as_secs_f32() / ROLL).min(1.0)));
    let Some((before, part)) = rolling.filter(|(before, part)| *part < 1.0 && *before != time) else {
        write(&time, &time_style, 0.0, width, top, bottom, big, 0.0, 1.0);
        return Ok(());
    };
    // Slow at both ends, as a wheel that is pushed and comes to rest.
    let gone = part * part * (3.0 - 2.0 * part);
    let way = big * 0.6;
    pen.PushAxisAlignedClip(&D2D_RECT_F { left: 0.0, top, right: width, bottom: bottom + big * 0.1 }, D2D1_ANTIALIAS_MODE_ALIASED);
    // Letter by letter only when both times have as many plain letters. Otherwise the whole line rolls.
    let plain = before.len() == time.len() && before.iter().chain(&time).all(|unit| *unit < 0x250);
    if plain {
        let alone = style(tools, big, false)?;
        let places = |text: &[u16]| -> windows::core::Result<Vec<f32>> {
            let laid = tools.letters.CreateTextLayout(text, &time_style, width, bottom - top)?;
            (0..text.len() as u32)
                .map(|at| {
                    let (mut x, mut y, mut about) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
                    laid.HitTestTextPosition(at, false, &mut x, &mut y, &mut about).map(|_| x)
                })
                .collect()
        };
        let (old_places, new_places) = (places(&before)?, places(&time)?);
        for at in 0..time.len() {
            let (old, new) = (&before[at..=at], &time[at..=at]);
            if old == new {
                write(new, &alone, new_places[at], new_places[at] + big * 2.0, top, bottom, big, 0.0, 1.0);
            } else {
                write(old, &alone, old_places[at], old_places[at] + big * 2.0, top, bottom, big, -gone * way, 1.0 - gone);
                write(new, &alone, new_places[at], new_places[at] + big * 2.0, top, bottom, big, (1.0 - gone) * way, gone);
            }
        }
    } else {
        write(&before, &time_style, 0.0, width, top, bottom, big, -gone * way, 1.0 - gone);
        write(&time, &time_style, 0.0, width, top, bottom, big, (1.0 - gone) * way, gone);
    }
    pen.PopAxisAlignedClip();
    Ok(())
}

/// The way the clock is written: centered in its place, or starting at its left edge for a single letter.
unsafe fn style(tools: &Tools, size: f32, centered: bool) -> windows::core::Result<IDWriteTextFormat> {
    let style = tools.letters.CreateTextFormat(
        w!("Segoe UI Variable Display"),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!(""),
    )?;
    style.SetTextAlignment(if centered { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING })?;
    style.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    Ok(style)
}

unsafe fn paint_bars(tools: &Tools, item: &Item) {
    let (width, height) = (item.inner.0 as f32, item.inner.1 as f32);
    let step = width / BARS as f32;
    let thick = (step * 0.62).max(2.0);
    // Room at the bottom for the shadow.
    let floor = height - 3.0;
    for (bar, level) in item.heights.iter().enumerate() {
        let tall = thick + level * (floor - thick - 2.0);
        let left = bar as f32 * step + (step - thick) / 2.0;
        for (down, brush) in [(2.0, &tools.shadow), (0.0, &tools.white)] {
            let rect = D2D_RECT_F { left, top: floor - tall + down, right: left + thick, bottom: floor + down };
            tools.pen.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: thick / 2.0, radiusY: thick / 2.0 }, brush);
        }
    }
}

/// A way of writing for the smaller widgets: from the left edge, in the middle, or up to the right edge.
unsafe fn lettering(tools: &Tools, size: f32, side: DWRITE_TEXT_ALIGNMENT) -> windows::core::Result<IDWriteTextFormat> {
    let style = tools.letters.CreateTextFormat(w!("Segoe UI Variable Display"), None, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""))?;
    style.SetTextAlignment(side)?;
    style.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    Ok(style)
}

/// One piece of text with its soft shadow, cut off where its place ends.
unsafe fn written(tools: &Tools, text: &str, style: &IDWriteTextFormat, area: D2D_RECT_F, size: f32) {
    let units: Vec<u16> = text.encode_utf16().collect();
    for (down, brush) in [(size * 0.07, &tools.shadow), (size * 0.03, &tools.shadow), (0.0, &tools.white)] {
        let area = D2D_RECT_F { top: area.top + down, bottom: area.bottom + down, ..area };
        tools.pen.DrawText(&units, style, &area, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}

/// The meter: two lines, each a name, a number in hundredths, and under them a bar that is filled that far.
unsafe fn paint_meter(tools: &Tools, item: &Item, screen: &Screen) -> windows::core::Result<()> {
    let (width, height) = (item.inner.0 as f32, item.inner.1 as f32);
    let size = screen.height as f32 * 0.022;
    let (names, numbers) = (lettering(tools, size, DWRITE_TEXT_ALIGNMENT_LEADING)?, lettering(tools, size, DWRITE_TEXT_ALIGNMENT_TRAILING)?);
    let thick = (size * 0.28).max(3.0);
    for (line, (name, part)) in [("Processor", item.load[0]), ("Memory", item.load[1])].into_iter().enumerate() {
        let top = line as f32 * height / 2.0;
        let words = D2D_RECT_F { left: 0.0, top, right: width, bottom: top + size * 1.5 };
        written(tools, name, &names, words, size);
        written(tools, &format!("{:.0}%", part * 100.0), &numbers, words, size);
        let track = D2D_RECT_F { left: 0.0, top: top + size * 1.6, right: width, bottom: top + size * 1.6 + thick };
        tools.pen.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: thick / 2.0, radiusY: thick / 2.0 }, &tools.edge);
        let filled = D2D_RECT_F { right: (width * part.clamp(0.0, 1.0)).max(thick), ..track };
        tools.pen.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: filled, radiusX: thick / 2.0, radiusY: thick / 2.0 }, &tools.white);
    }
    Ok(())
}

/// The weather: how warm it is in large digits, the weather in words beside that, and under both the
/// place with today's highest and lowest.
unsafe fn paint_weather(tools: &Tools, item: &Item, screen: &Screen) -> windows::core::Result<()> {
    let (width, height) = (item.inner.0 as f32, item.inner.1 as f32);
    let big = screen.height as f32 * 0.05;
    let small = big * 0.42;
    // "-0" is no number anybody says.
    let degrees = |warm: f32| format!("{:.0}°", if warm.round() == 0.0 { 0.0 } else { warm });
    let Some(report) = &item.report else {
        let middle = D2D_RECT_F { left: 0.0, top: (height - small * 1.5) / 2.0, right: width, bottom: (height + small * 1.5) / 2.0 };
        written(tools, "No weather yet", &lettering(tools, small, DWRITE_TEXT_ALIGNMENT_CENTER)?, middle, small);
        return Ok(());
    };
    let top = D2D_RECT_F { left: 0.0, top: 0.0, right: width, bottom: big * 1.3 };
    written(tools, &degrees(report.temperature), &lettering(tools, big, DWRITE_TEXT_ALIGNMENT_LEADING)?, top, big);
    let beside = D2D_RECT_F { left: big * 2.1, top: big * 0.52, right: width, bottom: big * 0.52 + small * 1.5 };
    written(tools, report.words, &lettering(tools, small, DWRITE_TEXT_ALIGNMENT_TRAILING)?, beside, small);
    let under = D2D_RECT_F { left: 0.0, top: big * 1.32, right: width, bottom: big * 1.32 + small * 1.5 };
    written(tools, &report.place, &lettering(tools, small, DWRITE_TEXT_ALIGNMENT_LEADING)?, D2D_RECT_F { right: width * 0.62, ..under }, small);
    written(tools, &format!("{} / {}", degrees(report.high), degrees(report.low)), &lettering(tools, small, DWRITE_TEXT_ALIGNMENT_TRAILING)?, under, small);
    Ok(())
}

/// The time and, on a second line, the date, written the way this person has set Windows to write them.
unsafe fn clock_text() -> String {
    let now = GetLocalTime();
    let (mut time, mut date) = ([0u16; 80], [0u16; 120]);
    let time_length = GetTimeFormatEx(None, TIME_NOSECONDS, Some(&now), None, Some(&mut time)).max(1) as usize - 1;
    let date_length = GetDateFormatEx(None, DATE_LONGDATE, Some(&now), None, Some(&mut date), None).max(1) as usize - 1;
    format!("{}\n{}", String::from_utf16_lossy(&time[..time_length]), String::from_utf16_lossy(&date[..date_length]))
}

const CLASS: windows::core::PCWSTR = w!("MMWallpaper.Widgets");

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(window, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_MAP_OPTIONS_READ};

    fn screen() -> Screen {
        Screen { id: String::new(), number: 2, main: false, left: 2560, top: 362, width: 1920, height: 1080 }
    }

    #[test]
    fn a_widget_stays_on_its_screen() {
        let screen = screen();
        for glass in [false, true] {
            let (width, height) = size(Kind::Bars, &screen, glass);
            assert_eq!(corner(Kind::Bars, Place { on: true, x: 0.5, y: 0.5 }, &screen, glass), (960 - width / 2, 540 - height / 2));
            assert_eq!(corner(Kind::Bars, Place { on: true, x: -3.0, y: 9.0 }, &screen, glass), (0, 1080 - height));
            let (width, _) = size(Kind::Clock, &screen, glass);
            assert_eq!(corner(Kind::Clock, Place { on: true, x: 1.0, y: 0.0 }, &screen, glass), (1920 - width, 0));
        }
    }

    #[test]
    fn a_plate_of_glass_is_larger_than_what_lies_on_it() {
        let screen = screen();
        let (bare, plated) = (size(Kind::Clock, &screen, false), size(Kind::Clock, &screen, true));
        assert_eq!((plated.0 - bare.0, plated.1 - bare.1), (2 * room(&screen, true), 2 * room(&screen, true)));
        assert_eq!(room(&screen, false), 0);
    }

    /// Not a check: draws the widgets over a wallpaper into pictures, to be looked at. The wallpaper is
    /// a scene that is drawn without a window, and the glass is made from the small copy that the
    /// scene's own drawer hands over, as on the desktop. Needs `MMW_SHOTS` (a folder) and `MMW_PICTURE`.
    /// Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn draws_widgets_to_look_at() {
        let shots = std::path::PathBuf::from(std::env::var_os("MMW_SHOTS").expect("MMW_SHOTS"));
        let picture = std::path::PathBuf::from(std::env::var_os("MMW_PICTURE").expect("MMW_PICTURE"));
        let screen = Screen { id: String::new(), number: 1, main: true, left: 0, top: 0, width: 1920, height: 1080 };
        let look = crate::scene::Look { snow: 0.6, light: 0.5, ..Default::default() };
        let how = crate::scene::How { fit: Fit::Fill, speed: 1.0, look };
        // The drawer of a wallpaper without a screen shows its small copy under the name of no screen.
        behind::want(vec![String::new()]);
        let mut frames = Vec::new();
        crate::scene::render(&picture, how, (1920, 1080), 3, 0.5, |frame, pixels| {
            // SAFETY: the thread uses COM while `render` runs, and everything made here is dropped in here.
            unsafe {
                let tools = Tools::new().unwrap();
                let copy = behind::of("").expect("the scene hands over a small copy");
                let glass = Behind::ours(&tools, copy).unwrap();
                let canvas = |options| D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: options,
                    ..Default::default()
                };
                let whole = D2D_SIZE_U { width: 1920, height: 1080 };
                let wallpaper = tools.pen.CreateBitmap(whole, Some(pixels.as_ptr() as *const c_void), 1920 * 4, &canvas(D2D1_BITMAP_OPTIONS_NONE)).unwrap();
                let target = tools.pen.CreateBitmap(whole, None, 0, &canvas(D2D1_BITMAP_OPTIONS_TARGET)).unwrap();
                let mut items = Vec::new();
                let places = [
                    (Kind::Clock, (0.25, 0.25), true),
                    (Kind::Bars, (0.25, 0.75), true),
                    (Kind::Clock, (0.75, 0.25), false),
                    (Kind::Bars, (0.75, 0.75), false),
                    (Kind::Meter, (0.25, 0.5), true),
                    (Kind::Weather, (0.5, 0.5), true),
                    (Kind::Meter, (0.75, 0.5), false),
                    (Kind::Weather, (0.5, 0.12), frame != 2),
                ];
                for (kind, place, plate) in places {
                    let mut item = make_item(&tools, kind, &screen, plate).unwrap();
                    item.corner = corner(kind, Place { on: true, x: place.0, y: place.1 }, &screen, plate);
                    item.text = "12:59 PM\nFriday, January 1, 2027".into();
                    // The second picture catches the clock while 12:58 rolls to 12:59, the third a whole line that rolls.
                    item.was = match frame {
                        1 => Some(("12:58 PM\nFriday, January 1, 2027".into(), Instant::now() - Duration::from_secs_f32(ROLL * 0.45))),
                        2 => Some(("9:59 AM\nFriday, January 1, 2027".into(), Instant::now() - Duration::from_secs_f32(ROLL * 0.45))),
                        _ => None,
                    };
                    item.load = [0.37, 0.64];
                    // The weather widget at the top has nothing to show yet in the first picture.
                    if place.1 > 0.2 || frame > 0 {
                        item.report = Some(weather::Report { place: "London".into(), temperature: -0.4, high: 4.6, low: -2.3, words: "Partly cloudy", fahrenheit: false });
                    }
                    for (at, height) in item.heights.iter_mut().enumerate() {
                        *height = 0.15 + 0.8 * ((at as f32 * 0.37).sin() * 0.5 + 0.5);
                    }
                    items.push((item, plate));
                }
                tools.pen.SetTarget(&target);
                tools.pen.BeginDraw();
                tools.pen.DrawBitmap(&wallpaper, None, 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                for (item, plate) in &items {
                    // The plate without a copy behind it is what shows over a web page.
                    let behind = if *plate && item.kind == Kind::Clock || frame == 0 { Some(&glass) } else { None };
                    paint(&tools, behind, item, &screen, (item.corner.0 as f32, item.corner.1 as f32)).unwrap();
                }
                tools.pen.EndDraw(None, None).unwrap();
                tools.pen.SetTarget(None);
                let read = tools.pen.CreateBitmap(whole, None, 0, &canvas(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)).unwrap();
                read.CopyFromBitmap(None, &target, None).unwrap();
                let bits = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
                let mut rows = vec![0u8; 1920 * 1080 * 4];
                for (number, row) in rows.chunks_exact_mut(1920 * 4).enumerate() {
                    row.copy_from_slice(std::slice::from_raw_parts(bits.bits.add(number * bits.pitch as usize), 1920 * 4));
                }
                read.Unmap().unwrap();
                frames.push(rows);
            }
            true
        })
        .unwrap();
        behind::want(Vec::new());
        // The glass over Windows' own background, as it is on this PC's main screen: its small copy alone.
        // SAFETY: everything made here is dropped in here.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let tools = Tools::new().unwrap();
            let all = wallpaper::screens();
            let main = all.iter().find(|screen| screen.main).unwrap();
            match Behind::windows(&tools, main, &all, None) {
                Some(Ok(own)) => {
                    let read = tools.pen.CreateBitmap(
                        D2D_SIZE_U { width: own.size.0, height: own.size.1 },
                        None,
                        0,
                        &D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                    read.CopyFromBitmap(None, &own.picture, None).unwrap();
                    let bits = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
                    let row = own.size.0 as usize * 4;
                    let mut rows = vec![0u8; row * own.size.1 as usize];
                    for (number, into) in rows.chunks_exact_mut(row).enumerate() {
                        into.copy_from_slice(std::slice::from_raw_parts(bits.bits.add(number * bits.pitch as usize), row));
                    }
                    read.Unmap().unwrap();
                    crate::export::png(&shots.join("widgets-windows.png"), &rows, own.size).unwrap();
                    println!("Windows' own background was read: a small copy of {} x {}", own.size.0, own.size.1);
                }
                Some(Err(())) => println!("Windows' own background could not be made into a copy"),
                None => println!("Windows' own background is a plain color, or has no picture: the glass is only see-through there"),
            }
        }
        for (number, rows) in frames.iter().enumerate() {
            // SAFETY: only bytes are written to a file.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                crate::export::png(&shots.join(format!("widgets-{number}.png")), rows, (1920, 1080)).unwrap();
            }
        }
        assert_eq!(frames.len(), 3);
    }
}
