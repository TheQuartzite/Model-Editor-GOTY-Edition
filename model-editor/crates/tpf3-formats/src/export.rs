//! Exporting a mod without the files it borrowed from its dependencies.
//!
//! While you work, a mod folder often holds files that really belong to another
//! mod: a copied Mod Hub mod still has every original mesh and texture, and a
//! repaint may have had the original's files dropped in so it opens anywhere. The
//! export writes a clean copy of the mod to another folder where:
//!
//! - every **asset** (texture, mesh, mesh blob, material, animation, sound) that is
//!   byte-for-byte the same as a file in one of the chosen sources (dependencies,
//!   the mod it was copied from, the base game) is left out;
//! - every reference to a left-out file is rewritten to point at the source's file
//!   instead (`base_bus::/vehicle/bus/body.msh`), and `mod.json` gets the dependency;
//! - models (`.mdl`), scripts and everything else are always kept.
//!
//! A left-out file must behave the same from its new place, so a material or mesh
//! is only left out when it sits at the **same path** in the source and everything
//! it points to is left out too (and comes from that same source). A material
//! whose texture you repainted therefore stays. Textures and other binary files can
//! match anywhere in a source.
//!
//! Your working folder is never changed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::deps::is_text_kind;
use crate::lua::{Edits, LuaFile};
use crate::modjson::ModJson;
use crate::path::{absolute_form, ResPath, Scope};
use crate::workspace::{ModFolder, Workspace};

/// Somewhere a left-out file can be found instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// [`Scope::BaseGame`] or [`Scope::Mod`].
    pub scope: Scope,
    /// Its `content/` folder.
    pub content: PathBuf,
    /// Shown in `mod.json` when the dependency is added.
    pub display_name: Option<String>,
    /// Added to `modinfo.json`'s dependencies, so mod.io links the two mods.
    pub modio_id: Option<String>,
}

impl Source {
    pub fn label(&self) -> String {
        match (&self.scope, &self.display_name) {
            (Scope::BaseGame, _) => "the base game".into(),
            (Scope::Mod(id), Some(n)) => format!("{n} ({id})"),
            (s, _) => s.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Copied as it is.
    Keep,
    /// Copied with this many references pointed at a source.
    Rewritten(usize),
    /// Not copied: the same file is at this path (absolute form).
    LeftOut(String),
    /// Not copied: not part of a mod (backups, hidden files).
    Junk,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    /// Path inside the mod folder, `/`-separated (e.g. `content/vehicle/a.mdl`).
    pub rel: String,
    pub size: u64,
    pub action: Action,
}

#[derive(Debug, Clone)]
pub struct ExportPlan {
    pub mod_root: PathBuf,
    /// The folder that will be created.
    pub dest: PathBuf,
    pub files: Vec<FileEntry>,
    /// New contents for rewritten files (and mod.json / modinfo.json), by `rel`.
    pub contents: BTreeMap<String, Vec<u8>>,
    /// Dependencies added to mod.json.
    pub added_deps: Vec<String>,
    pub notes: Vec<String>,
}

impl ExportPlan {
    pub fn count(&self, f: impl Fn(&Action) -> bool) -> (usize, u64) {
        self.files
            .iter()
            .filter(|e| f(&e.action))
            .fold((0, 0), |(n, b), e| (n + 1, b + e.size))
    }
    pub fn kept(&self) -> (usize, u64) {
        self.count(|a| matches!(a, Action::Keep | Action::Rewritten(_)))
    }
    pub fn left_out(&self) -> (usize, u64) {
        self.count(|a| matches!(a, Action::LeftOut(_)))
    }
}

/// Kinds of file that can be left out when a source has them.
fn is_asset(content_path: &str) -> bool {
    let l = content_path.to_ascii_lowercase();
    [
        ".dds",
        ".tga",
        ".png",
        ".jpg",
        ".msh",
        ".msh.blob",
        ".blob",
        ".mtl",
        ".ani",
        ".wav",
        ".ogg",
    ]
    .iter()
    .any(|e| l.ends_with(e))
}

fn is_junk(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.starts_with('.')
        || name.ends_with('~')
        || name.ends_with(".bak")
        || name.ends_with(".orig")
        || name.eq_ignore_ascii_case("Thumbs.db")
        || rel.split('/').any(|s| s.starts_with('.'))
}

fn quick_hash(b: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

/// A source's file at `content_path`: loose, or unpacked from its archives.
fn source_file(src: &Source, content_path: &str) -> Option<PathBuf> {
    let p = src.content.join(content_path);
    if p.is_file() {
        return Some(p);
    }
    match crate::archive::extract(&src.content, content_path) {
        crate::archive::Extracted::File(p) => Some(p),
        _ => None,
    }
}

/// Loose files of a source by size, for finding binary files anywhere in it.
fn size_index(src: &Source) -> BTreeMap<u64, Vec<String>> {
    let mut out: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut files = Vec::new();
    list(&src.content, "", &mut files);
    for f in files {
        if let Ok(m) = fs::metadata(src.content.join(&f)) {
            out.entry(m.len()).or_default().push(f);
        }
    }
    out
}

fn list(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match e.file_type() {
            Ok(t) if t.is_dir() => list(&e.path(), &rel, out),
            Ok(_) => out.push(rel),
            Err(_) => {}
        }
    }
}

/// Work out what the export will contain. Reads files but writes nothing, except
/// that archives of sources may be unpacked into the editor's cache.
///
/// `dest_parent` is the folder the exported mod folder goes into; the exported
/// folder keeps the mod folder's name.
pub fn plan(ws: &Workspace, sources: &[Source], dest_parent: &Path) -> Result<ExportPlan, String> {
    let root = ws.current.root.clone();
    if !ws.current.mod_json_path().is_file() {
        return Err("open a mod first (a folder with mod.json)".into());
    }
    let name = root
        .file_name()
        .ok_or("the mod folder has no name")?
        .to_owned();
    let dest = dest_parent.join(&name);
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (croot, cdest) = (canon(&root), canon(dest_parent).join(&name));
    if cdest == croot || cdest.starts_with(&croot) || croot.starts_with(&cdest) {
        return Err(
            "export to a different folder than the one the mod is in, such as your staging area"
                .into(),
        );
    }
    let own_id = ws.current_id.clone().unwrap_or_default();
    let sources: Vec<&Source> = sources
        .iter()
        .filter(|s| !matches!(&s.scope, Scope::Mod(id) if *id == own_id))
        .collect();

    let mut all = Vec::new();
    list(&root, "", &mut all);
    all.sort();
    let content: Vec<String> = all
        .iter()
        .filter_map(|r| r.strip_prefix("content/").map(str::to_string))
        .filter(|r| !is_junk(r))
        .collect();
    let content_set: BTreeSet<&str> = content.iter().map(String::as_str).collect();

    // --- 1. Which assets have a twin in a source, and where. ---
    let mut indexes: Vec<Option<BTreeMap<u64, Vec<String>>>> = vec![None; sources.len()];
    // content path → (source index, path in that source)
    let mut matches: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for f in content.iter().filter(|f| is_asset(f)) {
        let Ok(mine) = fs::read(ws.current.content_dir().join(f)) else {
            continue;
        };
        let mut found = Vec::new();
        for (si, s) in sources.iter().enumerate() {
            if let Some(p) = source_file(s, f) {
                if fs::read(&p).is_ok_and(|b| b == mine) {
                    found.push((si, f.clone()));
                    continue;
                }
            }
            // Binary files may sit elsewhere in the source (loose files only).
            if is_text_kind(f) || matches!(s.scope, Scope::BaseGame) {
                continue;
            }
            let idx = indexes[si].get_or_insert_with(|| size_index(s));
            let h = quick_hash(&mine);
            if let Some(cands) = idx.get(&(mine.len() as u64)) {
                if let Some(c) = cands.iter().find(|c| {
                    fs::read(s.content.join(c)).is_ok_and(|b| quick_hash(&b) == h && b == mine)
                }) {
                    found.push((si, c.clone()));
                }
            }
        }
        if !found.is_empty() {
            matches.insert(f.clone(), found);
        }
    }

    // --- 2. What each text file of the mod points to (in this mod). ---
    struct TextRefs {
        /// (string span, target content path) for references into this mod.
        refs: Vec<(crate::lua::Span, String)>,
        parsed: Option<LuaFile>,
        raw: String,
    }
    let mut texts: BTreeMap<String, TextRefs> = BTreeMap::new();
    let mut notes = Vec::new();
    for f in content.iter().filter(|f| is_text_kind(f)) {
        let Ok(raw) = fs::read_to_string(ws.current.content_dir().join(f)) else {
            continue;
        };
        let parsed = LuaFile::parse(raw.clone()).ok();
        let mut refs = Vec::new();
        if let Some(lf) = &parsed {
            for (s, span) in lf.all_strings() {
                let Ok(rp) = ResPath::parse(s) else { continue };
                let r = rp.resolve(f, &Scope::Current);
                if ws.is_current(&r.scope) && content_set.contains(r.content_path.as_str()) {
                    refs.push((span, r.content_path));
                }
            }
        }
        // A mesh index always points at its blob, by name.
        if f.ends_with(".msh") {
            let blob = crate::msh::blob_path(f);
            if content_set.contains(blob.as_str()) {
                refs.push((crate::lua::Span { start: 0, end: 0 }, blob));
            }
        }
        texts.insert(f.clone(), TextRefs { refs, parsed, raw });
    }

    // --- 3. Leave out only what still works from its new place. ---
    let mut out_set: BTreeMap<String, Vec<(usize, String)>> = matches;
    loop {
        let mut changed = false;
        let keys: Vec<String> = out_set.keys().cloned().collect();
        for f in &keys {
            let Some(t) = texts.get(f) else { continue };
            // Only same-path twins whose targets are left out from the same source.
            let ok: Vec<(usize, String)> = out_set[f]
                .iter()
                .filter(|(si, p)| {
                    p == f
                        && t.refs.iter().all(|(_, tgt)| {
                            out_set
                                .get(tgt)
                                .is_some_and(|m| m.iter().any(|(s2, p2)| s2 == si && p2 == tgt))
                        })
                })
                .cloned()
                .collect();
            if ok.len() != out_set[f].len() {
                changed = true;
                if ok.is_empty() {
                    out_set.remove(f);
                } else {
                    out_set.insert(f.clone(), ok);
                }
            }
        }
        // A blob whose mesh index stays must stay too (the link is by name).
        for f in &keys {
            if let Some(msh) = f.strip_suffix(".blob") {
                if out_set.contains_key(f)
                    && content_set.contains(msh)
                    && !out_set.contains_key(msh)
                {
                    out_set.remove(f);
                    changed = true;
                }
            }
        }
        // Files we couldn't read as data may name a left-out file in any way.
        for (f, t) in &texts {
            if t.parsed.is_some() || out_set.contains_key(f) {
                continue;
            }
            let hits: Vec<String> = out_set
                .keys()
                .filter(|o| {
                    let base = o.rsplit('/').next().unwrap_or(o);
                    t.raw.contains(base)
                })
                .cloned()
                .collect();
            for h in hits {
                out_set.remove(&h);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let unreadable: Vec<&String> = texts
        .iter()
        .filter(|(f, t)| {
            t.parsed.is_none()
                && !out_set.contains_key(*f)
                && (f.ends_with(".lua")
                    || f.ends_with(".tl")
                    || f.ends_with(".mdl")
                    || f.ends_with(".con")
                    || f.ends_with(".module"))
        })
        .map(|(f, _)| f)
        .collect();
    if !unreadable.is_empty() {
        notes.push(format!(
            "{} script file(s) build paths in code (e.g. content/{}). Files they name are kept to be safe; paths put together at runtime can't be checked.",
            unreadable.len(),
            unreadable[0]
        ));
    }

    // --- 4. Rewrite references to left-out files. ---
    let pick = |f: &str| -> (usize, String) { out_set[f][0].clone() };
    let mut contents: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut rewritten: BTreeMap<String, usize> = BTreeMap::new();
    let mut used_sources: BTreeSet<usize> = BTreeSet::new();
    for (f, t) in &texts {
        if out_set.contains_key(f) {
            continue;
        }
        if t.parsed.is_none() {
            continue;
        }
        let mut edits = Edits::new();
        for (span, tgt) in &t.refs {
            if span.end == 0 || !out_set.contains_key(tgt) {
                continue;
            }
            let (si, p) = pick(tgt);
            used_sources.insert(si);
            edits.replace_string(*span, &absolute_form(&sources[si].scope, &p));
        }
        if !edits.is_empty() {
            let text = edits
                .apply(&t.raw)
                .map_err(|e| format!("couldn't rewrite content/{f}: {e}"))?;
            rewritten.insert(f.clone(), edits.len());
            contents.insert(format!("content/{f}"), text.into_bytes());
        }
    }
    // Left-out files reached only by name or by nothing still come from a source.
    for m in out_set.values() {
        used_sources.insert(m[0].0);
    }

    // --- 5. mod.json and modinfo.json get the dependencies: the sources files
    // now come from, and any other mod an exported file already points into. ---
    // One that only scripts name may be one they can do without: say so instead.
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    let mut in_scripts: BTreeSet<String> = BTreeSet::new();
    for (f, t) in &texts {
        if out_set.contains_key(f) {
            continue;
        }
        let ids = crate::deps::scoped_ids(&t.raw);
        if crate::deps::is_script(f) {
            in_scripts.extend(ids);
        } else {
            referenced.extend(ids);
        }
    }
    referenced.remove(&own_id);
    in_scripts.remove(&own_id);
    let mut added_deps = Vec::new();
    let mj_text = fs::read_to_string(ws.current.mod_json_path()).unwrap_or_default();
    if let Ok(mut mj) = serde_json::from_str::<ModJson>(&mj_text) {
        for &si in &used_sources {
            if let Scope::Mod(id) = &sources[si].scope {
                if !mj.depends_on(id) {
                    mj.add_dependency(id, sources[si].display_name.as_deref());
                    added_deps.push(id.clone());
                }
            }
        }
        for id in &referenced {
            if !mj.depends_on(id) {
                let name = sources
                    .iter()
                    .find(|s| s.scope == Scope::Mod(id.clone()))
                    .and_then(|s| s.display_name.as_deref());
                mj.add_dependency(id, name);
                added_deps.push(id.clone());
            }
        }
        in_scripts.retain(|id| !mj.depends_on(id));
        if !in_scripts.is_empty() {
            let list: Vec<&str> = in_scripts.iter().map(String::as_str).collect();
            notes.push(format!(
                "Only scripts name these mods, so they weren't added to mod.json: {}. Add any that the scripts can't do without.",
                list.join(", ")
            ));
        }
        if !added_deps.is_empty() {
            contents.insert("mod.json".into(), mj.to_json().into_bytes());
        }
    } else if !referenced.is_empty()
        || used_sources
            .iter()
            .any(|&si| matches!(sources[si].scope, Scope::Mod(_)))
    {
        notes.push(
            "mod.json couldn't be read, so the dependencies weren't added to it: add them by hand."
                .into(),
        );
    }
    let info_path = ws.current.mod_info_path();
    if let Some(mut v) = fs::read_to_string(&info_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        let mut changed = false;
        if let Some(obj) = v.as_object_mut() {
            let list = obj
                .entry("dependencies")
                .or_insert_with(|| Value::Array(Vec::new()));
            if list.is_null() {
                *list = Value::Array(Vec::new());
            }
            if let Some(arr) = list.as_array_mut() {
                for &si in &used_sources {
                    if let Some(mid) = &sources[si].modio_id {
                        let has = arr.iter().any(|x| match x {
                            Value::String(s) => s == mid,
                            Value::Number(n) => n.to_string() == *mid,
                            _ => false,
                        });
                        if !has {
                            arr.push(Value::String(mid.clone()));
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            let text = serde_json::to_string_pretty(&v).unwrap_or_default() + "\n";
            contents.insert("_metadata/modinfo.json".into(), text.into_bytes());
        }
    }

    // --- 6. The file list. ---
    let mut files = Vec::new();
    for rel in &all {
        let size = fs::metadata(root.join(rel)).map(|m| m.len()).unwrap_or(0);
        let action = if is_junk(rel) {
            Action::Junk
        } else if let Some(cp) = rel.strip_prefix("content/") {
            if let Some(m) = out_set.get(cp) {
                Action::LeftOut(absolute_form(&sources[m[0].0].scope, &m[0].1))
            } else if let Some(n) = rewritten.get(cp) {
                Action::Rewritten(*n)
            } else {
                Action::Keep
            }
        } else {
            Action::Keep
        };
        files.push(FileEntry {
            rel: rel.clone(),
            size,
            action,
        });
    }
    if !out_set.is_empty() && sources.iter().any(|s| matches!(s.scope, Scope::Mod(_))) {
        notes.push("Players need the mods listed as dependencies; the game offers to download them from the Mod Hub.".into());
    }
    Ok(ExportPlan {
        mod_root: root,
        dest,
        files,
        contents,
        added_deps,
        notes,
    })
}

/// Write the export. If the destination exists, it is moved into `backup_dir`
/// first when `replace` is set, otherwise nothing happens and an error comes back.
pub fn write(plan: &ExportPlan, replace: bool, backup_dir: &Path) -> Result<PathBuf, String> {
    let parent = plan
        .dest
        .parent()
        .ok_or("the destination has no parent folder")?;
    fs::create_dir_all(parent).map_err(|e| format!("couldn't create {}: {e}", parent.display()))?;
    let name = plan
        .dest
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let tmp = parent.join(format!(".{name}.exporting-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let result = (|| -> Result<(), String> {
        for f in &plan.files {
            if !matches!(f.action, Action::Keep | Action::Rewritten(_)) {
                continue;
            }
            let dst = tmp.join(&f.rel);
            if let Some(d) = dst.parent() {
                fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            match plan.contents.get(&f.rel) {
                Some(bytes) => fs::write(&dst, bytes),
                None => fs::copy(plan.mod_root.join(&f.rel), &dst).map(|_| ()),
            }
            .map_err(|e| format!("couldn't write {}: {e}", dst.display()))?;
        }
        // mod.json / modinfo.json may be new (modinfo.json only if there was one).
        for (rel, bytes) in &plan.contents {
            let dst = tmp.join(rel);
            if !dst.exists() {
                if let Some(d) = dst.parent() {
                    fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                fs::write(&dst, bytes).map_err(|e| e.to_string())?;
            }
        }
        if plan.dest.exists() {
            if !replace {
                return Err(format!(
                    "{} already exists: tick \"Replace\" to swap it for the new export",
                    plan.dest.display()
                ));
            }
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let bak = backup_dir.join(format!("export-{name}-{stamp}"));
            fs::create_dir_all(backup_dir).map_err(|e| e.to_string())?;
            fs::rename(&plan.dest, &bak)
                .or_else(|_| {
                    copy_tree(&plan.dest, &bak).and_then(|()| fs::remove_dir_all(&plan.dest))
                })
                .map_err(|e| format!("couldn't move the old export aside: {e}"))?;
        }
        fs::rename(&tmp, &plan.dest)
            .map_err(|e| format!("couldn't move the export into place: {e}"))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result.map(|()| plan.dest.clone())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let d = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &d)?;
        } else {
            fs::copy(e.path(), d)?;
        }
    }
    Ok(())
}

/// The sources an export compares against by default: every found dependency,
/// the mod this one was copied from (if known and differently named), and the
/// base game.
pub fn default_sources(
    ws: &Workspace,
    deps: &[crate::deps::Dependency],
    copied_from: Option<&Path>,
) -> Vec<Source> {
    let mut out = Vec::new();
    let own = ws.current_id.clone().unwrap_or_default();
    if let Some(orig) = copied_from {
        if let Some(id) = ModFolder::new(orig).mod_id().filter(|i| *i != own) {
            out.push(Source {
                scope: Scope::Mod(id),
                content: orig.join("content"),
                display_name: read_name(orig),
                // A Mod Hub mod sits in (or up to two levels below) a folder
                // named by its mod.io id.
                modio_id: orig
                    .ancestors()
                    .take(3)
                    .filter_map(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .find(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())),
            });
        }
    }
    for d in deps {
        let Some(root) = &d.root else { continue };
        if d.mod_id.is_empty()
            || d.mod_id == own
            || out.iter().any(|s| s.scope == Scope::Mod(d.mod_id.clone()))
        {
            continue;
        }
        out.push(Source {
            scope: Scope::Mod(d.mod_id.clone()),
            content: root.join("content"),
            display_name: d.name.clone(),
            modio_id: d.modio_id.clone(),
        });
    }
    if let Some(c) = &ws.base_content {
        out.push(Source {
            scope: Scope::BaseGame,
            content: c.clone(),
            display_name: None,
            modio_id: None,
        });
    }
    out
}

fn read_name(root: &Path) -> Option<String> {
    let t = fs::read_to_string(ModFolder::new(root).mod_info_path()).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    v.get("name")?.as_str().map(str::to_string)
}
