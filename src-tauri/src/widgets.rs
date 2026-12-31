//! The widgets on top of the wallpaper: a clock and sound bars.
//!
//! Every screen with a widget has one see-through window between the wallpaper and the desktop's icons.
//! Inside the desktop, Windows shows nothing but what the graphics card draws, so each widget is a small
//! surface on the graphics card that is laid into that window. All of it is drawn by one thread. The
//! clock is drawn again when its text changes, the bars about thirty times a second, and only while they
//! are allowed to move. Moving a widget only moves its surface; nothing is drawn again for that.

use crate::{
    sound::{Listener, BARS},
    wallpaper::{self, Screen},
};
use std::{
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface},
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_LONGDATE, TIME_NOSECONDS},
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F},
                D2D1CreateFactory, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1, ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
                D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
            },
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION},
            DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual},
            DirectWrite::{
                DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_WORD_WRAPPING_NO_WRAP,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Gdi::MapWindowPoints,
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
            LibraryLoader::GetModuleHandleW,
            SystemInformation::GetLocalTime,
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsWindow, KillTimer, PeekMessageW,
            PostThreadMessageW, RegisterClassW, SetTimer, SetWindowPos, HWND_TOP, MSG, PM_NOREMOVE, SWP_NOACTIVATE, WM_APP, WM_QUIT,
            WM_TIMER, WM_USER, WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_VISIBLE,
        },
    },
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Clock,
    Bars,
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
}

impl Default for Chosen {
    fn default() -> Self {
        Self { clock: Place { on: false, x: 0.5, y: 0.22 }, bars: Place { on: false, x: 0.5, y: 0.84 } }
    }
}

impl Chosen {
    pub fn of(&mut self, kind: Kind) -> &mut Place {
        match kind {
            Kind::Clock => &mut self.clock,
            Kind::Bars => &mut self.bars,
        }
    }

    fn all(&self) -> [(Kind, Place); 2] {
        [(Kind::Clock, self.clock), (Kind::Bars, self.bars)]
    }
}

/// What to show on one screen.
#[derive(Clone, PartialEq)]
pub struct Layout {
    pub screen: Screen,
    pub chosen: Chosen,
    /// Whether the bars may move. They rest while nobody can see them, and while the PC should be left alone.
    pub live: bool,
}

/// The size of a widget on a screen, in pixels. It grows with the screen.
pub fn size(kind: Kind, screen: &Screen) -> (i32, i32) {
    let (width, height) = (screen.width as f32, screen.height as f32);
    match kind {
        Kind::Clock => ((clock_text_size(screen) * 5.4).min(width) as i32, (clock_text_size(screen) * 1.85) as i32),
        Kind::Bars => ((width * 0.36) as i32, (height * 0.15) as i32),
    }
}

/// The height of the clock's digits.
fn clock_text_size(screen: &Screen) -> f32 {
    screen.height as f32 * 0.085
}

/// Where a widget is on its screen, in pixels from the screen's corner. It never leaves the screen.
fn corner(kind: Kind, place: Place, screen: &Screen) -> (i32, i32) {
    let (width, height) = size(kind, screen);
    let left = (place.x * screen.width as f32) as i32 - width / 2;
    let top = (place.y * screen.height as f32) as i32 - height / 2;
    (left.clamp(0, (screen.width - width).max(0)), top.clamp(0, (screen.height - height).max(0)))
}

/// Where a widget is and how big, all as parts of its screen from 0 to 1: the middle's x and y, the width and the height.
pub fn shape(kind: Kind, place: Place, screen: &Screen) -> [f32; 4] {
    let (width, height) = size(kind, screen);
    let (left, top) = corner(kind, place, screen);
    let (all_wide, all_high) = (screen.width.max(1) as f32, screen.height.max(1) as f32);
    [(left as f32 + width as f32 / 2.0) / all_wide, (top as f32 + height as f32 / 2.0) / all_high, width as f32 / all_wide, height as f32 / all_high]
}

/// Show these widgets, and no others. The list comes with the message, as a boxed `Vec<Layout>`.
const SHOW: u32 = WM_APP + 10;
/// How often the bars are drawn, in milliseconds.
const BARS_EVERY: u32 = 33;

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
        Ok(Self {
            surfaces: shared.GetAdapter()?.GetParent()?,
            white: pen.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.96 }, None)?,
            shadow: pen.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.32 }, None)?,
            pen,
            letters: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            layers: DCompositionCreateDevice(&shared)?,
            card,
        })
    }
}

/// The see-through window of one screen, in which that screen's widgets lie.
struct Layer {
    screen: Screen,
    window: HWND,
    /// Kept, because the window shows nothing without it.
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    items: Vec<Item>,
}

/// One widget.
struct Item {
    kind: Kind,
    size: (i32, i32),
    surface: IDXGISwapChain1,
    /// The surface, as something the pen can draw on.
    paper: ID2D1Bitmap1,
    /// The surface, as something that can be laid into the window and moved.
    piece: IDCompositionVisual,
    corner: (i32, i32),
    /// The clock's text as it is drawn now.
    text: String,
    /// The bars' heights as they are drawn now.
    heights: [f32; BARS],
    live: bool,
}

#[derive(Default)]
struct Drawer {
    tools: Option<Tools>,
    layers: Vec<Layer>,
    layouts: Vec<Layout>,
    listener: Option<Listener>,
    /// When listening was last tried in vain. It is tried again after a while.
    deaf_since: Option<Instant>,
    /// The timer of the bars, while any bars may move.
    fast: Option<usize>,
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
                WM_TIMER if message.hwnd.is_invalid() && Some(message.wParam.0) == self.fast => self.move_bars(),
                _ => {
                    DispatchMessageW(&message);
                }
            }
        }
        self.drop_all();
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
        let moving = self.layers.iter().flat_map(|layer| &layer.items).any(|item| item.kind == Kind::Bars && item.live);
        if moving && self.fast.is_none() {
            self.fast = Some(SetTimer(None, 0, BARS_EVERY, None));
        } else if !moving {
            if let Some(timer) = self.fast.take() {
                let _ = KillTimer(None, timer);
            }
            // Nothing listens while no bars move.
            self.listener = None;
            self.deaf_since = None;
        }
    }

    unsafe fn arrange_or_fail(&mut self) -> windows::core::Result<()> {
        let wanted: Vec<&Layout> = self.layouts.iter().filter(|layout| layout.chosen.all().iter().any(|(_, place)| place.on)).collect();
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
        let tools = self.tools.as_ref().unwrap();
        let (parent, icons) = wallpaper::desktop()?;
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

            for (kind, place) in layout.chosen.all() {
                let found = layer.items.iter().position(|item| item.kind == kind);
                if !place.on {
                    if let Some(found) = found {
                        layer.root.RemoveVisual(&layer.items.remove(found).piece)?;
                        changed = true;
                    }
                    continue;
                }
                let found = match found {
                    Some(found) => found,
                    None => {
                        let item = make_item(tools, kind, &layout.screen)?;
                        layer.root.AddVisual(&item.piece, true, None)?;
                        layer.items.push(item);
                        changed = true;
                        layer.items.len() - 1
                    }
                };
                let item = &mut layer.items[found];
                let corner = corner(kind, place, &layout.screen);
                if corner != item.corner {
                    item.corner = corner;
                    item.piece.SetOffsetX2(corner.0 as f32)?;
                    item.piece.SetOffsetY2(corner.1 as f32)?;
                    changed = true;
                }
                match kind {
                    Kind::Clock => {
                        let text = clock_text();
                        if text != item.text {
                            item.text = text;
                            draw_clock(tools, item, &layout.screen)?;
                        }
                    }
                    Kind::Bars => {
                        let was = std::mem::replace(&mut item.live, layout.live);
                        if was && !item.live {
                            // Put to rest.
                            item.heights = [0.0; BARS];
                            draw_bars(tools, item)?;
                        }
                    }
                }
            }
        }
        if changed {
            tools.layers.Commit()?;
        }
        Ok(())
    }

    /// One step of the bars: hears what plays now and moves every bar towards its new height.
    unsafe fn move_bars(&mut self) {
        if self.listener.is_none() && self.deaf_since.is_none_or(|since| since.elapsed() > Duration::from_secs(3)) {
            self.listener = Listener::open().ok();
            self.deaf_since = self.listener.is_none().then(Instant::now);
        }
        let heard = match self.listener.as_mut().map(|listener| listener.look()) {
            Some(Ok(heights)) => heights,
            Some(Err(_)) => {
                // The sound device is gone or another one is used now. Start again at the next step.
                self.listener = None;
                [0.0; BARS]
            }
            None => [0.0; BARS],
        };
        let Some(tools) = self.tools.as_ref() else { return };
        let mut failed = false;
        for item in self.layers.iter_mut().flat_map(|layer| &mut layer.items) {
            if item.kind != Kind::Bars || !item.live {
                continue;
            }
            let mut changed = false;
            for (now, new) in item.heights.iter_mut().zip(heard) {
                // Up fast, down slowly.
                let next = if new > *now { *now + (new - *now) * 0.55 } else { *now * 0.86 + new * 0.14 };
                let next = if next < 0.004 { 0.0 } else { next };
                changed |= (next - *now).abs() > 0.002;
                *now = next;
            }
            // Bars that stand still are not drawn again.
            if changed {
                failed |= draw_bars(tools, item).is_err();
            }
        }
        if failed {
            // Made anew by `arrange`, within a second.
            self.drop_all();
            self.tools = None;
        }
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
        Ok((target, root)) => Ok(Layer { screen: screen.clone(), window, _target: target, root, items: Vec::new() }),
        Err(error) => {
            let _ = DestroyWindow(window);
            Err(error)
        }
    }
}

unsafe fn make_item(tools: &Tools, kind: Kind, screen: &Screen) -> windows::core::Result<Item> {
    let size = size(kind, screen);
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
    let mut item = Item { kind, size, surface, paper, piece, corner: (i32::MIN, i32::MIN), text: String::new(), heights: [0.0; BARS], live: false };
    if kind == Kind::Bars {
        // Shown at rest until they may move.
        draw_bars(tools, &mut item)?;
    }
    Ok(item)
}

/// Draws on a widget's surface, which is see-through at the start, and shows the result.
unsafe fn draw(tools: &Tools, item: &Item, what: impl FnOnce(&ID2D1DeviceContext)) -> windows::core::Result<()> {
    tools.pen.SetTarget(&item.paper);
    tools.pen.BeginDraw();
    tools.pen.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
    what(&tools.pen);
    let drawn = tools.pen.EndDraw(None, None);
    tools.pen.SetTarget(None);
    drawn?;
    item.surface.Present(0, DXGI_PRESENT(0)).ok()
}

unsafe fn draw_clock(tools: &Tools, item: &Item, screen: &Screen) -> windows::core::Result<()> {
    let big = clock_text_size(screen);
    let small = big * 0.27;
    let (time_style, date_style) = (style(tools, big)?, style(tools, small)?);
    let (time, date) = item.text.split_once('\n').unwrap_or((&item.text, ""));
    let (time, date): (Vec<u16>, Vec<u16>) = (time.encode_utf16().collect(), date.encode_utf16().collect());
    let width = item.size.0 as f32;
    let lines = [(&time, &time_style, 0.0, big * 1.3, big), (&date, &date_style, big * 1.28, big * 1.85, small)];
    draw(tools, item, |pen| {
        for (text, style, top, bottom, size) in lines {
            // A soft shadow under the letters, so that they can be read on a light wallpaper too.
            for (down, brush) in [(size * 0.07, &tools.shadow), (size * 0.03, &tools.shadow), (0.0, &tools.white)] {
                let area = D2D_RECT_F { left: 0.0, top: top + down, right: width, bottom: bottom + down };
                pen.DrawText(text, style, &area, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    })
}

unsafe fn style(tools: &Tools, size: f32) -> windows::core::Result<IDWriteTextFormat> {
    let style = tools.letters.CreateTextFormat(
        w!("Segoe UI Variable Display"),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!(""),
    )?;
    style.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    style.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    Ok(style)
}

unsafe fn draw_bars(tools: &Tools, item: &mut Item) -> windows::core::Result<()> {
    let (width, height) = (item.size.0 as f32, item.size.1 as f32);
    let step = width / BARS as f32;
    let thick = (step * 0.62).max(2.0);
    // Room at the bottom for the shadow.
    let floor = height - 3.0;
    let heights = item.heights;
    draw(tools, item, |pen| {
        for (bar, level) in heights.iter().enumerate() {
            let tall = thick + level * (floor - thick - 2.0);
            let left = bar as f32 * step + (step - thick) / 2.0;
            for (down, brush) in [(2.0, &tools.shadow), (0.0, &tools.white)] {
                let rect = D2D_RECT_F { left, top: floor - tall + down, right: left + thick, bottom: floor + down };
                pen.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: thick / 2.0, radiusY: thick / 2.0 }, brush);
            }
        }
    })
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

    #[test]
    fn a_widget_stays_on_its_screen() {
        let screen = Screen { id: String::new(), number: 2, main: false, left: 2560, top: 362, width: 1920, height: 1080 };
        let (width, height) = size(Kind::Bars, &screen);
        assert_eq!(corner(Kind::Bars, Place { on: true, x: 0.5, y: 0.5 }, &screen), (960 - width / 2, 540 - height / 2));
        assert_eq!(corner(Kind::Bars, Place { on: true, x: -3.0, y: 9.0 }, &screen), (0, 1080 - height));
        let (width, _) = size(Kind::Clock, &screen);
        assert_eq!(corner(Kind::Clock, Place { on: true, x: 1.0, y: 0.0 }, &screen), (1920 - width, 0));
    }
}
