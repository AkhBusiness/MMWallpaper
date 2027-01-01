//! Themes: one package that sets a wallpaper, the widgets, and the look of Windows.
//!
//! A theme has a folder of its own in the app's data, with its file (`theme.json`), a small picture
//! of it, and the files it brings: a wallpaper, icons, mouse pointers. To hand a theme to somebody,
//! the folder is packed into one file (`.mmtheme`): a few letters that say what it is, and then each
//! file with its name and its length before it.
//!
//! A theme file comes from somebody else, so nothing in it is trusted: only files with plain names
//! and of known kinds are taken out of it, and what its `theme.json` asks for is checked word by word.

use crate::{scene::Look, widgets::Chosen, winlook};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The kind of file that a packed theme is.
pub const KIND: &str = "mmtheme";
const FILE: &str = "theme.json";
pub const PREVIEW: &str = "preview.jpg";
/// The folder inside a theme that holds its scene, when its wallpaper is one.
pub const SCENE: &str = "scene";
const MAGIC: &[u8; 8] = b"MMTHEME\x01";
/// The backgrounds the app can make by itself.
pub const READY: [&str; 3] = ["aurora", "stars", "dots"];
const VIDEOS: [&str; 7] = ["mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm"];
pub const PICTURES: [&str; 5] = ["jpg", "jpeg", "png", "bmp", "webp"];
const IN_SCENE: [&str; 7] = ["mmscene", "jpg", "jpeg", "png", "bmp", "webp", "glb"];
const MOST_FILES: usize = 400;
const MOST_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// The wallpaper of a theme.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Wallpaper {
    /// A video or a picture: a file in the theme's folder.
    File(String),
    /// A scene from the editor: the folder `scene` in the theme's folder.
    Scene,
    /// A page on the web.
    Link(String),
    /// One of the backgrounds the app makes by itself (`READY`).
    Ready(String),
}

/// What a theme sets. Every part may be missing: then the theme leaves it as it is.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub wallpaper: Option<Wallpaper>,
    /// The effects of the wallpaper, when that is a picture.
    pub look: Option<Look>,
    pub widgets: Option<Chosen>,
    /// The accent color of Windows, as "#rrggbb".
    pub color: Option<String>,
    pub dark: Option<bool>,
    /// Where the taskbar's buttons sit: "left" or "middle".
    pub taskbar: Option<String>,
    /// The icons, by the names in `winlook::ICONS`, and the mouse pointers, by those in
    /// `winlook::POINTERS`. Each is a file in the theme's folder, or "win:" and what Windows itself
    /// writes for one of its own.
    pub icons: HashMap<String, String>,
    pub pointers: HashMap<String, String>,
}

/// Why a theme file could not be brought in, in words for the page.
#[derive(Debug, PartialEq)]
pub enum Wrong {
    NotRead,
    NotATheme,
    Broken,
    TooLarge,
}

impl Wrong {
    pub fn words(&self) -> &'static str {
        match self {
            Wrong::NotRead => "The file can't be read.",
            Wrong::NotATheme => "This is not a theme of MMWallpaper. A theme is a file that ends in .mmtheme.",
            Wrong::Broken => "This theme file is damaged, or holds something a theme may not hold.",
            Wrong::TooLarge => "This theme file is too large.",
        }
    }
}

/// Whether a name is that of a file of one of these kinds, and nothing else: no folder, no dots that
/// lead elsewhere, only letters, digits and a few marks.
pub fn is_plain(name: &str, kinds: &[&str]) -> bool {
    let fine = |letter: char| letter.is_ascii_alphanumeric() || " _-.()".contains(letter);
    let kind = name.rsplit_once('.').map(|(_, kind)| kind.to_ascii_lowercase());
    !name.is_empty() && name.len() <= 80 && !name.starts_with('.') && !name.starts_with(' ') && name.chars().all(fine) && kind.is_some_and(|kind| kinds.contains(&kind.as_str()))
}

/// Whether a packed theme may hold a file of this name.
fn allowed(name: &str) -> bool {
    if let Some(inside) = name.strip_prefix("scene/") {
        return is_plain(inside, &IN_SCENE);
    }
    name == FILE || name == PREVIEW || is_plain(name, &VIDEOS) || is_plain(name, &PICTURES) || is_plain(name, &["ico", "cur", "ani"])
}

/// A link to a page on the web, as the app takes it: written whole, or nothing when it is none.
pub fn link(address: &str) -> Option<String> {
    let link = url::Url::parse(address.trim()).ok()?;
    (matches!(link.scheme(), "https" | "http") && link.host_str().is_some_and(|site| site.contains('.') || site == "localhost")).then(|| link.to_string())
}

/// Whether a wallpaper's file is a picture.
pub fn is_picture(name: &str) -> bool {
    is_plain(name, &PICTURES)
}

impl Theme {
    /// The theme with everything in it made safe: what is not written as it must be is left out.
    pub fn tidy(mut self) -> Self {
        let name: String = self.name.trim().chars().filter(|letter| !letter.is_control()).take(60).collect();
        self.name = if name.trim().is_empty() { "Theme".into() } else { name.trim().to_string() };
        self.wallpaper = self.wallpaper.and_then(|wallpaper| match wallpaper {
            Wallpaper::File(name) if is_plain(&name, &VIDEOS) || is_plain(&name, &PICTURES) => Some(Wallpaper::File(name)),
            Wallpaper::Scene => Some(Wallpaper::Scene),
            Wallpaper::Link(address) => link(&address).map(Wallpaper::Link),
            Wallpaper::Ready(kind) if READY.contains(&kind.as_str()) => Some(Wallpaper::Ready(kind)),
            _ => None,
        });
        let pictured = matches!(&self.wallpaper, Some(Wallpaper::File(name)) if is_picture(name));
        self.look = self.look.filter(|_| pictured).map(Look::tidy);
        if let Some(widgets) = &mut self.widgets {
            for kind in [crate::widgets::Kind::Clock, crate::widgets::Kind::Bars, crate::widgets::Kind::Meter, crate::widgets::Kind::Weather] {
                let place = widgets.of(kind);
                let part = |value: f32, otherwise: f32| if value.is_finite() { value.clamp(0.0, 1.0) } else { otherwise };
                (place.x, place.y) = (part(place.x, 0.5), part(place.y, 0.5));
                let design = widgets.design(kind);
                widgets.set_design(kind, design);
            }
        }
        self.color = self.color.filter(|color| winlook::color(color).is_some()).map(|color| color.to_ascii_lowercase());
        self.taskbar = self.taskbar.filter(|place| place == "left" || place == "middle");
        let fine = |written: &str, kinds: &[&str]| written.strip_prefix("win:").map_or_else(|| is_plain(written, kinds), winlook::is_windows_own);
        self.icons.retain(|which, written| winlook::ICONS.iter().any(|(known, _, _)| known == which) && fine(written, &["ico"]));
        self.pointers.retain(|which, written| winlook::POINTERS.contains(&which.as_str()) && fine(written, &["cur", "ani"]));
        self
    }

    /// The theme without the parts whose files are not in its folder.
    fn with_what_is_there(mut self, folder: &Path) -> Self {
        let there = |name: &str| folder.join(name).is_file();
        self.wallpaper = self.wallpaper.filter(|wallpaper| match wallpaper {
            Wallpaper::File(name) => there(name),
            Wallpaper::Scene => scene_is_safe(&folder.join(SCENE)),
            _ => true,
        });
        if self.wallpaper.is_none() {
            self.look = None;
        }
        self.icons.retain(|_, written| written.starts_with("win:") || there(written));
        self.pointers.retain(|_, written| written.starts_with("win:") || there(written));
        self
    }

    /// Whether the theme sets anything at all.
    pub fn is_empty(&self) -> bool {
        self.wallpaper.is_none() && self.widgets.is_none() && self.color.is_none() && self.dark.is_none() && self.taskbar.is_none() && self.icons.is_empty() && self.pointers.is_empty()
    }
}

/// Whether a scene that came with a theme names only files of its own folder. A scene's file says
/// where its pictures and models are; one from somebody else must not point anywhere else, on this
/// PC or on another computer.
fn scene_is_safe(folder: &Path) -> bool {
    let file = folder.join("scene.mmscene");
    if fs::metadata(&file).map_or(true, |about| about.len() > 1024 * 1024) {
        return false;
    }
    let Some(scene) = fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else { return false };
    let Some(layers) = scene.get("layers").and_then(|layers| layers.as_array()) else { return false };
    layers.iter().all(|layer| {
        ["file", "painted"].iter().all(|what| match layer.get(what) {
            None | Some(serde_json::Value::Null) => true,
            Some(serde_json::Value::String(name)) => name.is_empty() || (is_plain(name, &IN_SCENE) && folder.join(name).is_file()),
            _ => false,
        })
    })
}

/// Whether this is the name of a theme's folder, as the app makes them.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.starts_with("theme-") && id.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '-')
}

/// A new folder for a theme, with its name.
pub fn new_folder(all: &Path) -> io::Result<(String, PathBuf)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_millis()).unwrap_or(0);
    for more in 0..1000 {
        let id = format!("theme-{:x}", now + more);
        let folder = all.join(&id);
        if !folder.exists() && !all.join(format!("{id}.part")).exists() {
            fs::create_dir_all(&folder)?;
            return Ok((id, folder));
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free name"))
}

pub fn read(all: &Path, id: &str) -> Option<Theme> {
    if !is_id(id) {
        return None;
    }
    let folder = all.join(id);
    let theme: Theme = serde_json::from_str(&fs::read_to_string(folder.join(FILE)).ok()?).ok()?;
    Some(theme.tidy().with_what_is_there(&folder))
}

/// The themes that were saved or brought in, the oldest first.
pub fn list(all: &Path) -> Vec<(String, Theme)> {
    let mut ids: Vec<String> = fs::read_dir(all).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|id| is_id(id)).collect();
    ids.sort();
    ids.into_iter().filter_map(|id| read(all, &id).map(|theme| (id, theme))).collect()
}

pub fn write(folder: &Path, theme: &Theme) -> io::Result<()> {
    let text = serde_json::to_string_pretty(theme).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "theme"))?;
    fs::write(folder.join(FILE), text)
}

/// Deletes a theme with its folder. Only a folder that holds a theme's file is touched.
pub fn remove(all: &Path, id: &str) {
    if is_id(id) && all.join(id).join(FILE).is_file() {
        let _ = fs::remove_dir_all(all.join(id));
    }
}

/// Copies the files of a scene into another folder: its own file, its pictures and its models.
pub fn copy_scene(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file() && is_plain(&name, &IN_SCENE) {
            fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

/// Packs a theme's folder into one file.
pub fn pack(folder: &Path, to: &Path) -> io::Result<()> {
    let mut names: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(folder)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file() && allowed(&name) {
            names.push((name, entry.path()));
        }
    }
    for entry in fs::read_dir(folder.join(SCENE)).into_iter().flatten().flatten() {
        let name = format!("scene/{}", entry.file_name().to_string_lossy());
        if entry.path().is_file() && allowed(&name) {
            names.push((name, entry.path()));
        }
    }
    // The theme's own file first: it says what the rest is.
    names.sort_by_key(|(name, _)| (name != FILE, name.clone()));
    let mut out = io::BufWriter::new(fs::File::create(to)?);
    out.write_all(MAGIC)?;
    for (name, file) in names {
        let length = fs::metadata(&file)?.len();
        out.write_all(&(name.len() as u16).to_le_bytes())?;
        out.write_all(name.as_bytes())?;
        out.write_all(&length.to_le_bytes())?;
        if io::copy(&mut fs::File::open(&file)?.take(length), &mut out)? != length {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, name));
        }
    }
    out.write_all(&0u16.to_le_bytes())?;
    out.flush()
}

/// Takes a packed theme apart into a new folder of its own, and gives that folder's name. Nothing
/// stays behind when the file is not a sound theme.
pub fn unpack(file: &Path, all: &Path) -> Result<String, Wrong> {
    let mut from = io::BufReader::new(fs::File::open(file).map_err(|_| Wrong::NotRead)?);
    let mut magic = [0u8; 8];
    if from.read_exact(&mut magic).is_err() || &magic != MAGIC {
        return Err(Wrong::NotATheme);
    }
    fs::create_dir_all(all).map_err(|_| Wrong::NotRead)?;
    let (id, folder) = new_folder(all).map_err(|_| Wrong::NotRead)?;
    // Taken apart beside its place, and moved there only when all of it was fine.
    let _ = fs::remove_dir(&folder);
    let part = all.join(format!("{id}.part"));
    let taken = (|| -> Result<(), Wrong> {
        fs::create_dir_all(&part).map_err(|_| Wrong::NotRead)?;
        let (mut files, mut bytes) = (0usize, 0u64);
        loop {
            let mut short = [0u8; 2];
            from.read_exact(&mut short).map_err(|_| Wrong::Broken)?;
            let name_length = u16::from_le_bytes(short) as usize;
            if name_length == 0 {
                break;
            }
            let mut name = vec![0u8; name_length.min(200)];
            if name_length > 200 || from.read_exact(&mut name).is_err() {
                return Err(Wrong::Broken);
            }
            let name = String::from_utf8(name).map_err(|_| Wrong::Broken)?;
            let mut long = [0u8; 8];
            from.read_exact(&mut long).map_err(|_| Wrong::Broken)?;
            let length = u64::from_le_bytes(long);
            files += 1;
            bytes = bytes.saturating_add(length);
            if !allowed(&name) || (name == FILE && length > 1024 * 1024) {
                return Err(Wrong::Broken);
            }
            if files > MOST_FILES || bytes > MOST_BYTES {
                return Err(Wrong::TooLarge);
            }
            let to = part.join(name.replace('/', "\\"));
            if to.exists() {
                return Err(Wrong::Broken);
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|_| Wrong::NotRead)?;
            }
            let mut out = fs::File::create(&to).map_err(|_| Wrong::NotRead)?;
            if io::copy(&mut (&mut from).take(length), &mut out).map_err(|_| Wrong::NotRead)? != length {
                return Err(Wrong::Broken);
            }
        }
        let theme: Theme = fs::read_to_string(part.join(FILE)).ok().and_then(|text| serde_json::from_str(&text).ok()).ok_or(Wrong::Broken)?;
        let theme = theme.tidy().with_what_is_there(&part);
        if theme.is_empty() {
            return Err(Wrong::Broken);
        }
        // Written anew, so that the folder holds only what was checked.
        write(&part, &theme).map_err(|_| Wrong::NotRead)?;
        fs::rename(&part, &folder).map_err(|_| Wrong::NotRead)
    })();
    match taken {
        Ok(()) => Ok(id),
        Err(wrong) => {
            let _ = fs::remove_dir_all(&part);
            Err(wrong)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mmwallpaper-themes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn only_plain_names_of_known_kinds_are_taken() {
        assert!(is_plain("arrow.cur", &["cur", "ani"]) && is_plain("My PC (2).ICO", &["ico"]));
        for bad in ["", ".cur", "arrow", "arrow.exe", "..\\arrow.cur", "a/b.cur", "C:arrow.cur", "arrow.cur ", " arrow.cur", "arr\now.cur", "arrow.cur.exe"] {
            assert!(!is_plain(bad, &["cur", "ani"]), "{bad:?}");
        }
        assert!(allowed("theme.json") && allowed("preview.jpg") && allowed("wallpaper.mp4") && allowed("scene/scene.mmscene") && allowed("scene/model-1.glb"));
        assert!(!allowed("scene/../theme.json") && !allowed("other/arrow.cur") && !allowed("scene/run.exe") && !allowed("theme.json.bak") && !allowed("scene/a/b.png"));
        assert_eq!(link("https://example.com/a?b=1").as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!((link("file:///C:/x.html"), link("javascript:alert(1)"), link("https://nodots")), (None, None, None));
    }

    #[test]
    fn a_theme_is_made_safe() {
        let written = r##"{"name":"  Night\u0007 sky  ","wallpaper":{"file":"..\\..\\evil.mp4"},"look":{"rain":0.5},"color":"#FF8000","dark":true,"taskbar":"top",
            "icons":{"computer":"pc.ico","bin_full":"win:\\\\far\\share\\x.ico","folder":"f.ico","bin_empty":"win:%SystemRoot%\\System32\\imageres.dll,-55"},
            "pointers":{"Arrow":"arrow.cur","Hand":"hand.exe","Nothing":"x.cur","Wait":"win:"},
            "widgets":{"clock":{"on":true,"x":7.0,"y":0.25},"clock_design":9},"more":"ignored"}"##;
        let theme = serde_json::from_str::<Theme>(written).unwrap().tidy();
        assert_eq!(theme.name, "Night sky");
        assert!(theme.wallpaper.is_none() && theme.look.is_none() && theme.taskbar.is_none());
        assert_eq!((theme.color.as_deref(), theme.dark), (Some("#ff8000"), Some(true)));
        let mut icons: Vec<&str> = theme.icons.keys().map(String::as_str).collect();
        icons.sort();
        assert_eq!(icons, ["bin_empty", "computer"]);
        let mut pointers: Vec<&str> = theme.pointers.keys().map(String::as_str).collect();
        pointers.sort();
        assert_eq!(pointers, ["Arrow", "Wait"]);
        let widgets = theme.widgets.unwrap();
        assert_eq!((widgets.clock.on, widgets.clock.x, widgets.clock_design), (true, 1.0, 0));
        assert!(!Theme { name: "x".into(), dark: Some(false), ..Default::default() }.is_empty() && Theme::default().tidy().is_empty());
        assert_eq!(Theme::default().tidy().name, "Theme");
    }

    #[test]
    fn a_theme_is_packed_and_taken_apart_again() {
        let all = room("pack");
        let (id, folder) = new_folder(&all).unwrap();
        fs::write(folder.join("wallpaper.png"), b"a picture").unwrap();
        fs::write(folder.join("pc.ico"), b"an icon").unwrap();
        fs::write(folder.join(PREVIEW), b"small").unwrap();
        fs::write(folder.join("notes.txt"), b"not for a theme").unwrap();
        let mut theme = Theme { name: "Lake".into(), wallpaper: Some(Wallpaper::File("wallpaper.png".into())), color: Some("#336699".into()), ..Default::default() };
        theme.icons.insert("computer".into(), "pc.ico".into());
        theme.icons.insert("bin_full".into(), "gone.ico".into());
        theme.pointers.insert("Arrow".into(), r"win:%SystemRoot%\cursors\aero_arrow.cur".into());
        write(&folder, &theme).unwrap();
        // What it names but does not hold is left out when it is read.
        let kept = read(&all, &id).unwrap();
        assert_eq!((kept.icons.len(), kept.pointers.len()), (1, 1));

        let packed = all.join("lake.mmtheme");
        pack(&folder, &packed).unwrap();
        let other = room("unpack");
        let new = unpack(&packed, &other).unwrap();
        let back = read(&other, &new).unwrap();
        assert!(back == kept && is_id(&new));
        let mut files: Vec<String> = fs::read_dir(other.join(&new)).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        files.sort();
        assert_eq!(files, ["pc.ico", "preview.jpg", "theme.json", "wallpaper.png"]);
        assert_eq!(fs::read(other.join(&new).join("wallpaper.png")).unwrap(), b"a picture");
        assert_eq!(list(&other).len(), 1);

        // A scene that came with a theme may name only files of its own folder.
        let scene = other.join(&new).join(SCENE);
        fs::create_dir_all(&scene).unwrap();
        fs::write(scene.join("picture-1.jpg"), b"a picture").unwrap();
        for (layers, safe) in [
            (r#"[{"kind":"stars","file":""},{"file":"picture-1.jpg","painted":null}]"#, true),
            (r#"[{"file":"picture-2.jpg"}]"#, false),
            (r#"[{"file":"..\\..\\wallpaper.png"}]"#, false),
            (r#"[{"file":"\\\\far\\share\\x.jpg"}]"#, false),
            (r#"[{"file":"picture-1.jpg","painted":"C:\\x.png"}]"#, false),
        ] {
            fs::write(scene.join("scene.mmscene"), format!(r#"{{"name":"s","layers":{layers}}}"#)).unwrap();
            assert_eq!(scene_is_safe(&scene), safe, "{layers}");
        }
        remove(&other, &new);
        assert!(list(&other).is_empty());
        let _ = fs::remove_dir_all(&all);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn what_is_no_sound_theme_leaves_nothing_behind() {
        let all = room("bad");
        let file = all.join("x.mmtheme");
        let entry = |name: &str, data: &[u8]| {
            let mut bytes = (name.len() as u16).to_le_bytes().to_vec();
            bytes.extend(name.as_bytes());
            bytes.extend((data.len() as u64).to_le_bytes());
            bytes.extend(data);
            bytes
        };
        let theme = br##"{"name":"x","color":"#112233"}"##;
        let cases: Vec<(Vec<u8>, Wrong)> = vec![
            (b"not a theme at all".to_vec(), Wrong::NotATheme),
            ([MAGIC.as_slice(), &entry("theme.json", theme)].concat(), Wrong::Broken),
            ([MAGIC.as_slice(), &entry("theme.json", theme), &entry("..\\..\\run.exe", b"x"), &[0, 0]].concat(), Wrong::Broken),
            ([MAGIC.as_slice(), &entry("theme.json", theme), &entry("scene/../../x.png", b"x"), &[0, 0]].concat(), Wrong::Broken),
            ([MAGIC.as_slice(), &entry("theme.json", theme), &entry("theme.json", theme), &[0, 0]].concat(), Wrong::Broken),
            ([MAGIC.as_slice(), &entry("wallpaper.png", b"only a picture"), &[0, 0]].concat(), Wrong::Broken),
            ([MAGIC.as_slice(), &entry("theme.json", br#"{"name":"sets nothing"}"#), &[0, 0]].concat(), Wrong::Broken),
            // A file that says it is longer than what follows.
            ([MAGIC.as_slice(), &10u16.to_le_bytes(), b"theme.json", &900u64.to_le_bytes(), b"{}"].concat(), Wrong::Broken),
        ];
        let themes = all.join("themes");
        for (bytes, wrong) in cases {
            fs::write(&file, bytes).unwrap();
            assert_eq!(unpack(&file, &themes).err(), Some(wrong));
            assert_eq!(fs::read_dir(&themes).map_or(0, |entries| entries.count()), 0);
        }
        assert_eq!(unpack(&all.join("missing.mmtheme"), &themes).err(), Some(Wrong::NotRead));
        fs::write(&file, [MAGIC.as_slice(), &entry("theme.json", theme), &[0, 0]].concat()).unwrap();
        assert!(unpack(&file, &themes).is_ok());
        let _ = fs::remove_dir_all(&all);
    }
}
