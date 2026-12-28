//! The Livery Wizard's engine: turn "this vehicle, these new textures" into every
//! file a TPF3 repaint needs.
//!
//! Given an existing model (in the base game or another mod) and the new textures,
//! [`plan_livery`] builds a [`WritePlan`] containing:
//!
//! - a copy of the `.mdl`, with every mesh and material path rewritten so it still
//!   points at the original files, except the materials being repainted, which
//!   point at new copies; plus the new display name and optional years;
//! - a copy of each repainted `.mtl`, with its untouched textures pointing back at
//!   the original and the replaced ones pointing at the new texture files;
//! - the new texture files, copied in with TPF3-style names;
//! - `mod.json` with the dependency on the original mod (merged into an existing
//!   `mod.json` when adding a livery to a repaint mod that already exists);
//! - `_metadata/modinfo.json` crediting the original author.
//!
//! Nothing is written until the caller commits the plan, so the user can see the
//! full list of files first.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::lua::Edits;
use crate::mdl::Mdl;
use crate::modjson::{with_modio_ids, Author, ModInfo, ModJson, MAX_NAME_LEN};
use crate::mtl::Mtl;
use crate::path::{rebase_for_copy, ResPath, Resolved, Scope};
use crate::workspace::{Location, ModFolder, Workspace};
use crate::write::WritePlan;

/// The model being repainted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Where the original `.mdl` lives: [`Scope::BaseGame`] or [`Scope::Mod`].
    pub model: Resolved,
}

/// One texture to replace: in which material, which map, with which file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureChoice {
    /// The material, as the original model resolves it.
    pub material: Resolved,
    /// e.g. `map_albedo_opacity`.
    pub map: String,
    /// The new texture on disk (`.dds` or `.tga`).
    pub file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiverySpec {
    /// Folder of the repaint mod (created if missing).
    pub mod_root: PathBuf,
    /// `modId` for the repaint mod; only used when it doesn't have a mod.json yet.
    pub mod_id: String,
    /// Name players see for the mod; only used for a new mod.
    pub mod_name: String,
    /// You, credited as creator.
    pub author: String,
    /// The vehicle's new name in game, e.g. "BR 218 Orient Red".
    pub livery_name: String,
    /// Base for new file names, e.g. `br218_orient_red`. Lowercase a-z, 0-9, `_`.
    pub file_stem: String,
    pub year_from: Option<u32>,
    pub year_to: Option<u32>,
    /// With none, only the model is copied, and it looks like the original.
    pub textures: Vec<TextureChoice>,
}

#[derive(Debug, Clone, Default)]
pub struct LiveryPlan {
    pub plan: WritePlan,
    /// Content path of the new model inside the repaint mod.
    pub new_model: String,
    /// Each choice, and the texture file in the repaint mod made for it.
    pub textures: Vec<(TextureChoice, PathBuf)>,
    /// Plain-language notes on what didn't go as asked, or may not work.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveryError {
    BadStem(String),
    BadModId(String),
    NotFound(String),
    Unreadable(String, String),
    TextureType(PathBuf),
    UnknownMaterial(String),
    UnknownMap(String, String),
}

impl fmt::Display for LiveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LiveryError::BadStem(s) => write!(f, "file name '{s}' may only use a-z, 0-9 and _"),
            LiveryError::BadModId(s) => write!(f, "mod id '{s}' may only use a-z, 0-9 and _"),
            LiveryError::NotFound(s) => write!(f, "can't find {s}"),
            LiveryError::Unreadable(s, why) => write!(f, "can't read {s}: {why}"),
            LiveryError::TextureType(p) => {
                write!(
                    f,
                    "{} isn't a .dds or .tga texture; export it from the art app as one of those",
                    p.display()
                )
            }
            LiveryError::UnknownMaterial(m) => write!(f, "the model doesn't use material {m}"),
            LiveryError::UnknownMap(m, map) => {
                write!(f, "material {m} has no {map} texture to replace")
            }
        }
    }
}

impl std::error::Error for LiveryError {}

/// File extensions in a `.mdl` that are paths relative to the model and must be
/// rewritten when the model is copied. Other strings are left alone.
const MODEL_RELATIVE_EXTS: &[&str] = &[
    ".msh", ".mtl", ".ani", ".grp", ".mdl", ".snd", ".wav", ".trf",
];

fn is_stem(s: &str) -> bool {
    crate::names::is_valid_mod_id(s)
}

fn read(ws: &Workspace, r: &Resolved) -> Result<String, LiveryError> {
    match ws.locate(r) {
        Location::Found(p) => fs::read_to_string(&p)
            .map_err(|e| LiveryError::Unreadable(r.to_string(), e.to_string())),
        Location::Missing(p) => Err(LiveryError::NotFound(format!(
            "{r} (looked for {})",
            p.display()
        ))),
        Location::Unknown(why) => Err(LiveryError::NotFound(format!("{r}: {why}"))),
    }
}

fn dir_of(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |(d, _)| d)
}

fn file_stem_of(p: &str) -> &str {
    let name = p.rsplit_once('/').map_or(p, |(_, n)| n);
    name.split('.').next().unwrap_or(name)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// The short TPF3 suffix for a map, taken from the original texture's name when it
/// has one (`body_alb.dds` → `alb`), else from the map name.
fn texture_suffix(original: &str, map: &str) -> String {
    let stem = file_stem_of(original);
    if let Some((_, suf)) = stem.rsplit_once('_') {
        if !suf.is_empty() && suf.len() <= 6 && suf.chars().all(|c| c.is_ascii_lowercase()) {
            return suf.to_string();
        }
    }
    match map {
        "map_albedo_opacity" | "map_albedo" => "alb".into(),
        "map_normal" => "nrm".into(),
        "map_metal_gloss_ao" => "mga".into(),
        other => other.trim_start_matches("map_").to_string(),
    }
}

/// Make a valid file stem from any name: "BR 218 Orient-Red" → "br_218_orient_red".
pub fn suggest_stem(name: &str) -> String {
    crate::modjson::suggest_mod_id(name)
}

/// Every material a model uses, resolved, in first-use order, with the material
/// file's textures. Used by the wizard to show what can be repainted.
pub fn model_materials(
    ws: &Workspace,
    src: &Source,
) -> Result<Vec<(Resolved, Option<Mtl>)>, LiveryError> {
    let text = read(ws, &src.model)?;
    let mdl = Mdl::parse(text)
        .map_err(|e| LiveryError::Unreadable(src.model.to_string(), e.to_string()))?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for m in mdl.material_refs() {
        let Ok(p) = ResPath::parse(&m.path) else {
            continue;
        };
        let r = p.resolve(&src.model.content_path, &src.model.scope);
        if seen.insert(r.clone()) {
            let mtl = read(ws, &r).ok().and_then(|t| Mtl::parse(t).ok());
            out.push((r, mtl));
        }
    }
    Ok(out)
}

/// Build every file for a new livery. Nothing is written.
pub fn plan_livery(
    ws: &Workspace,
    src: &Source,
    spec: &LiverySpec,
) -> Result<LiveryPlan, LiveryError> {
    if !is_stem(&spec.file_stem) {
        return Err(LiveryError::BadStem(spec.file_stem.clone()));
    }
    for t in &spec.textures {
        let ext = t
            .file
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("dds" | "tga")) {
            return Err(LiveryError::TextureType(t.file.clone()));
        }
        if !t.file.is_file() {
            return Err(LiveryError::NotFound(t.file.display().to_string()));
        }
    }

    let out_mod = ModFolder::new(&spec.mod_root);
    let content_out = out_mod.content_dir();
    let mut result = LiveryPlan::default();
    let mut deps: BTreeMap<String, ()> = BTreeMap::new();
    let mut note_dep = |scope: &Scope| {
        if let Scope::Mod(id) = scope {
            deps.insert(id.clone(), ());
        }
    };

    // --- The model ---
    let mdl_text = read(ws, &src.model)?;
    let mdl = Mdl::parse(mdl_text.clone())
        .map_err(|e| LiveryError::Unreadable(src.model.to_string(), e.to_string()))?;
    let model_dir = dir_of(&src.model.content_path).to_string();
    let new_model = join(&model_dir, &format!("{}.mdl", spec.file_stem));
    note_dep(&src.model.scope);

    // Which materials change, and what each new .mtl is called.
    let mut new_mtl_for: BTreeMap<Resolved, String> = BTreeMap::new();
    let used: BTreeSet<Resolved> = mdl
        .material_refs()
        .iter()
        .filter_map(|m| ResPath::parse(&m.path).ok())
        .map(|p| p.resolve(&src.model.content_path, &src.model.scope))
        .collect();
    for t in &spec.textures {
        if !used.contains(&t.material) {
            return Err(LiveryError::UnknownMaterial(t.material.to_string()));
        }
        new_mtl_for.entry(t.material.clone()).or_insert_with(|| {
            join(
                &model_dir,
                &format!(
                    "mat/{}_{}.mtl",
                    spec.file_stem,
                    file_stem_of(&t.material.content_path)
                ),
            )
        });
    }

    // Rewrite the model.
    let mut edits = Edits::new();
    for (s, span) in mdl.file.all_strings() {
        if !MODEL_RELATIVE_EXTS.iter().any(|e| s.ends_with(e)) {
            continue;
        }
        let Ok(p) = ResPath::parse(s) else { continue };
        let target = p.resolve(&src.model.content_path, &src.model.scope);
        if let Some(new_mtl) = new_mtl_for.get(&target) {
            // Our own new material, next to the new model.
            let rel = new_mtl
                .strip_prefix(&format!("{model_dir}/"))
                .unwrap_or(new_mtl);
            edits.replace_string(span, rel);
        } else {
            note_dep(&target.scope);
            let new = rebase_for_copy(s, &src.model.content_path, &src.model.scope)
                .unwrap_or_else(|_| s.to_string());
            if new != s {
                edits.replace_string(span, &new);
            }
        }
    }
    match mdl.name_node() {
        Some(n) => edits.replace(
            n.span,
            format!("_({})", crate::lua::quote(&spec.livery_name)),
        ),
        None => result.notes.push(
            "The original model has no metadata.description.name, so the new name wasn't set."
                .into(),
        ),
    }
    let (from_node, to_node) = mdl.availability_nodes();
    for (node, year, label) in [
        (from_node, spec.year_from, "yearFrom"),
        (to_node, spec.year_to, "yearTo"),
    ] {
        match (node, year) {
            (Some(n), Some(y)) => edits.replace(n.span, y.to_string()),
            (None, Some(_)) => result.notes.push(format!(
                "The model has no availability.{label}, so that year wasn't set."
            )),
            _ => {}
        }
    }
    let new_mdl_text = edits
        .apply(&mdl_text)
        .map_err(|e| LiveryError::Unreadable(src.model.to_string(), e.to_string()))?;
    result.plan.add(content_out.join(&new_model), new_mdl_text);

    // --- The materials and textures ---
    for (material, new_mtl) in &new_mtl_for {
        let text = read(ws, material)?;
        let mtl = Mtl::parse(text.clone())
            .map_err(|e| LiveryError::Unreadable(material.to_string(), e.to_string()))?;
        let textures = mtl.textures();
        let choices: Vec<&TextureChoice> = spec
            .textures
            .iter()
            .filter(|t| &t.material == material)
            .collect();
        for c in &choices {
            if !textures.iter().any(|t| t.map == c.map) {
                return Err(LiveryError::UnknownMap(material.to_string(), c.map.clone()));
            }
        }
        let mut edits = Edits::new();
        for t in &textures {
            if let Some(c) = choices.iter().find(|c| c.map == t.map) {
                let ext = c
                    .file
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("dds")
                    .to_ascii_lowercase();
                let name = format!(
                    "{}_{}_{}.{ext}",
                    spec.file_stem,
                    file_stem_of(&material.content_path),
                    texture_suffix(&t.path, &t.map)
                );
                let tex_rel = format!("tex/{name}");
                let tex_content = join(dir_of(new_mtl), &tex_rel);
                let bytes = fs::read(&c.file).map_err(|e| {
                    LiveryError::Unreadable(c.file.display().to_string(), e.to_string())
                })?;
                let out = content_out.join(&tex_content);
                result.textures.push(((*c).clone(), out.clone()));
                result.plan.add(out, bytes);
                edits.replace_string(t.span, &tex_rel);
                if ext == "tga" {
                    result.notes.push(format!(
                        "{name} is a .tga. The official editor converts TGA to DDS when saving; whether the game reads TGA directly is unconfirmed, so export DDS from the art app if it looks wrong in game."
                    ));
                }
            } else if let Ok(p) = ResPath::parse(&t.path) {
                let target = p.resolve(&material.content_path, &material.scope);
                note_dep(&target.scope);
                // An old TPF2-style or mixed-case path: point at the file that's really there.
                let real = match ws.locate(&target) {
                    Location::Found(_) => None,
                    _ => ws
                        .locate_loosely(&target, (!p.absolute).then_some(p.path.as_str()))
                        .and_then(|(f, _)| ws.resolve_file(&f))
                        .map(|r| crate::path::absolute_form(&r.scope, &r.content_path)),
                };
                if let Some(new) = real {
                    edits.replace_string(t.span, &new);
                } else if let Ok(new) =
                    rebase_for_copy(&t.path, &material.content_path, &material.scope)
                {
                    edits.replace_string(t.span, &new);
                }
            }
        }
        let new_text = edits
            .apply(&text)
            .map_err(|e| LiveryError::Unreadable(material.to_string(), e.to_string()))?;
        result.plan.add(content_out.join(new_mtl), new_text);
    }

    // --- mod.json ---
    // One that is there but can't be read is the user's: never write a new one over it.
    let mod_json_path = out_mod.mod_json_path();
    let unreadable = |e: String| LiveryError::Unreadable(mod_json_path.display().to_string(), e);
    let existing_mod_json = if mod_json_path.exists() {
        let text = fs::read_to_string(&mod_json_path).map_err(|e| unreadable(e.to_string()))?;
        let m = serde_json::from_str::<ModJson>(text.trim_start_matches('\u{feff}'))
            .map_err(|e| unreadable(e.to_string()))?;
        Some(m)
    } else {
        None
    };
    let mut mod_json = match existing_mod_json {
        Some(m) => m,
        None => {
            if !crate::names::is_valid_mod_id(&spec.mod_id) {
                return Err(LiveryError::BadModId(spec.mod_id.clone()));
            }
            ModJson::new(&spec.mod_id)
        }
    };
    let original_info: Option<ModInfo> = match &src.model.scope {
        Scope::Mod(id) => ws
            .other_mods
            .get(id)
            .and_then(|content| content.parent())
            .and_then(|root| fs::read_to_string(ModFolder::new(root).mod_info_path()).ok())
            .and_then(|t| serde_json::from_str(&t).ok()),
        _ => None,
    };
    for id in deps.keys() {
        if *id == mod_json.mod_id {
            continue;
        }
        let display = if Some(id) == scope_id(&src.model.scope) {
            original_info.as_ref().map(|i| i.name.as_str())
        } else {
            None
        };
        mod_json.add_dependency(id, display);
    }
    result.plan.add(out_mod.mod_json_path(), mod_json.to_json());

    // --- modinfo.json (an existing one is the user's and only gains the Mod.io
    // numbers of the mods it needs) ---
    let numbers = || deps.keys().filter_map(|id| ws.modio_ids.get(id));
    if let Ok(text) = fs::read_to_string(out_mod.mod_info_path()) {
        if let Some(new) = with_modio_ids(&text, numbers()) {
            result.plan.add(out_mod.mod_info_path(), new);
        }
    }
    if !out_mod.mod_info_path().is_file() {
        let mut authors = vec![Author {
            name: spec.author.clone(),
            role: Some("CREATOR".into()),
            extra: Default::default(),
        }];
        if let Some(info) = &original_info {
            for a in &info.authors {
                if a.name != spec.author {
                    authors.push(Author {
                        name: a.name.clone(),
                        role: Some("BASED_ON".into()),
                        extra: Default::default(),
                    });
                }
            }
        }
        let base = original_info
            .as_ref()
            .map(|i| i.name.clone())
            .unwrap_or_else(|| match &src.model.scope {
                Scope::BaseGame => "a base-game vehicle".into(),
                other => other.to_string(),
            });
        let mut description = format!("{} is a repaint of {base}.", spec.livery_name);
        if let Scope::Mod(id) = &src.model.scope {
            description.push_str(&format!(" Requires the original mod ({id})."));
        }
        let info = ModInfo {
            name: spec.mod_name.chars().take(MAX_NAME_LEN).collect(),
            summary: Some(
                format!("Repaint: {}", spec.livery_name)
                    .chars()
                    .take(crate::modjson::MAX_SUMMARY_LEN)
                    .collect(),
            ),
            description: Some(description),
            authors,
            tags: vec![crate::publish::tag_for(&mdl, &src.model.content_path).into()],
            extra: Default::default(),
        };
        let text = info.to_json();
        let text = with_modio_ids(&text, numbers()).unwrap_or(text);
        result.plan.add(out_mod.mod_info_path(), text);
        if spec.mod_name.chars().count() > MAX_NAME_LEN {
            result.notes.push(format!(
                "The mod name was cut to {MAX_NAME_LEN} characters, TPF3's limit."
            ));
        }
    }

    result.new_model = new_model;
    Ok(result)
}

fn scope_id(s: &Scope) -> Option<&String> {
    match s {
        Scope::Mod(id) => Some(id),
        _ => None,
    }
}

/// Every `.mdl` under `vehicle/` in a content folder, as content paths. Used to
/// list what can be repainted.
/// Models packed in the game's `.zip` archives are listed too.
pub fn list_vehicle_models(content_root: &Path) -> Vec<String> {
    let mut v: Vec<String> = ModFolder::new(content_root.parent().unwrap_or(content_root))
        .content_files()
        .into_iter()
        .chain(crate::archive::packed_files(content_root, "vehicle/"))
        .filter(|f| f.starts_with("vehicle/") && f.ends_with(".mdl"))
        .collect();
    v.sort();
    v.dedup();
    v
}
