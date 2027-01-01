//! Reads 3D models, from files of the GLB kind.
//!
//! GLB is the one-file form of glTF, the common way to hand a 3D model from one program to another:
//! Blender, Windows' own 3D Viewer and the model sites all save it. Read here are the shapes with
//! their colors and the pictures that lie on them, put where the file's own arrangement puts them.
//! Not read: movement, bones, how shiny or rough a surface is, colors given point by point, and
//! models that were packed with an extra method (Draco, Meshopt).

use std::{collections::HashMap, path::Path};

/// Why a model could not be read, in words for the page.
#[derive(Debug, PartialEq)]
pub enum Wrong {
    NotRead,
    NotAModel,
    Packed,
    TooLarge,
    Empty,
}

impl Wrong {
    pub fn words(&self) -> &'static str {
        match self {
            Wrong::NotRead => "The file can't be read.",
            Wrong::NotAModel => "This is not a 3D model of the GLB kind. Save or export the model as \"glTF Binary (.glb)\".",
            Wrong::Packed => "This model was packed with an extra method (Draco or Meshopt), which MMWallpaper can't open. Export it again without compression.",
            Wrong::TooLarge => "This model is too large: it has more than three million points, or its file is larger than 300 MB.",
            Wrong::Empty => "There is no shape in this model.",
        }
    }
}

/// A run of triangles that share one color and one picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Where its corners start in the model's list of corners, and how many there are.
    pub first: u32,
    pub count: u32,
    /// Red, green, blue and how solid, each from 0 to 1. The picture's colors are multiplied by it.
    pub color: [f32; 4],
    /// Which of the model's pictures lies on it, if any.
    pub picture: Option<usize>,
    /// How its see-through part is meant: 0 as it is, 1 not at all (it is solid whatever its
    /// picture says), 2 cut out: gone where it is less solid than `cutoff`, and solid elsewhere.
    pub mode: u8,
    pub cutoff: f32,
}

/// A file writes a plain color as amounts of light. A screen wants them bent, as pictures have them.
fn shown(light: f32) -> f32 {
    let light = light.clamp(0.0, 1.0);
    if light <= 0.003_130_8 {
        light * 12.92
    } else if light >= 1.0 {
        1.0
    } else {
        (1.055 * light.powf(1.0 / 2.4) - 0.055).min(1.0)
    }
}

pub struct Model {
    /// Eight numbers for each point: where it is (3), which way its surface faces (3), and where it
    /// lies on its picture (2).
    pub points: Vec<f32>,
    /// The triangles: three numbers of points each.
    pub corners: Vec<u32>,
    pub parts: Vec<Part>,
    /// The pictures, as the files they are (PNG or JPEG).
    pub pictures: Vec<Vec<u8>>,
    /// The middle of the model, and how far its farthest point is from there.
    pub middle: [f32; 3],
    pub reach: f32,
}

/// How many numbers a point has.
pub const POINT: usize = 8;
const MOST_POINTS: usize = 3_000_000;

/// A way to move, turn and resize, as sixteen numbers, column by column.
type Placing = [f32; 16];
const AS_IT_IS: Placing = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// First `inner`, then `outer`.
fn both(outer: &Placing, inner: &Placing) -> Placing {
    let mut result = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            result[column * 4 + row] = (0..4).map(|k| outer[k * 4 + row] * inner[column * 4 + k]).sum();
        }
    }
    result
}

fn numbers(value: Option<&serde_json::Value>) -> Option<Vec<f32>> {
    value?.as_array()?.iter().map(|one| one.as_f64().map(|one| one as f32)).collect()
}

/// The placing that a part of the file's arrangement asks for: given whole, or as a move, a turn and a size.
fn placing_of(node: &serde_json::Value) -> Placing {
    if let Some(given) = numbers(node.get("matrix")).filter(|given| given.len() == 16) {
        return given.try_into().unwrap_or(AS_IT_IS);
    }
    let moved = numbers(node.get("translation")).filter(|v| v.len() == 3).unwrap_or(vec![0.0; 3]);
    let sized = numbers(node.get("scale")).filter(|v| v.len() == 3).unwrap_or(vec![1.0; 3]);
    // The turn is written as four numbers (a quaternion).
    let (x, y, z, w) = numbers(node.get("rotation")).filter(|v| v.len() == 4).map_or((0.0, 0.0, 0.0, 1.0), |v| (v[0], v[1], v[2], v[3]));
    let turned = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
        [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let mut placing = AS_IT_IS;
    for column in 0..3 {
        for row in 0..3 {
            placing[column * 4 + row] = turned[column][row] * sized[column];
        }
        placing[12 + column] = moved[column];
    }
    placing
}

/// What the file holds, for reading its lists of numbers.
struct Holds<'a> {
    about: &'a serde_json::Value,
    data: &'a [u8],
}

impl Holds<'_> {
    /// The bytes of one of the file's lists, with how far apart its entries are, how many there are,
    /// the kind of number, and whether whole numbers stand for parts of one.
    fn list(&self, number: u64, width: usize) -> Option<(&[u8], usize, usize, u64, bool)> {
        let list = self.about.get("accessors")?.get(number as usize)?;
        let count = list.get("count")?.as_u64()? as usize;
        let kind = list.get("componentType")?.as_u64()?;
        let each = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return None,
        };
        let view = self.about.get("bufferViews")?.get(list.get("bufferView")?.as_u64()? as usize)?;
        // Only what is inside the file itself is read.
        if view.get("buffer").and_then(|buffer| buffer.as_u64()).unwrap_or(0) != 0 {
            return None;
        }
        let start = view.get("byteOffset").and_then(|at| at.as_u64()).unwrap_or(0) as usize + list.get("byteOffset").and_then(|at| at.as_u64()).unwrap_or(0) as usize;
        let apart = view.get("byteStride").and_then(|apart| apart.as_u64()).map_or(each * width, |apart| apart as usize).max(each * width);
        let end = start.checked_add(apart.checked_mul(count.saturating_sub(1))?)?.checked_add(each * width)?;
        let bytes = self.data.get(start..end)?;
        Some((bytes, apart, count, kind, list.get("normalized").and_then(|n| n.as_bool()).unwrap_or(false)))
    }

    /// A list of numbers with `width` of them for each entry: places, facings, or places on a picture.
    fn parts_of_one(&self, number: u64, width: usize) -> Option<Vec<f32>> {
        let (bytes, apart, count, kind, parts) = self.list(number, width)?;
        let mut all = Vec::with_capacity(count * width);
        for entry in 0..count {
            for at in 0..width {
                let here = entry * apart;
                all.push(match kind {
                    5126 => f32::from_le_bytes(bytes[here + at * 4..here + at * 4 + 4].try_into().ok()?),
                    5121 if parts => bytes[here + at] as f32 / 255.0,
                    5123 if parts => u16::from_le_bytes([bytes[here + at * 2], bytes[here + at * 2 + 1]]) as f32 / 65535.0,
                    5121 => bytes[here + at] as f32,
                    5123 => u16::from_le_bytes([bytes[here + at * 2], bytes[here + at * 2 + 1]]) as f32,
                    _ => return None,
                });
            }
        }
        Some(all)
    }

    /// A list of whole numbers: the corners of the triangles.
    fn whole(&self, number: u64) -> Option<Vec<u32>> {
        let (bytes, apart, count, kind, _) = self.list(number, 1)?;
        (0..count)
            .map(|entry| {
                let here = entry * apart;
                match kind {
                    5121 => Some(bytes[here] as u32),
                    5123 => Some(u16::from_le_bytes([bytes[here], bytes[here + 1]]) as u32),
                    5125 => Some(u32::from_le_bytes(bytes[here..here + 4].try_into().ok()?)),
                    _ => None,
                }
            })
            .collect()
    }

    /// The bytes of one of the file's pictures, if it is kept inside the file.
    fn picture(&self, number: u64) -> Option<&[u8]> {
        let view = self.about.get("bufferViews")?.get(self.about.get("images")?.get(number as usize)?.get("bufferView")?.as_u64()? as usize)?;
        let start = view.get("byteOffset").and_then(|at| at.as_u64()).unwrap_or(0) as usize;
        self.data.get(start..start.checked_add(view.get("byteLength")?.as_u64()? as usize)?)
    }
}

pub fn read(file: &Path) -> Result<Model, Wrong> {
    // Nothing of more than 300 MB is taken into memory.
    if std::fs::metadata(file).map_err(|_| Wrong::NotRead)?.len() > 300 * 1024 * 1024 {
        return Err(Wrong::TooLarge);
    }
    from_bytes(&std::fs::read(file).map_err(|_| Wrong::NotRead)?)
}

pub fn from_bytes(bytes: &[u8]) -> Result<Model, Wrong> {
    let number = |at: usize| bytes.get(at..at + 4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize);
    // The file starts with "glTF", its version, and its length. Then come its parts: first the text
    // that says what is in it, then the numbers themselves.
    if bytes.get(..4) != Some(b"glTF".as_slice()) || number(4) != Some(2) {
        return Err(Wrong::NotAModel);
    }
    let text_length = number(12).ok_or(Wrong::NotAModel)?;
    let text = bytes.get(20..20 + text_length).filter(|_| bytes.get(16..20) == Some(b"JSON".as_slice())).ok_or(Wrong::NotAModel)?;
    let about: serde_json::Value = serde_json::from_slice(text).map_err(|_| Wrong::NotAModel)?;
    let after = 20 + text_length;
    let data = match number(after) {
        Some(length) if bytes.get(after + 4..after + 8) == Some(b"BIN\0".as_slice()) => bytes.get(after + 8..after + 8 + length).ok_or(Wrong::NotAModel)?,
        _ => &[],
    };
    let needs = |method: &str| about.get("extensionsRequired").and_then(|list| list.as_array()).is_some_and(|list| list.iter().any(|one| one.as_str() == Some(method)));
    if needs("KHR_draco_mesh_compression") || needs("EXT_meshopt_compression") {
        return Err(Wrong::Packed);
    }
    let holds = Holds { about: &about, data };

    let mut model = Model { points: Vec::new(), corners: Vec::new(), parts: Vec::new(), pictures: Vec::new(), middle: [0.0; 3], reach: 0.0 };
    // Which of the file's pictures is which of the model's.
    let mut pictures: HashMap<u64, usize> = HashMap::new();
    let nodes = about.get("nodes").and_then(|nodes| nodes.as_array()).cloned().unwrap_or_default();
    let scene = about.get("scene").and_then(|scene| scene.as_u64()).unwrap_or(0) as usize;
    let roots: Vec<u64> = about.get("scenes").and_then(|scenes| scenes.get(scene)).and_then(|scene| scene.get("nodes")).and_then(|roots| roots.as_array()).map_or_else(
        // A file without an arrangement: everything in it, as it is.
        || (0..nodes.len() as u64).collect(),
        |roots| roots.iter().filter_map(|root| root.as_u64()).collect(),
    );
    // Each part of the arrangement with the placing of all that it hangs on. Never deeper than a
    // file could honestly need, so that one that points back at itself can't go on for ever.
    let mut waiting: Vec<(u64, Placing, u32)> = roots.into_iter().map(|root| (root, AS_IT_IS, 0)).collect();
    while let Some((number, above, depth)) = waiting.pop() {
        let Some(node) = nodes.get(number as usize) else { continue };
        let placing = both(&above, &placing_of(node));
        if depth < 64 {
            for child in node.get("children").and_then(|children| children.as_array()).into_iter().flatten().filter_map(|child| child.as_u64()) {
                waiting.push((child, placing, depth + 1));
            }
        }
        let Some(shapes) = node.get("mesh").and_then(|mesh| about.get("meshes")?.get(mesh.as_u64()? as usize)?.get("primitives")?.as_array()) else { continue };
        for shape in shapes {
            // Only triangles. Lines and single points are left out.
            if shape.get("mode").and_then(|mode| mode.as_u64()).unwrap_or(4) != 4 {
                continue;
            }
            let lists = shape.get("attributes");
            let list = |name: &str| lists.and_then(|lists| lists.get(name)).and_then(|number| number.as_u64());
            let Some(places) = list("POSITION").and_then(|number| holds.parts_of_one(number, 3)) else { continue };
            let count = places.len() / 3;
            if count == 0 {
                continue;
            }
            let base = model.points.len() / POINT;
            if base + count > MOST_POINTS {
                return Err(Wrong::TooLarge);
            }
            let corners = match shape.get("indices").and_then(|number| number.as_u64()) {
                Some(number) => holds.whole(number).unwrap_or_default().into_iter().filter(|corner| (*corner as usize) < count).collect(),
                None => (0..count as u32).collect::<Vec<u32>>(),
            };
            let corners = &corners[..corners.len() / 3 * 3];
            let facings = list("NORMAL").and_then(|number| holds.parts_of_one(number, 3)).filter(|all| all.len() == count * 3).unwrap_or_else(|| facings_of(&places, corners));
            let on_picture = list("TEXCOORD_0").and_then(|number| holds.parts_of_one(number, 2)).filter(|all| all.len() == count * 2);
            // Facings are turned by another rule than places when a shape is stretched more one way than another.
            let m = |column: usize, row: usize| placing[column * 4 + row];
            let for_facings = [
                [m(1, 1) * m(2, 2) - m(2, 1) * m(1, 2), m(2, 1) * m(0, 2) - m(0, 1) * m(2, 2), m(0, 1) * m(1, 2) - m(1, 1) * m(0, 2)],
                [m(2, 0) * m(1, 2) - m(1, 0) * m(2, 2), m(0, 0) * m(2, 2) - m(2, 0) * m(0, 2), m(1, 0) * m(0, 2) - m(0, 0) * m(1, 2)],
                [m(1, 0) * m(2, 1) - m(2, 0) * m(1, 1), m(2, 0) * m(0, 1) - m(0, 0) * m(2, 1), m(0, 0) * m(1, 1) - m(1, 0) * m(0, 1)],
            ];
            for at in 0..count {
                let (x, y, z) = (places[at * 3], places[at * 3 + 1], places[at * 3 + 2]);
                for row in 0..3 {
                    model.points.push(m(0, row) * x + m(1, row) * y + m(2, row) * z + m(3, row));
                }
                let (a, b, c) = (facings[at * 3], facings[at * 3 + 1], facings[at * 3 + 2]);
                let faced: Vec<f32> = (0..3).map(|row| for_facings[row][0] * a + for_facings[row][1] * b + for_facings[row][2] * c).collect();
                let long = (faced[0] * faced[0] + faced[1] * faced[1] + faced[2] * faced[2]).sqrt();
                model.points.extend(faced.iter().map(|one| if long > 0.0 { one / long } else { 0.0 }));
                model.points.extend(on_picture.as_ref().map_or([0.0, 0.0], |all| [all[at * 2], all[at * 2 + 1]]));
            }
            let first = model.corners.len() as u32;
            model.corners.extend(corners.iter().map(|corner| corner + base as u32));
            // Its color, and the picture that lies on it.
            let material = shape.get("material").and_then(|number| about.get("materials")?.get(number.as_u64()? as usize));
            // Said in today's way, or in the older one that some sites still hand out.
            let look = material.and_then(|material| material.get("pbrMetallicRoughness"));
            let older = material.and_then(|material| material.get("extensions")?.get("KHR_materials_pbrSpecularGlossiness"));
            let color = look.and_then(|look| numbers(look.get("baseColorFactor"))).or_else(|| older.and_then(|older| numbers(older.get("diffuseFactor"))));
            let color = color.filter(|color| color.len() == 4).map_or([1.0; 4], |color| [shown(color[0]), shown(color[1]), shown(color[2]), color[3].clamp(0.0, 1.0)]);
            let (mode, cutoff) = match material.and_then(|material| material.get("alphaMode")?.as_str()) {
                Some("BLEND") => (0, 0.0),
                Some("MASK") => (2, material.and_then(|material| material.get("alphaCutoff")?.as_f64()).map_or(0.5, |cutoff| cutoff as f32)),
                _ => (1, 0.0),
            };
            let picture = look
                .and_then(|look| look.get("baseColorTexture")?.get("index")?.as_u64())
                .or_else(|| older.and_then(|older| older.get("diffuseTexture")?.get("index")?.as_u64()))
                .and_then(|texture| {
                    // The picture, as a PNG or JPEG, or as a WebP where the file has only that.
                    let texture = about.get("textures")?.get(texture as usize)?;
                    texture.get("source").and_then(|image| image.as_u64()).or_else(|| texture.get("extensions")?.get("EXT_texture_webp")?.get("source")?.as_u64())
                })
                .and_then(|image| {
                    if let Some(known) = pictures.get(&image) {
                        return Some(*known);
                    }
                    let bytes = holds.picture(image)?.to_vec();
                    model.pictures.push(bytes);
                    pictures.insert(image, model.pictures.len() - 1);
                    Some(model.pictures.len() - 1)
                });
            model.parts.push(Part { first, count: corners.len() as u32, color, picture, mode, cutoff });
        }
    }
    // Parts that let what is behind them show, such as glass, come last: they are drawn over the others.
    model.parts.sort_by_key(|part| part.mode == 0);
    if model.corners.is_empty() {
        return Err(Wrong::Empty);
    }

    // The middle of the box around all points, and the farthest point from there.
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for point in model.points.chunks_exact(POINT) {
        for axis in 0..3 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    model.middle = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0, (low[2] + high[2]) / 2.0];
    let far = |point: &[f32]| (0..3).map(|axis| (point[axis] - model.middle[axis]).powi(2)).sum::<f32>();
    model.reach = model.points.chunks_exact(POINT).map(far).fold(0.0, f32::max).sqrt();
    if !(model.reach.is_finite() && model.reach > 0.0) {
        return Err(Wrong::Empty);
    }
    Ok(model)
}

/// The facing of each point of a shape that does not say it: the way its triangles face, evened out.
fn facings_of(places: &[f32], corners: &[u32]) -> Vec<f32> {
    let mut facings = vec![0.0f32; places.len()];
    let at = |corner: u32| {
        let at = corner as usize * 3;
        [places[at], places[at + 1], places[at + 2]]
    };
    for triangle in corners.chunks_exact(3) {
        let (a, b, c) = (at(triangle[0]), at(triangle[1]), at(triangle[2]));
        let (one, two) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let faces = [one[1] * two[2] - one[2] * two[1], one[2] * two[0] - one[0] * two[2], one[0] * two[1] - one[1] * two[0]];
        for corner in triangle {
            for axis in 0..3 {
                facings[*corner as usize * 3 + axis] += faces[axis];
            }
        }
    }
    facings
}

impl Model {
    /// The model as one row of bytes for the editor's preview: the length of a note, the note itself
    /// (as JSON), then the points, the corners and the pictures. The note says where each of them is.
    pub fn packed(&self) -> Vec<u8> {
        let mut pictures = Vec::new();
        let mut at = self.points.len() * 4 + self.corners.len() * 4;
        for picture in &self.pictures {
            let kind = if picture.starts_with(b"\x89PNG") { "image/png" } else if picture.starts_with(b"RIFF") { "image/webp" } else { "image/jpeg" };
            pictures.push(serde_json::json!({ "at": at, "length": picture.len(), "kind": kind }));
            at += picture.len();
        }
        let parts: Vec<serde_json::Value> = self.parts.iter().map(|part| serde_json::json!({ "first": part.first, "count": part.count, "color": part.color, "picture": part.picture, "mode": part.mode, "cutoff": part.cutoff })).collect();
        let mut note = serde_json::json!({ "points": self.points.len() / POINT, "corners": self.corners.len(), "parts": parts, "pictures": pictures, "middle": self.middle, "reach": self.reach }).to_string().into_bytes();
        // The numbers start at a place that can be divided by four, as the page's own reading wants it.
        while (4 + note.len()) % 4 != 0 {
            note.push(b' ');
        }
        let mut all = Vec::with_capacity(4 + note.len() + at);
        all.extend((note.len() as u32).to_le_bytes());
        all.extend(note);
        all.extend(self.points.iter().flat_map(|one| one.to_le_bytes()));
        all.extend(self.corners.iter().flat_map(|one| one.to_le_bytes()));
        for picture in &self.pictures {
            all.extend(picture);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of the GLB kind with this text and these numbers.
    fn glb(about: &str, data: &[u8]) -> Vec<u8> {
        let mut text = about.as_bytes().to_vec();
        while text.len() % 4 != 0 {
            text.push(b' ');
        }
        let mut all = Vec::new();
        all.extend(b"glTF");
        all.extend(2u32.to_le_bytes());
        all.extend((12 + 8 + text.len() as u32 + 8 + data.len() as u32).to_le_bytes());
        all.extend((text.len() as u32).to_le_bytes());
        all.extend(b"JSON");
        all.extend(text);
        all.extend((data.len() as u32).to_le_bytes());
        all.extend(b"BIN\0");
        all.extend(data);
        all
    }

    #[test]
    fn a_small_model_is_read() {
        // One triangle in the ground, moved two to the right and made twice as large, in red.
        let mut data = Vec::new();
        for number in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0] {
            data.extend(number.to_le_bytes());
        }
        for corner in [0u16, 1, 2] {
            data.extend(corner.to_le_bytes());
        }
        let about = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"children":[1],"translation":[2,0,0]},{"mesh":0,"scale":[2,2,2]}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0}]}],
            "materials":[{"alphaMode":"MASK","pbrMetallicRoughness":{"baseColorFactor":[1,0,0.5,1]}}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],
            "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],
            "buffers":[{"byteLength":42}]}"#;
        let model = from_bytes(&glb(about, &data)).unwrap();
        assert_eq!(model.corners, [0, 1, 2]);
        // Its color is written as amounts of light: half of the light is shown as about three quarters.
        // It is cut out, and the file does not say where, so that is at one half.
        assert_eq!(model.parts.len(), 1);
        let part = &model.parts[0];
        assert_eq!((part.first, part.count, part.picture, part.mode, part.cutoff), (0, 3, None, 2, 0.5));
        assert_eq!((part.color[0], part.color[1], part.color[3]), (1.0, 0.0, 1.0));
        assert!((part.color[2] - 0.7354).abs() < 0.001);
        let places: Vec<&[f32]> = model.points.chunks_exact(POINT).map(|point| &point[..3]).collect();
        assert_eq!(places, [[2.0, 0.0, 0.0], [4.0, 0.0, 0.0], [2.0, 0.0, -2.0]]);
        // It lies flat, and it says no facing: the one worked out points straight up.
        assert_eq!(&model.points[3..6], [0.0, 1.0, 0.0]);
        assert_eq!(model.middle, [3.0, 0.0, -1.0]);
        assert!((model.reach - 2.0f32.sqrt()).abs() < 1e-5);

        let packed = model.packed();
        let note_length = u32::from_le_bytes(packed[..4].try_into().unwrap()) as usize;
        let note: serde_json::Value = serde_json::from_slice(&packed[4..4 + note_length]).unwrap();
        assert_eq!((note["points"].as_u64(), note["corners"].as_u64()), (Some(3), Some(3)));
        assert_eq!(packed.len(), 4 + note_length + 3 * POINT * 4 + 3 * 4);
        assert_eq!((4 + note_length) % 4, 0);
    }

    #[test]
    fn what_is_no_model_is_not_read() {
        assert_eq!(from_bytes(b"not a model at all").err(), Some(Wrong::NotAModel));
        assert_eq!(from_bytes(&glb(r#"{"asset":{"version":"2.0"}}"#, &[])).err(), Some(Wrong::Empty));
        assert_eq!(from_bytes(&glb(r#"{"extensionsRequired":["KHR_draco_mesh_compression"]}"#, &[])).err(), Some(Wrong::Packed));
        // A list that claims more numbers than the file has.
        let short = r#"{"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":900,"type":"VEC3"}],"bufferViews":[{"buffer":0,"byteLength":12}]}"#;
        assert_eq!(from_bytes(&glb(short, &[0; 12])).err(), Some(Wrong::Empty));
        // A part of the arrangement that hangs on itself.
        let round = r#"{"scenes":[{"nodes":[0]}],"nodes":[{"children":[0]}]}"#;
        assert_eq!(from_bytes(&glb(round, &[])).err(), Some(Wrong::Empty));
    }

    /// Not a check: reads the model in `MMW_MODEL` and says what is in it. Run it with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn says_what_is_in_a_model() {
        let model = read(Path::new(&std::env::var("MMW_MODEL").expect("MMW_MODEL"))).unwrap();
        println!("points {}, triangles {}, pictures {:?}, middle {:?}, reach {}", model.points.len() / POINT, model.corners.len() / 3, model.pictures.iter().map(|p| p.len()).collect::<Vec<_>>(), model.middle, model.reach);
        for part in &model.parts {
            println!("  part: {} corners from {}, color {:?}, picture {:?}, mode {}", part.count, part.first, part.color, part.picture, part.mode);
        }
    }
}
