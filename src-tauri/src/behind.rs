//! What lies behind the widgets: a small picture of each screen's wallpaper, for the glass plates.
//!
//! A glass plate shows, blurred, what is behind it. The widgets can't look through their own window, so
//! whoever draws a screen's wallpaper (a video, a picture, a scene) also draws a small copy of it onto
//! a sheet of the graphics card that the widgets may read. Here both sides find each other: the widgets
//! say which screens have glass, and the wallpapers say where their small copy is.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
use windows::{
    core::Interface,
    Win32::Graphics::{
        Direct3D11::{
            ID3D11Device, ID3D11RenderTargetView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_DEFAULT,
        },
        Dxgi::{
            Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
            IDXGIResource,
        },
    },
};

/// The small copy of one screen's wallpaper, as the widgets are told about it.
#[derive(Clone, Copy, PartialEq)]
pub struct Copy {
    /// Windows' name for the sheet, by which another part of the app can open it.
    pub sheet: isize,
    pub size: (u32, u32),
    /// How often it was drawn. The widgets draw their glass again when this has changed.
    pub drawn: u64,
    owner: u64,
}

static COPIES: Mutex<Option<HashMap<String, Copy>>> = Mutex::new(None);
static WANTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OWNERS: AtomicU64 = AtomicU64::new(1);

/// A number for one drawer of wallpapers, so that it only ever takes away what it showed itself.
pub fn owner() -> u64 {
    OWNERS.fetch_add(1, Ordering::Relaxed)
}

/// The widgets say which screens have a glass plate now. Only for those, small copies are drawn.
pub fn want(screens: Vec<String>) {
    *WANTED.lock().unwrap() = screens;
}

pub fn wanted(screen: &str) -> bool {
    WANTED.lock().unwrap().iter().any(|wanted| wanted == screen)
}

/// A wallpaper says that it has drawn its small copy for a screen.
pub fn drawn(screen: &str, owner: u64, small: &Small) {
    let mut copies = COPIES.lock().unwrap();
    let copy = copies.get_or_insert_with(HashMap::new).entry(screen.to_string()).or_insert(Copy { sheet: 0, size: (0, 0), drawn: 0, owner });
    *copy = Copy { sheet: small.sheet, size: small.size, drawn: copy.drawn + 1, owner };
}

/// A wallpaper takes its small copies away: it ends, or nobody wants them any more.
pub fn gone(owner: u64, screen: Option<&str>) {
    if let Some(copies) = COPIES.lock().unwrap().as_mut() {
        copies.retain(|of, copy| copy.owner != owner || screen.is_some_and(|screen| screen != of));
    }
}

/// The small copy of this screen's wallpaper, if a wallpaper of ours draws one.
pub fn of(screen: &str) -> Option<Copy> {
    COPIES.lock().unwrap().as_ref()?.get(screen).copied()
}

/// How many times smaller than the screen the copy is. Small is enough, since it is only shown blurred.
const SMALLER: i32 = 8;

/// A small sheet on the graphics card of whoever draws a wallpaper, which the widgets' own graphics
/// card tools can open and read.
pub struct Small {
    pub texture: ID3D11Texture2D,
    pub target: ID3D11RenderTargetView,
    pub size: (u32, u32),
    sheet: isize,
}

impl Small {
    /// For a screen, or anything else of this width and height.
    pub unsafe fn new(device: &ID3D11Device, wide: i32, high: i32) -> windows::core::Result<Self> {
        let none = windows::core::Error::empty;
        let size = ((wide / SMALLER).max(16) as u32, (high / SMALLER).max(16) as u32);
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            // Shared: other graphics card tools of this app may open it.
            MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
            ..Default::default()
        };
        let (mut texture, mut target) = (None, None);
        device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let texture: ID3D11Texture2D = texture.ok_or_else(none)?;
        device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
        let sheet = texture.cast::<IDXGIResource>()?.GetSharedHandle()?.0 as isize;
        Ok(Self { texture, target: target.ok_or_else(none)?, size, sheet })
    }

    /// A part of a screen, in this sheet's own smaller measure: left, top, right, bottom.
    pub fn part(&self, of: (i32, i32), left: i32, top: i32, right: i32, bottom: i32) -> (i32, i32, i32, i32) {
        let (wide, high) = (self.size.0 as f32 / of.0.max(1) as f32, self.size.1 as f32 / of.1.max(1) as f32);
        ((left as f32 * wide).round() as i32, (top as f32 * high).round() as i32, (right as f32 * wide).round() as i32, (bottom as f32 * high).round() as i32)
    }
}
