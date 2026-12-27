//! What Mod.io, and the consoles through it, will probably object to in a mod.
//!
//! The rules are the technical requirements on the TPF3 wiki's Guidelines page. The
//! game checks them when a mod is uploaded. Here they are only notes: a mod that
//! breaks them works on your own computer. What the game itself needs is checked in
//! [`crate::validate`] whether a mod is to be shared or not.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::budget::thousands;
use crate::mdl::Mdl;
use crate::modjson::{MAX_NAME_LEN, MAX_SUMMARY_LEN};

/// Who a mod is meant for, which decides which notes it gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// Every upload to Mod.io is checked for the consoles too, so this is the start.
    #[default]
    ModIoAndConsoles,
    ModIo,
    JustMe,
}

impl Audience {
    pub const ALL: [Audience; 3] = [
        Audience::ModIoAndConsoles,
        Audience::ModIo,
        Audience::JustMe,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Audience::ModIoAndConsoles => "Mod.io and consoles",
            Audience::ModIo => "Mod.io, PC only",
            Audience::JustMe => "Just for me",
        }
    }

    pub fn mod_io(self) -> bool {
        self != Audience::JustMe
    }

    pub fn consoles(self) -> bool {
        self == Audience::ModIoAndConsoles
    }
}

/// Unpacked. The wiki doesn't say which kind of megabyte; this is the smaller.
pub const MAX_MOD_BYTES: u64 = 500_000_000;
/// For the `.msh.blob` of a mesh in the last LOD.
pub const MAX_LAST_LOD_BLOB: u64 = 256 * 1024;
pub const COVER_SIZE: (u32, u32) = (1920, 1080);
pub const MAX_COVER_BYTES: u64 = 8_000_000;
/// The wiki recommends no more than this.
pub const MAX_TAGS: usize = 3;

/// The tags of the Mod Hub, by the category it shows them in.
pub const TAGS: &[(&str, &[&str])] = &[
    (
        "Vehicle",
        &[
            "Locomotive",
            "Wagon",
            "Multiple Unit",
            "Bus",
            "Truck",
            "Tram",
            "Ship",
            "Plane",
            "Helicopter",
        ],
    ),
    (
        "Station",
        &["Rail Station", "Road Station", "Airport/Heliport", "Port"],
    ),
    (
        "Track/Road",
        &[
            "Track",
            "Road",
            "Bridge",
            "Tunnel",
            "Signal",
            "Rail Crossing",
            "Road Construction",
            "Track Construction",
        ],
    ),
    (
        "Building",
        &[
            "Industry",
            "Town Building",
            "Warehouse",
            "Landmark",
            "Depot",
            "Maintenance Building",
        ],
    ),
    ("Asset", &["Vegetation", "Rock", "Other Asset"]),
    ("Map/Savegame", &["Map", "Savegame"]),
    (
        "Climate",
        &["Temperate", "Subarctic", "Dry", "Tropical", "Custom"],
    ),
    (
        "Misc",
        &[
            "Script Mod",
            "Car",
            "Resident",
            "Animal",
            "Sound",
            "Shader",
            "Campaign",
            "Localization",
            "Misc",
        ],
    ),
];

pub fn is_tag(t: &str) -> bool {
    TAGS.iter().any(|(_, list)| list.contains(&t))
}

/// The tag for a mod with this vehicle. A model doesn't say that it is a car of a
/// multiple unit, so one that drives itself counts as a locomotive.
pub fn tag_for(mdl: &Mdl, content_path: &str) -> &'static str {
    let vehicle = (mdl.table().get_table("metadata")).and_then(|m| m.get_table("transportVehicle"));
    let carrier = vehicle.and_then(|v| v.get_str("carrier")).unwrap_or("");
    let path = content_path.to_ascii_lowercase();
    match carrier.to_ascii_uppercase().as_str() {
        "RAIL" => {
            let engines = (mdl.table().get_table("metadata"))
                .and_then(|m| m.get_table("railVehicle"))
                .and_then(|r| r.get_table("engines"))
                .is_some_and(|e| e.array().next().is_some());
            if engines {
                "Locomotive"
            } else {
                "Wagon"
            }
        }
        "TRAM" => "Tram",
        "WATER" => "Ship",
        "AIR" if path.contains("helicopter") => "Helicopter",
        "AIR" => "Plane",
        "ROAD" if path.contains("truck") => "Truck",
        "ROAD" => "Bus",
        _ => "Misc",
    }
}

/// Something to know before uploading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remark {
    /// Only the consoles object; Mod.io's PC version is fine.
    pub consoles_only: bool,
    /// Relative to the mod folder.
    pub file: Option<String>,
    pub message: String,
    pub hint: Option<&'static str>,
    /// `severityRemove` is missing, which the editor can put right.
    pub severity_missing: bool,
}

#[derive(Default)]
struct Out(Vec<Remark>);

impl Out {
    fn add(&mut self, file: Option<&str>, message: String, hint: Option<&'static str>) {
        self.0.push(Remark {
            consoles_only: false,
            file: file.map(str::to_string),
            message,
            hint,
            severity_missing: false,
        });
    }

    /// One remark for all `files` with the same thing wrong.
    fn group(&mut self, files: &[&str], one: &str, many: &str, hint: &'static str) {
        let message = match files.len() {
            0 => return,
            1 => one.to_string(),
            n => format!("{many} ({} more like it)", n - 1),
        };
        self.add(Some(files[0]), message, Some(hint));
    }
}

const PROGRAMS: &[&str] = &[
    "exe", "bat", "cmd", "com", "msi", "ps1", "vbs", "scr", "dll", "sh", "bash", "so", "dylib",
    "command", "app", "appimage", "jar", "py", "pyc", "js", "pl", "rb",
];
/// Working files of art and modelling programs, archives and leftovers.
const BALLAST: &[&str] = &[
    "psd", "psb", "xcf", "kra", "pdn", "ai", "svg", "blend", "blend1", "blend2", "fbx", "obj",
    "max", "ma", "mb", "c4d", "spp", "sbs", "dae", "gltf", "glb", "3ds", "skp", "zip", "rar", "7z",
    "gz", "bak", "orig", "old", "tmp", "log", "db",
];
const SHADERS: &[&str] = &[
    "glsl", "hlsl", "vert", "frag", "geom", "comp", "tesc", "tese", "spv", "fx", "shader", "vs",
    "fs", "gs",
];
const TEXTS: &[&str] = &["lua", "tl", "json", "mdl", "msh", "mtl", "ani", "html"];

fn ext(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name.rsplit_once('.') {
        Some((_, e)) => e.to_ascii_lowercase(),
        None => String::new(),
    }
}

/// Every file of the mod with its size, hidden ones too, but not what is in hidden
/// folders such as `.git`.
fn list(dir: &Path, prefix: &str, out: &mut Vec<(String, u64)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = format!("{prefix}{name}");
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() && !name.starts_with('.') {
            list(&e.path(), &format!("{rel}/"), out);
        } else {
            out.push((rel, if meta.is_dir() { 0 } else { meta.len() }));
        }
    }
}

fn head(path: &Path, n: usize) -> Vec<u8> {
    let mut b = Vec::new();
    if let Ok(f) = fs::File::open(path) {
        let _ = f.take(n as u64).read_to_end(&mut b);
    }
    b
}

fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || !b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let at = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some((at(16), at(20)))
}

/// Every remark about the mod in `root`. `used` are the content paths of the mod
/// that its models and materials name, and `told` the files that Validate has a
/// remark about the encoding of already.
pub fn check(root: &Path, used: &BTreeSet<String>, told: &BTreeSet<String>) -> Vec<Remark> {
    let mut out = Out::default();
    let mut files = Vec::new();
    list(root, "", &mut files);
    files.sort();
    let names: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
    let of = |list: &[&str]| -> Vec<&str> {
        (names.iter().copied())
            .filter(|f| list.contains(&ext(f).as_str()))
            .collect()
    };

    let bytes: u64 = files.iter().map(|(_, n)| n).sum();
    if bytes > MAX_MOD_BYTES {
        out.add(
            None,
            format!(
                "the mod is {} MB; the limit is 500 MB unpacked",
                thousands((bytes / 1_000_000) as usize)
            ),
            Some("Export mod leaves out files that other mods or the game have already"),
        );
    }
    out.group(
        &of(PROGRAMS),
        "a program or script file, which Mod.io doesn't allow",
        "program or script files, which Mod.io doesn't allow",
        "take it out of the mod",
    );
    let hidden = |f: &str| {
        let name = f.rsplit('/').next().unwrap_or(f);
        name.starts_with('.') || name.ends_with('~')
    };
    let ballast: Vec<&str> = (names.iter().copied())
        .filter(|f| hidden(f) || BALLAST.contains(&ext(f).as_str()))
        .collect();
    out.group(
        &ballast,
        "a working file, which shouldn't be uploaded",
        "working files, which shouldn't be uploaded",
        "move it out of the mod folder; only what the game reads belongs in it",
    );
    // Validate has a warning of its own for names below content/.
    let odd: Vec<&str> = (names.iter().copied())
        .filter(|f| !f.starts_with("content/") && !hidden(f) && !ballast.contains(f))
        .filter(|f| f.chars().any(|c| c.is_uppercase() || c.is_whitespace()))
        .collect();
    out.group(
        &odd,
        "the file name has capitals or spaces",
        "file names with capitals or spaces",
        "file and folder names must be lowercase, without spaces",
    );

    let mut bom = Vec::new();
    let mut garbled = Vec::new();
    for f in of(TEXTS) {
        if told.contains(f) {
            continue;
        }
        match fs::read(root.join(f)) {
            Ok(b) if b.starts_with(b"\xef\xbb\xbf") => bom.push(f),
            Ok(b) if std::str::from_utf8(&b).is_err() => garbled.push(f),
            _ => {}
        }
    }
    let hint = "save it as UTF-8 without BOM";
    out.group(
        &bom,
        "the file starts with a byte order mark",
        "files that start with a byte order mark",
        hint,
    );
    out.group(
        &garbled,
        "the file isn't UTF-8 text",
        "files that aren't UTF-8 text",
        hint,
    );

    textures(root, &names, used, &mut out);
    mod_json(root, &mut out);
    mod_info(root, &mut out);
    pictures(root, &files, &mut out);

    let shaders = of(SHADERS);
    let scripts: Vec<&str> = of(&["tl"]);
    let before = out.0.len();
    out.group(
        &shaders,
        "a shader, and the consoles don't allow a mod's own shaders",
        "shaders, and the consoles don't allow a mod's own shaders",
        "the mod can still be on Mod.io for PC",
    );
    out.group(
        &scripts,
        "a script; the consoles refuse mods that change how the game basically plays",
        "scripts; the consoles refuse mods that change how the game basically plays",
        "nothing to do if it only adds options for the mod's own things",
    );
    for r in &mut out.0[before..] {
        r.consoles_only = true;
    }
    out.0
}

fn textures(root: &Path, names: &[&str], used: &BTreeSet<String>, out: &mut Out) {
    let is_used = |f: &&str| f.strip_prefix("content/").is_some_and(|c| used.contains(c));
    let mut tga = Vec::new();
    let mut odd = Vec::new();
    for f in names.iter().copied().filter(is_used) {
        match ext(f).as_str() {
            // The game's own icons are .tga; no material uses those.
            "tga" | "png" | "jpg" => tga.push(f),
            "dds" => {
                let size = crate::texture::dds_levels(&head(&root.join(f), 128));
                if size.is_some_and(|(w, h, _)| !w.is_power_of_two() || !h.is_power_of_two()) {
                    odd.push(f);
                }
            }
            _ => {}
        }
    }
    out.group(
        &tga,
        "a texture that isn't .dds",
        "textures that aren't .dds",
        "save it as .dds with mipmaps, and name that in the material",
    );
    out.group(
        &odd,
        "the sides of this texture aren't powers of two",
        "textures whose sides aren't powers of two",
        "use sizes such as 512, 1024 or 2048",
    );
}

fn json(path: &Path) -> Option<Value> {
    let t = fs::read_to_string(path).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()
}

fn mod_json(root: &Path, out: &mut Out) {
    let Some(v) = json(&root.join("mod.json")) else {
        return;
    };
    if v.get("severityRemove").is_none_or(Value::is_null) {
        out.add(
            Some("mod.json"),
            "severityRemove isn't set, and Mod.io wants it".into(),
            Some("it tells players what removing the mod does to their savegames; \"Warning\" suits vehicles"),
        );
        if let Some(r) = out.0.last_mut() {
            r.severity_missing = true;
        }
    }
    let needs = (v.get("dependencies").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter(|d| d.get("optional").and_then(Value::as_bool) != Some(true))
        .count();
    let linked = json(&root.join("_metadata/modinfo.json"))
        .and_then(|i| Some(i.get("dependencies")?.as_array()?.len()))
        .unwrap_or(0);
    if needs > linked {
        out.add(
            Some("_metadata/modinfo.json"),
            format!("the mod needs {needs} other mod(s), but Mod.io is told of {linked}"),
            Some("add the number from each mod's Mod.io page to \"dependencies\", so that players get it too"),
        );
    }
}

fn mod_info(root: &Path, out: &mut Out) {
    let file = "_metadata/modinfo.json";
    let Some(v) = json(&root.join(file)) else {
        return;
    };
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let html = fs::read_to_string(root.join("_metadata/description.html")).unwrap_or_default();
    if text("description").is_empty() && html.trim().is_empty() {
        out.add(
            Some(file),
            "the mod has no description, and Mod.io needs one in English".into(),
            Some("write it in Mod details"),
        );
    }
    for (k, max) in [("name", MAX_NAME_LEN), ("summary", MAX_SUMMARY_LEN)] {
        if text(k).contains('\n') {
            out.add(
                Some(file),
                format!("the {k} has a line break in it"),
                Some("it must be a single line"),
            );
        }
        // Validate checks the texts in English.
        let long: Vec<&str> = (v.get("localization").and_then(Value::as_object))
            .into_iter()
            .flatten()
            .filter(|(_, t)| {
                (t.get(k).and_then(Value::as_str)).is_some_and(|t| t.chars().count() > max)
            })
            .map(|(lang, _)| lang.as_str())
            .collect();
        if !long.is_empty() {
            out.add(
                Some(file),
                format!("the {k} is over {max} characters in: {}", long.join(", ")),
                Some("shorten it in Mod details"),
            );
        }
    }
    let tags: Vec<&str> = (v.get("tags").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let unknown: Vec<&str> = tags.iter().copied().filter(|t| !is_tag(t)).collect();
    let choose = Some("choose them in Mod details");
    if tags.is_empty() {
        out.add(
            Some(file),
            "the mod has no tags, so players can't find it by its kind".into(),
            choose,
        );
    } else if !unknown.is_empty() {
        out.add(
            Some(file),
            format!("not a tag that Mod.io knows: {}", unknown.join(", ")),
            choose,
        );
    } else if tags.len() > MAX_TAGS {
        out.add(
            Some(file),
            format!(
                "the mod has {} tags; {MAX_TAGS} at most are recommended",
                tags.len()
            ),
            choose,
        );
    }
    if tags.contains(&"Shader") {
        out.add(
            Some(file),
            "mods tagged Shader aren't offered on the consoles".into(),
            None,
        );
        if let Some(r) = out.0.last_mut() {
            r.consoles_only = true;
        }
    }
}

/// `0.png` is the cover, and `1.png` and so on the gallery.
fn pictures(root: &Path, files: &[(String, u64)], out: &mut Out) {
    let (w, h) = COVER_SIZE;
    let numbered = files.iter().filter(|(f, _)| {
        f.strip_prefix("_metadata/")
            .and_then(|n| n.strip_suffix(".png"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    let mut cover = false;
    for (f, bytes) in numbered {
        cover |= f == "_metadata/0.png";
        match png_size(&head(&root.join(f), 24)) {
            Some(s) if s != COVER_SIZE => out.add(
                Some(f),
                format!("the picture is {} x {}; Mod.io wants {w} x {h}", s.0, s.1),
                None,
            ),
            None => out.add(Some(f), "this isn't a .png picture inside".into(), None),
            _ => {}
        }
        if *bytes > MAX_COVER_BYTES {
            out.add(
                Some(f),
                format!(
                    "the picture is {} MB; the limit is 8 MB",
                    bytes.div_ceil(1_000_000)
                ),
                None,
            );
        }
    }
    if !cover {
        out.add(
            Some("_metadata/"),
            "the mod has no cover picture".into(),
            Some("put a screenshot of 1920 x 1080 there, called 0.png"),
        );
    }
}
