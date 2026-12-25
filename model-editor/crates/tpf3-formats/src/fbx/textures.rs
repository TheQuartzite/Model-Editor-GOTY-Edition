//! Which TPF3 textures an imported material gets: found by the official editor's
//! file name rules, taken from what the `.fbx` itself says, or made from the plain
//! colours in it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::{imageops, Rgba, RgbaImage};

use super::names;
use super::read::{Material, Texture};
use crate::material::{self, Catalog, Group, TypeInfo};
use crate::texture;
use crate::workspace::find_ignoring_case;

/// A picture to start from.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    File(PathBuf),
    /// Packed inside the `.fbx`: its file name and contents.
    Packed(String, Arc<Vec<u8>>),
}

impl Picture {
    pub fn name(&self) -> String {
        match self {
            Picture::File(p) => p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Picture::Packed(n, _) => n.clone(),
        }
    }

    fn extension(&self) -> String {
        let n = self.name();
        n.rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default()
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        match self {
            Picture::File(p) => {
                std::fs::read(p).map_err(|e| format!("can't read {}: {e}", p.display()))
            }
            Picture::Packed(_, b) => Ok(b.to_vec()),
        }
    }

    fn load(&self) -> Result<RgbaImage, String> {
        let bytes = self.bytes()?;
        let named = |e: String| format!("{}: {e}", self.name());
        let own = match self.extension().as_str() {
            "dds" => Some(texture::decode_dds(&bytes).map_err(named)?),
            "tga" => Some(texture::decode_tga(&bytes).map_err(named)?),
            _ => None,
        };
        if let Some(t) = own {
            return RgbaImage::from_raw(t.width, t.height, t.pixels)
                .ok_or_else(|| named("it's cut short".into()));
        }
        image::load_from_memory(&bytes)
            .map(|i| i.to_rgba8())
            .map_err(|e| named(e.to_string()))
    }
}

/// How a texture of the material is made.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// This picture as it is.
    Picture(Picture),
    /// Colour from one picture (or plain), see-through from another (or even).
    ColourAlpha {
        colour: Option<Picture>,
        plain: [u8; 3],
        alpha: Option<Picture>,
        even: u8,
    },
    /// Metal and gloss from separate pictures (or even), without shading. The
    /// second picture holds roughness, which is gloss the other way round.
    MetalGloss {
        metal: Option<Picture>,
        even_metal: u8,
        rough: Option<Picture>,
        even_gloss: u8,
    },
}

impl Source {
    /// In a few words, for the window.
    pub fn describe(&self) -> String {
        let name = |p: &Option<Picture>| p.as_ref().map(Picture::name);
        match self {
            Source::Picture(p) => p.name(),
            Source::ColourAlpha {
                colour,
                alpha,
                plain: [r, g, b],
                ..
            } => match (name(colour), name(alpha)) {
                (Some(c), Some(a)) if c != a => format!("{c} + {a}"),
                (Some(c), _) => c,
                (None, Some(a)) => format!("#{r:02x}{g:02x}{b:02x} + {a}"),
                (None, None) => format!("plain #{r:02x}{g:02x}{b:02x}"),
            },
            Source::MetalGloss { metal, rough, .. } => match (name(metal), name(rough)) {
                (Some(m), Some(r)) if m != r => format!("{m} + {r}"),
                (Some(n), _) | (None, Some(n)) => n,
                (None, None) => "plain".into(),
            },
        }
    }

    /// Nothing in it comes from a picture.
    pub fn is_plain(&self) -> bool {
        matches!(
            self,
            Source::ColourAlpha {
                colour: None,
                alpha: None,
                ..
            } | Source::MetalGloss {
                metal: None,
                rough: None,
                ..
            }
        )
    }
}

/// What was found for a material.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// A source for each map there's something for. The colour is under both
    /// `map_albedo` and `map_albedo_opacity`.
    pub maps: BTreeMap<String, Source>,
    /// The type that takes what was found.
    pub type_name: String,
    /// Pictures the `.fbx` names that aren't on this computer.
    pub missing: Vec<String>,
}

/// The official editor's endings, longest first where one contains another.
const ENDINGS: &[(&str, &[&str])] = &[
    ("map_albedo_opacity", &["_albedo_opacity", "_albo"]),
    ("map_albedo", &["_albedo", "_alb"]),
    ("map_normal", &["_normal", "_nrm"]),
    ("map_metal_gloss_ao", &["_metal_gloss_ao", "_mga"]),
    ("map_cblend_dirt_rust", &["_cblend_dirt_rust", "_cdr"]),
    ("map_cblend", &["_cblend"]),
    ("map_ao", &["_uv1_ao"]),
    ("map_id", &["_id", "_emissive_id_lod1"]),
    ("map_lgt", &["_e"]),
    ("map_op_1", &["_op1"]),
    ("map_op_2", &["_op2"]),
];
const KINDS: [&str; 6] = ["dds", "tga", "png", "jpg", "jpeg", "webp"];

fn locate(t: &Option<Texture>, missing: &mut Vec<String>) -> Option<Picture> {
    let t = t.as_ref()?;
    for p in &t.places {
        if p.is_file() {
            return Some(Picture::File(p.clone()));
        }
    }
    for p in &t.places {
        // Written on Windows, where Body.PNG and body.png are one file.
        if let (Some(d), Some(n)) = (p.parent().filter(|d| d.is_dir()), p.file_name()) {
            if let Some(f) = find_ignoring_case(d, &n.to_string_lossy()) {
                return Some(Picture::File(f));
            }
        }
    }
    if let Some(b) = &t.packed {
        return Some(Picture::Packed(t.name.clone(), b.clone()));
    }
    if !missing.contains(&t.name) {
        missing.push(t.name.clone());
    }
    None
}

/// `folder/base_ending.ext` for any of the endings.
fn sibling(dir: &Path, base: &str, endings: &[&str]) -> Option<Picture> {
    let names = endings
        .iter()
        .flat_map(|e| KINDS.map(|k| format!("{base}{e}.{k}")));
    names
        .into_iter()
        .find_map(|n| find_ignoring_case(dir, &n))
        .map(Picture::File)
}

/// File name without extension and, if it ends in one of the colour endings, that.
fn colour_base(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let lower = stem.to_ascii_lowercase();
    ENDINGS[..2]
        .iter()
        .flat_map(|(_, e)| *e)
        .find(|e| lower.ends_with(*e))
        .map_or(stem, |e| &stem[..stem.len() - e.len()])
        .to_string()
}

fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// sRGB from the linear colour that 3D programs keep.
fn srgb(v: f64) -> u8 {
    byte(if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    })
}

/// Look for the textures of `m`, an imported material from a file in `dir`.
pub fn find(m: &Material, dir: &Path, cat: &Catalog) -> Found {
    let mut out = Found::default();
    let name = names::split(&m.name);
    let own = name.base.rsplit('/').next().unwrap_or(name.base);
    let own = names::without_number(own);
    let mut colour = locate(&m.colour_map, &mut out.missing);
    let alpha = locate(&m.alpha_map, &mut out.missing);
    let folders: Vec<PathBuf> = ["", "textures", "tex", "../textures", "../tex"]
        .iter()
        .map(|s| dir.join(s))
        .filter(|d| d.is_dir())
        .collect();
    // An albedo named after the material counts even if it isn't assigned.
    let mut see_through = false;
    if colour.is_none() {
        for (map, endings) in &ENDINGS[..2] {
            colour = folders.iter().find_map(|d| sibling(d, own, endings));
            if colour.is_some() {
                see_through = *map == "map_albedo_opacity";
                break;
            }
        }
    }
    if let Some(c) = &colour {
        let stem = c.name().to_ascii_lowercase();
        let stem = stem.rsplit_once('.').map_or(&*stem, |(s, _)| s);
        see_through |= ENDINGS[0].1.iter().any(|e| stem.ends_with(e));
        // The others share the albedo's name, in its folder.
        let base = colour_base(&c.name());
        let dirs: Vec<PathBuf> = match c {
            Picture::File(p) => vec![p.parent().unwrap_or(dir).to_path_buf()],
            Picture::Packed(..) => folders.clone(),
        };
        for (map, endings) in &ENDINGS[2..] {
            if let Some(p) = dirs.iter().find_map(|d| sibling(d, &base, endings)) {
                out.maps.insert(map.to_string(), Source::Picture(p));
            }
        }
    }
    if let Some(p) = locate(&m.normal_map, &mut out.missing) {
        out.maps
            .entry("map_normal".into())
            .or_insert(Source::Picture(p));
    }
    let metal = locate(&m.metal_map, &mut out.missing);
    let rough = locate(&m.rough_map, &mut out.missing);
    out.maps
        .entry("map_metal_gloss_ao".into())
        .or_insert(Source::MetalGloss {
            metal,
            even_metal: byte(m.metal),
            rough,
            even_gloss: byte(1.0 - m.rough),
        });
    see_through |= alpha.is_some() || m.alpha < 0.995;
    let plain = m.colour.map(srgb);
    let solid = match &colour {
        Some(p) => Source::Picture(p.clone()),
        None => Source::ColourAlpha {
            colour: None,
            plain,
            alpha: None,
            even: 255,
        },
    };
    let clear = match (&colour, &alpha) {
        // The picture's own alpha says it.
        (Some(c), a) if m.alpha >= 0.995 && a.as_ref().is_none_or(|a| a == c) => {
            Source::Picture(c.clone())
        }
        _ => Source::ColourAlpha {
            colour: colour.clone(),
            plain,
            alpha: alpha.clone(),
            even: byte(m.alpha),
        },
    };
    out.maps.insert("map_albedo".into(), solid);
    out.maps.insert("map_albedo_opacity".into(), clear);
    out.type_name = name
        .tag
        .and_then(names::material_type)
        .map(str::to_string)
        .unwrap_or_else(|| guess_type(&out.maps, see_through, cat));
    out
}

/// The type that takes every texture that was found and needs the fewest others.
fn guess_type(maps: &BTreeMap<String, Source>, see_through: bool, cat: &Catalog) -> String {
    let base = if see_through {
        "map_albedo_opacity"
    } else {
        "map_albedo"
    };
    let have = |m: &str| m == base || (!m.starts_with("map_albedo") && maps.contains_key(m));
    let score = |t: &&TypeInfo| {
        let unused = maps.keys().filter(|m| have(m) && !t.takes(m)).count();
        let absent = t
            .maps
            .iter()
            .filter(|m| !have(m) && !material::is_optional(m))
            .count();
        (unused, absent, t.maps.len())
    };
    cat.types
        .iter()
        .filter(|t| t.group != Group::Skinned && t.takes(base) && !t.is_guess())
        .min_by_key(score)
        .map_or("PHYSICAL", |t| &t.name)
        .to_string()
}

/// A finished texture: its file extension and contents.
pub type Made = Arc<(&'static str, Vec<u8>)>;

/// Textures made so far, so that changing a setting doesn't compress them again.
#[derive(Default, Clone)]
pub struct Cache(Arc<Mutex<HashMap<String, Result<Made, String>>>>);

impl Cache {
    pub fn make(&self, map: &str, source: &Source) -> Result<Made, String> {
        let when = |p: &Picture| match p {
            Picture::File(p) => format!("{p:?}{:?}", crate::scene::mtime(p)),
            Picture::Packed(n, b) => format!("{n}{:p}", Arc::as_ptr(b)),
        };
        let opt = |p: &Option<Picture>| p.as_ref().map(when);
        let key = match source {
            Source::Picture(p) => format!("{}{}", when(p), keep_exact(map)),
            Source::ColourAlpha {
                colour,
                plain,
                alpha,
                even,
            } => format!("c{:?}{plain:?}{:?}{even}", opt(colour), opt(alpha)),
            Source::MetalGloss {
                metal,
                even_metal,
                rough,
                even_gloss,
            } => format!("m{:?}{even_metal}{:?}{even_gloss}", opt(metal), opt(rough)),
        };
        if let Some(m) = self.0.lock().unwrap().get(&key) {
            return m.clone();
        }
        let made = make(map, source).map(Arc::new);
        self.0.lock().unwrap().insert(key, made.clone());
        made
    }
}

fn make(map: &str, source: &Source) -> Result<(&'static str, Vec<u8>), String> {
    match source {
        // What the game reads already is copied untouched.
        Source::Picture(p) => match p.extension().as_str() {
            "dds" => {
                let bytes = p.bytes()?;
                // Except that the game wants every smaller size too.
                let whole = texture::with_all_levels(&bytes).ok().flatten();
                Ok(("dds", whole.unwrap_or(bytes)))
            }
            "tga" => Ok(("tga", p.bytes()?)),
            _ => Ok(encode(map, p.load()?)),
        },
        Source::ColourAlpha {
            colour,
            plain: [r, g, b],
            alpha,
            even,
        } => {
            let a = alpha.as_ref().map(Picture::load).transpose()?;
            let mut img = match colour {
                Some(c) => c.load()?,
                None => {
                    let (w, h) = a.as_ref().map_or((256, 256), |a| a.dimensions());
                    RgbaImage::from_pixel(w, h, Rgba([*r, *g, *b, 255]))
                }
            };
            let same = alpha == colour;
            let mask = a.map(|a| fit(a, img.dimensions()));
            // A mask without alpha of its own is a grey picture.
            let grey = mask
                .as_ref()
                .is_some_and(|m| !same && m.pixels().all(|p| p[3] == 255));
            for (x, y, p) in img.enumerate_pixels_mut() {
                let v = match &mask {
                    Some(m) => {
                        let q = m.get_pixel(x, y);
                        if grey {
                            q[0]
                        } else {
                            q[3]
                        }
                    }
                    None => 255,
                };
                p[3] = (u16::from(v) * u16::from(*even) / 255) as u8;
            }
            Ok(encode(map, img))
        }
        Source::MetalGloss {
            metal,
            even_metal,
            rough,
            even_gloss,
        } => {
            let m = metal.as_ref().map(Picture::load).transpose()?;
            let r = rough.as_ref().map(Picture::load).transpose()?;
            let size = m
                .iter()
                .chain(&r)
                .map(|i| i.dimensions())
                .max()
                .unwrap_or((16, 16));
            // glTF packs both into one picture: roughness in green, metal in blue.
            let packed = metal.is_some() && metal == rough;
            let (mc, rc) = if packed { (2, 1) } else { (0, 0) };
            let m = m.map(|i| fit(i, size));
            let r = r.map(|i| fit(i, size));
            let img = RgbaImage::from_fn(size.0, size.1, |x, y| {
                let at = |i: &RgbaImage, c: usize| i.get_pixel(x, y)[c];
                Rgba([
                    m.as_ref().map_or(*even_metal, |i| at(i, mc)),
                    r.as_ref().map_or(*even_gloss, |i| 255 - at(i, rc)),
                    255,
                    255,
                ])
            });
            Ok(encode(map, img))
        }
    }
}

fn fit(i: RgbaImage, (w, h): (u32, u32)) -> RgbaImage {
    if i.dimensions() == (w, h) {
        i
    } else {
        imageops::resize(&i, w, h, imageops::FilterType::Triangle)
    }
}

/// Maps whose values compression would change noticeably.
fn keep_exact(map: &str) -> bool {
    matches!(map, "map_normal" | "map_id")
}

/// Compressed, unless that would spoil it: a normal map bends, and blocks need
/// sides that divide by four.
fn encode(map: &str, img: RgbaImage) -> (&'static str, Vec<u8>) {
    let (width, height) = img.dimensions();
    if keep_exact(map) || width % 4 != 0 || height % 4 != 0 {
        let t = texture::Rgba {
            width,
            height,
            pixels: img.into_raw(),
        };
        return ("tga", texture::encode_tga(&t));
    }
    ("dds", crate::decal::art::to_dds(&img))
}
