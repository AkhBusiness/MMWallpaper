//! The icons on the Windows desktop: their size, where each one is, whether they show, and the picture of a shortcut.
//!
//! These are Windows' own icons, not something this app draws. Explorer is asked, through the same
//! doors that its own menus use, to show them differently. Everything here changes the person's real
//! desktop, so the app keeps how it was before its first change and can put that back.

use serde::{Deserialize, Serialize};
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    core::{Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, POINT},
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
            WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, IServiceProvider, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
                STGM_READWRITE,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            Common::{ITEMIDLIST, STRRET},
            IFolderView2, IShellBrowser, IShellFolder, IShellLinkW, IShellWindows, SHChangeNotify, SHGetKnownFolderPath, ShellLink, ShellWindows,
            StrRetToStrW, FOLDERID_Desktop, FOLDERVIEWMODE, FVM_ICON, FWF_AUTOARRANGE, FWF_NOICONS, FWF_SNAPTOGRID, KNOWN_FOLDER_FLAG,
            SHCNE_UPDATEITEM, SHCNF_PATHW, SHGDN_FORPARSING, SID_STopLevelBrowser, SVGIO_ALLVIEW, SVSI_POSITIONITEM, SWC_DESKTOP,
            SWFO_NEEDDISPATCH,
        },
    },
};

/// How the desktop's icons look and where they are.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// The size of the pictures, in pixels. Windows' own "medium" is 48.
    pub size: i32,
    /// Windows keeps them in rows by itself, so that they cannot be put anywhere.
    pub auto: bool,
    /// They jump to the nearest place of an unseen grid.
    pub grid: bool,
    pub hidden: bool,
    /// Each icon by Windows' full name for it, and where its corner is.
    pub places: Vec<(String, i32, i32)>,
}

type Fallible<T> = windows::core::Result<T>;

/// Does something with COM, which the Windows shell needs, on whatever thread this is.
fn with_shell<T>(what: impl FnOnce() -> Fallible<T>) -> Result<T, ()> {
    // SAFETY: balanced, and everything made inside is dropped before the thread gives COM up.
    unsafe {
        let mine = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let done = what();
        if mine {
            CoUninitialize();
        }
        done.map_err(|_| ())
    }
}

/// The desktop, as the list of icons that Explorer shows there.
unsafe fn desktop() -> Fallible<IFolderView2> {
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    let mut handle = 0;
    // Number 0 is the desktop's folder, and the second one is left empty.
    let found = windows.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut handle, SWFO_NEEDDISPATCH)?;
    let browser: IShellBrowser = found.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
    browser.QueryActiveShellView()?.cast()
}

/// Calls `each` with every icon and Windows' full name for it.
unsafe fn every_icon(view: &IFolderView2, mut each: impl FnMut(*const ITEMIDLIST, String) -> Fallible<()>) -> Fallible<()> {
    let folder: IShellFolder = view.GetFolder()?;
    for at in 0..view.ItemCount(SVGIO_ALLVIEW)? {
        let icon = view.Item(at)?;
        let mut text = STRRET::default();
        let mut name = PWSTR::null();
        let named = folder.GetDisplayNameOf(icon, SHGDN_FORPARSING, &mut text).and_then(|_| StrRetToStrW(&mut text, Some(icon), &mut name));
        let done = named.and_then(|_| {
            let full = name.to_string().unwrap_or_default();
            CoTaskMemFree(Some(name.0.cast()));
            each(icon, full)
        });
        CoTaskMemFree(Some(icon.cast()));
        done?;
    }
    Ok(())
}

/// The size and the switches, without the places.
unsafe fn glance_at(view: &IFolderView2) -> Fallible<Look> {
    let (mut mode, mut size) = (FOLDERVIEWMODE::default(), 0);
    view.GetViewModeAndIconSize(&mut mode, &mut size)?;
    let flags = view.GetCurrentFolderFlags()?;
    let has = |flag: i32| flags & flag as u32 != 0;
    Ok(Look { size, auto: has(FWF_AUTOARRANGE.0), grid: has(FWF_SNAPTOGRID.0), hidden: has(FWF_NOICONS.0), places: Vec::new() })
}

/// The size of the icons and whether they show now. Quick, because the icons themselves are not asked about.
pub fn glance() -> Result<Look, ()> {
    // SAFETY: only asks Explorer.
    with_shell(|| unsafe { glance_at(&desktop()?) })
}

unsafe fn read_from(view: &IFolderView2) -> Fallible<Look> {
    let mut look = glance_at(view)?;
    if view.ItemCount(SVGIO_ALLVIEW)? == 0 {
        // Explorer may be listing them anew just now.
        wait_for_icons(view);
    }
    every_icon(view, |icon, name| {
        let at = view.GetItemPosition(icon)?;
        look.places.push((name, at.x, at.y));
        Ok(())
    })?;
    Ok(look)
}

/// How the desktop's icons are now.
pub fn read() -> Result<Look, ()> {
    // SAFETY: only asks Explorer.
    with_shell(|| unsafe { read_from(&desktop()?) })
}

pub fn set_size(size: i32) -> Result<(), ()> {
    // SAFETY: asks Explorer to do what its own "View" menu does.
    with_shell(|| unsafe { desktop()?.SetViewModeAndIconSize(FVM_ICON, size.clamp(16, 256)) })
}

pub fn set_hidden(hidden: bool) -> Result<(), ()> {
    // SAFETY: the same as "Show desktop icons" in the desktop's own menu.
    with_shell(|| unsafe { desktop()?.SetCurrentFolderFlags(FWF_NOICONS.0 as u32, if hidden { FWF_NOICONS.0 as u32 } else { 0 }) })
}

/// After a switch or the size was changed, Explorer lists the icons anew, and for a moment there are
/// none. Waits until the list is there again and no longer grows, for three seconds at most.
unsafe fn wait_for_icons(view: &IFolderView2) {
    let mut before = -1;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let count = view.ItemCount(SVGIO_ALLVIEW).unwrap_or(0);
        if count > 0 && count == before {
            return;
        }
        before = count;
    }
}

/// Makes the desktop look like this: the size, whether the icons show, and the place of every icon
/// that is still there. Icons that are new since then stay where they are.
pub fn apply(look: &Look) -> Result<(), ()> {
    // SAFETY: asks Explorer to do what dragging icons and its own menus do.
    with_shell(|| unsafe {
        let view = desktop()?;
        let now = glance_at(&view)?;
        if now.size != look.size {
            view.SetViewModeAndIconSize(FVM_ICON, look.size.clamp(16, 256))?;
        }
        // Icons can only be put somewhere while they show and Windows does not line them up by itself,
        // and they stay exactly there only while the grid is off. All three are set as kept afterwards.
        let all = (FWF_AUTOARRANGE.0 | FWF_SNAPTOGRID.0 | FWF_NOICONS.0) as u32;
        if now.auto || now.grid || now.hidden {
            view.SetCurrentFolderFlags(all, 0)?;
        }
        wait_for_icons(&view);
        every_icon(&view, |icon, name| {
            if let Some((_, x, y)) = look.places.iter().find(|(other, _, _)| *other == name) {
                view.SelectAndPositionItems(1, &icon, Some(&POINT { x: *x, y: *y }), SVSI_POSITIONITEM.0 as u32)?;
            }
            Ok(())
        })?;
        let kept = if look.auto { FWF_AUTOARRANGE.0 } else { 0 } | if look.grid { FWF_SNAPTOGRID.0 } else { 0 } | if look.hidden { FWF_NOICONS.0 } else { 0 };
        if kept != 0 {
            view.SetCurrentFolderFlags(all, kept as u32)?;
        }
        Ok(())
    })
}
/// The shortcuts in this person's own Desktop folder, by name, sorted.
pub fn shortcuts() -> Vec<PathBuf> {
    // SAFETY: the text Windows gives is freed after it was copied.
    let folder = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None).ok().map(|text| {
            let folder = PathBuf::from(text.to_string().unwrap_or_default());
            CoTaskMemFree(Some(text.0.cast()));
            folder
        })
    };
    let mut all: Vec<PathBuf> = folder
        .and_then(|folder| std::fs::read_dir(folder).ok())
        .map(|files| files.flatten().map(|file| file.path()).filter(|file| file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("lnk"))).collect())
        .unwrap_or_default();
    all.sort();
    all
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

unsafe fn open_shortcut(shortcut: &Path) -> Fallible<(IShellLinkW, IPersistFile)> {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
    let file: IPersistFile = link.cast()?;
    file.Load(PCWSTR(wide(shortcut).as_ptr()), STGM_READWRITE)?;
    Ok((link, file))
}

/// The file that a shortcut takes its picture from, and which picture of that file. An empty name means "the program's own".
pub fn picture_of(shortcut: &Path) -> Result<(String, i32), ()> {
    // SAFETY: only reads the shortcut.
    with_shell(|| unsafe {
        let (link, _) = open_shortcut(shortcut)?;
        let (mut from, mut number) = ([0u16; 1024], 0);
        link.GetIconLocation(&mut from, &mut number)?;
        let length = from.iter().position(|c| *c == 0).unwrap_or(0);
        Ok((String::from_utf16_lossy(&from[..length]), number))
    })
}

/// Gives a shortcut another picture, and tells Windows to draw it again.
pub fn set_picture(shortcut: &Path, from: &str, number: i32) -> Result<(), ()> {
    // SAFETY: the texts end with a zero and live until the calls are over.
    with_shell(|| unsafe {
        let (link, file) = open_shortcut(shortcut)?;
        link.SetIconLocation(&HSTRING::from(from), number)?;
        file.Save(PCWSTR::null(), true)?;
        let path = wide(shortcut);
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(path.as_ptr().cast()), None);
        Ok(())
    })
}

/// Makes an icon file out of a picture such as a PNG or a JPG: the picture, made to fit in a square of
/// 256 pixels with nothing around it, in the kind of file that Windows takes for icons.
pub fn make_icon(picture: &Path, to: &Path) -> Result<(), ()> {
    const SIDE: u32 = 256;
    let png = to.with_extension("png");
    // SAFETY: the buffers are as large as the sizes given with them.
    with_shell(|| unsafe {
        let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_ALL)?;
        let frame = imaging.CreateDecoderFromFilename(&HSTRING::from(picture), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (mut wide, mut high) = (0, 0);
        frame.GetSize(&mut wide, &mut high)?;
        let grow = (SIDE as f64 / wide.max(1) as f64).min(SIDE as f64 / high.max(1) as f64);
        let (wide, high) = (((wide as f64 * grow).round() as u32).clamp(1, SIDE), ((high as f64 * grow).round() as u32).clamp(1, SIDE));
        let scaler = imaging.CreateBitmapScaler()?;
        scaler.Initialize(&frame, wide, high, WICBitmapInterpolationModeFant)?;
        let colors = imaging.CreateFormatConverter()?;
        colors.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut small = vec![0u8; (wide * high * 4) as usize];
        colors.CopyPixels(std::ptr::null(), wide * 4, &mut small)?;
        // In the middle of a see-through square.
        let mut square = vec![0u8; (SIDE * SIDE * 4) as usize];
        let (left, top) = (((SIDE - wide) / 2) as usize, ((SIDE - high) / 2) as usize);
        for row in 0..high as usize {
            let from = row * wide as usize * 4;
            let at = ((top + row) * SIDE as usize + left) * 4;
            square[at..at + wide as usize * 4].copy_from_slice(&small[from..from + wide as usize * 4]);
        }
        let bitmap = imaging.CreateBitmapFromMemory(SIDE, SIDE, &GUID_WICPixelFormat32bppBGRA, SIDE * 4, &square)?;
        let stream = imaging.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(png.as_path()), GENERIC_WRITE.0)?;
        let encoder = imaging.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut page = None;
        encoder.CreateNewFrame(&mut page, std::ptr::null_mut())?;
        let page = page.ok_or_else(windows::core::Error::empty)?;
        page.Initialize(None)?;
        page.WriteSource(&bitmap, std::ptr::null())?;
        page.Commit()?;
        encoder.Commit()
    })?;
    // An icon file is a short list of what is inside, and then, for large icons, a PNG as it is.
    let picture = std::fs::read(&png).map_err(|_| ())?;
    let _ = std::fs::remove_file(&png);
    let mut icon = vec![0, 0, 1, 0, 1, 0]; // an icon file with one picture
    icon.extend([0, 0, 0, 0, 1, 0, 32, 0]); // 256 by 256 (written as 0), 32 bits
    icon.extend((picture.len() as u32).to_le_bytes());
    icon.extend(22u32.to_le_bytes()); // the picture starts right after this list
    icon.extend(picture);
    std::fs::write(to, icon).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    /// Not a check: prints how this PC's desktop icons are now. Changes nothing. Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn prints_the_desktop() {
        let look = super::read().expect("the desktop could not be read");
        println!("size {}, lined up by Windows: {}, grid: {}, hidden: {}, icons: {}", look.size, look.auto, look.grid, look.hidden, look.places.len());
        for (name, x, y) in look.places.iter().take(4) {
            println!("  {x},{y}  {}", name.rsplit('\\').next().unwrap_or(name));
        }
        let shortcuts = super::shortcuts();
        println!("shortcuts in the Desktop folder: {}", shortcuts.len());
        if let Some(first) = shortcuts.first() {
            println!("  first: {:?} takes its picture from {:?}", first.file_name().unwrap_or_default(), super::picture_of(first));
        }
    }
}
