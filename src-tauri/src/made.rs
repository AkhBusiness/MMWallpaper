//! Scenes made in the editor.
//!
//! A scene has a folder of its own in the app's data, with its file (`scene.mmscene`), a copy of each
//! of its pictures, and what was painted on them. So a scene stays whole when the pictures it was made
//! from are moved or deleted.

use crate::scene::Look;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

/// The kind of a scene's file.
pub const KIND: &str = "mmscene";
/// The name of that file in the scene's folder.
const FILE: &str = "scene.mmscene";

/// What the graphics card can draw by itself, without a picture: particles, and whole backgrounds.
/// The numbers are the ones its drawing program knows them by. A picture is 0.
pub const KINDS: [(&str, f32); 6] = [("sparks", 1.0), ("smoke", 2.0), ("aurora", 3.0), ("stars", 4.0), ("dots", 5.0), (MODEL, 6.0)];

/// The kind of a layer that is a 3D model. Unlike the other kinds it has a file: the model.
pub const MODEL: &str = "model";

/// One layer of a scene: a picture, or something drawn by itself. The first layer is at the bottom.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    pub name: String,
    /// Empty for a picture, or one of `KINDS`. Such a layer has no file.
    pub kind: String,
    /// How much there is of what is drawn by itself, from 0 to 1.
    pub amount: f32,
    /// Its height for a width of 1, when there is no picture to take that from.
    pub shape: f32,
    /// Rules that move the layer: small formulas (see `rule.rs`) for how far it goes to the right, in
    /// widths of the scene, and down, in its heights, and for how much it grows: 1 is twice its size.
    pub move_x: String,
    pub move_y: String,
    pub grow: String,
    /// For a 3D model. How fast it turns by itself, from 0 (not at all) to 1; which side faces the
    /// camera, in degrees from -180 to 180; how far the camera looks from above (1) or from below
    /// (-1); and from which side the light comes, from the left (-1) to the right (1).
    pub turns: f32,
    pub angle: f32,
    pub above: f32,
    pub light: f32,
    /// The picture's file: its name in the scene's folder. From the page it may come as the full path
    /// of a picture that is not in the folder yet.
    pub file: String,
    /// Where the layer's middle is in the scene, from 0 to 1 each way.
    pub x: f32,
    pub y: f32,
    /// How wide it is: 1 is as wide as the scene. Its height follows from the picture's shape.
    pub wide: f32,
    /// From 0 (not seen at all) to 1 (solid).
    pub opacity: f32,
    pub hidden: bool,
    /// The layer's own waves, from 0 to 1, and colors, as in `Look`.
    pub waves: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub color: f32,
    pub hue: f32,
    /// The file of what was painted: where the waves move. Without it they move everywhere.
    pub painted: Option<String>,
}

impl Default for Layer {
    fn default() -> Self {
        Self { name: String::new(), kind: String::new(), amount: 0.5, shape: 1.0, move_x: String::new(), move_y: String::new(), grow: String::new(), turns: 0.0, angle: 0.0, above: 0.0, light: 0.0, file: String::new(), x: 0.5, y: 0.5, wide: 1.0, opacity: 1.0, hidden: false, waves: 0.0, brightness: 0.0, contrast: 0.0, color: 0.0, hue: 0.0, painted: None }
    }
}

impl Layer {
    /// The same layer with every number inside its limits.
    fn tidy(mut self) -> Self {
        let within = |value: f32, low: f32, high: f32, or: f32| if value.is_finite() { value.clamp(low, high) } else { or };
        self.x = within(self.x, -1.0, 2.0, 0.5);
        self.y = within(self.y, -1.0, 2.0, 0.5);
        self.wide = within(self.wide, 0.02, 4.0, 1.0);
        self.opacity = within(self.opacity, 0.0, 1.0, 1.0);
        self.waves = within(self.waves, 0.0, 1.0, 0.0);
        self.brightness = within(self.brightness, -1.0, 1.0, 0.0);
        self.contrast = within(self.contrast, -1.0, 1.0, 0.0);
        self.color = within(self.color, -1.0, 1.0, 0.0);
        self.hue = within(self.hue, -180.0, 180.0, 0.0);
        self.amount = within(self.amount, 0.0, 1.0, 0.5);
        self.turns = within(self.turns, 0.0, 1.0, 0.0);
        self.angle = within(self.angle, -180.0, 180.0, 0.0);
        self.above = within(self.above, -1.0, 1.0, 0.0);
        self.light = within(self.light, -1.0, 1.0, 0.0);
        self.shape = within(self.shape, 0.05, 20.0, 1.0);
        if self.number().is_none() {
            self.kind.clear();
        }
        for rule in [&mut self.move_x, &mut self.move_y, &mut self.grow] {
            if rule.len() > 200 {
                rule.clear();
            }
        }
        self
    }

    /// The number of what is drawn by itself, 0 for a picture, and nothing for a kind that is not known.
    pub fn number(&self) -> Option<f32> {
        if self.kind.is_empty() {
            return Some(0.0);
        }
        KINDS.iter().find(|(kind, _)| *kind == self.kind).map(|(_, number)| *number)
    }
}

/// A scene as it is written in its file.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    pub name: String,
    /// The scene's width and height, which are those of its first picture.
    pub size: (u32, u32),
    /// What lies over the whole scene: light, rain, snow, 3D, and what it follows.
    pub look: Look,
    pub layers: Vec<Layer>,
}

pub fn is_scene(file: &Path) -> bool {
    file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case(KIND))
}

/// Reads a scene's file.
pub fn read(file: &Path) -> Option<Made> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// The scene's name. Asked for often, so it is only read again when the file has changed.
pub fn name(file: &Path) -> String {
    static KNOWN: Mutex<Option<HashMap<PathBuf, (SystemTime, String)>>> = Mutex::new(None);
    let changed = fs::metadata(file).and_then(|about| about.modified()).unwrap_or(UNIX_EPOCH);
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_with(HashMap::new);
    if let Some((when, name)) = known.get(file) {
        if *when == changed {
            return name.clone();
        }
    }
    let name = read(file).map(|made| made.name).filter(|name| !name.trim().is_empty()).unwrap_or_else(|| "Scene".into());
    known.insert(file.to_path_buf(), (changed, name.clone()));
    name
}

/// The name of a scene's folder, which tells the scenes apart.
pub fn id_of(file: &Path) -> Option<String> {
    Some(file.parent()?.file_name()?.to_string_lossy().into_owned())
}

/// A name that is only a file's name, without any folder in it.
fn plain(name: &str) -> Option<String> {
    let only = Path::new(name).file_name()?.to_string_lossy().into_owned();
    (only == name && !only.is_empty()).then_some(only)
}

/// A name in the folder that no file has yet and that is not in `taken`: "picture-1.jpg", "picture-2.jpg", ...
fn free(folder: &Path, start: &str, kind: &str, taken: &[String]) -> String {
    (1..).map(|number| format!("{start}-{number}.{kind}")).find(|name| !taken.contains(name) && !folder.join(name).exists()).unwrap_or_default()
}

/// Writes a scene into its folder inside `all`, and gives back its file. `id` is the folder of a scene
/// that is saved again, or nothing for a new one. Pictures that are not in the folder yet are copied
/// into it. `painted` has what was painted on a layer, as a PNG, by the layer's number.
pub fn write(all: &Path, id: Option<&str>, mut made: Made, painted: &HashMap<usize, Vec<u8>>) -> io::Result<PathBuf> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_string());
    let id = match id {
        Some(id) => plain(id).ok_or_else(|| bad("id"))?,
        None => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_millis()).unwrap_or(0);
            format!("scene-{now:x}")
        }
    };
    if made.layers.is_empty() {
        return Err(bad("no layers"));
    }
    let folder = all.join(&id);
    fs::create_dir_all(&folder)?;

    let mut used: Vec<String> = vec![FILE.to_string()];
    for (number, layer) in made.layers.iter_mut().enumerate() {
        *layer = layer.clone().tidy();
        if !layer.kind.is_empty() && layer.kind != MODEL {
            // Drawn by itself: no picture, and nothing to paint on.
            layer.file.clear();
            layer.painted = None;
            continue;
        }
        // The picture or the model: already in the folder, or copied into it now.
        let from = PathBuf::from(&layer.file);
        let name = match plain(&layer.file) {
            Some(name) => name,
            None if from.parent() == Some(folder.as_path()) => from.file_name().ok_or_else(|| bad("picture"))?.to_string_lossy().into_owned(),
            None => {
                let kind = from.extension().map(|kind| kind.to_string_lossy().to_lowercase()).unwrap_or_else(|| "jpg".into());
                if layer.kind == MODEL && kind != "glb" {
                    return Err(bad("model"));
                }
                let name = free(&folder, if layer.kind == MODEL { "model" } else { "picture" }, &kind, &used);
                fs::copy(&from, folder.join(&name))?;
                name
            }
        };
        if !folder.join(&name).is_file() {
            return Err(io::Error::new(io::ErrorKind::NotFound, name));
        }
        layer.file = name.clone();
        used.push(name);

        if layer.kind == MODEL {
            // Nothing is painted on a model.
            layer.painted = None;
            continue;
        }
        // What was painted on it: kept as it is, written anew, or none.
        let before = layer.painted.as_deref().and_then(|old| Path::new(old).file_name()).map(|old| old.to_string_lossy().into_owned());
        layer.painted = match (painted.get(&number), before) {
            (Some(new), before) => {
                let name = before.unwrap_or_else(|| free(&folder, "painted", "png", &used));
                fs::write(folder.join(&name), new)?;
                Some(name)
            }
            (None, Some(before)) if folder.join(&before).is_file() => Some(before),
            _ => None,
        };
        used.extend(layer.painted.clone());
    }

    let file = folder.join(FILE);
    let new = folder.join("scene.new");
    fs::write(&new, serde_json::to_string_pretty(&made).map_err(|_| bad("scene"))?)?;
    fs::rename(&new, &file)?;
    // What no layer uses any more goes away.
    for entry in fs::read_dir(&folder)?.flatten() {
        if !used.contains(&entry.file_name().to_string_lossy().into_owned()) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(file)
}

/// Deletes a scene with its folder. Only a folder that holds a scene's file is touched.
pub fn delete(file: &Path) {
    if let Some(folder) = file.parent().filter(|_| is_scene(file) && file.is_file()) {
        let _ = fs::remove_dir_all(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_is_written_and_read_back() {
        let all = std::env::temp_dir().join(format!("mmwallpaper-made-{}", std::process::id()));
        let _ = fs::remove_dir_all(&all);
        fs::create_dir_all(&all).unwrap();
        let outside = all.join("photo.JPG");
        fs::write(&outside, b"picture").unwrap();

        let layer = Layer { name: "Sea".into(), file: outside.to_string_lossy().into_owned(), waves: 0.5, ..Default::default() };
        let stars = Layer { name: "Stars".into(), kind: "stars".into(), file: "C:\\not\\there.jpg".into(), ..Default::default() };
        let made = Made { name: "My scene".into(), size: (1920, 1080), look: Look::default(), layers: vec![layer.clone(), Layer { wide: 99.0, ..layer }, stars, Layer { kind: "wind".into(), ..Default::default() }] };
        assert!(write(&all.join("other"), None, made.clone(), &HashMap::new()).is_err(), "a kind that is not known counts as a picture, and that one has no file");
        let made = Made { layers: made.layers[..3].to_vec(), ..made };
        let file = write(&all, None, made, &HashMap::from([(0, b"paint".to_vec())])).unwrap();
        let read_back = read(&file).unwrap();
        assert_eq!(read_back.name, "My scene");
        assert_eq!(read_back.layers[0].file, "picture-1.jpg");
        assert_eq!(read_back.layers[1].file, "picture-2.jpg");
        assert_eq!(read_back.layers[0].painted.as_deref(), Some("painted-1.png"));
        assert_eq!(read_back.layers[1].wide, 4.0);
        assert_eq!((read_back.layers[2].kind.as_str(), read_back.layers[2].file.as_str(), read_back.layers[2].number()), ("stars", "", Some(4.0)));
        assert_eq!(name(&file), "My scene");

        // Saved again with one layer less: its picture goes away, and what was painted stays.
        let id = id_of(&file).unwrap();
        let mut again = read_back.clone();
        again.layers.truncate(1);
        let file = write(&all, Some(&id), again, &HashMap::new()).unwrap();
        let folder = file.parent().unwrap();
        assert!(folder.join("picture-1.jpg").is_file() && !folder.join("picture-2.jpg").exists());
        assert_eq!(read(&file).unwrap().layers[0].painted.as_deref(), Some("painted-1.png"));
        assert!(write(&all, Some("..\\elsewhere"), read_back, &HashMap::new()).is_err());

        delete(&file);
        assert!(!folder.exists());
        let _ = fs::remove_dir_all(&all);
    }
}
