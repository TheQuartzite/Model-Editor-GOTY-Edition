//! Finding a mod's dependencies: the other mods it needs, where they are on this
//! machine, and what they need in turn.
//!
//! TPF3 mods don't overlay each other's files. A mod reaches into another one only
//! through a scoped path (`other_mod::/vehicle/x.mdl`), so a mod needs exactly the
//! mods whose ids appear in front of `::` in its files, plus what `mod.json` lists.
//! Three places name them:
//!
//! - `mod.json` `dependencies` (by `modId`, with an optional display name and link);
//! - `_metadata/modinfo.json` `dependencies` (by **mod.io id**, which is also the
//!   name of the mod's folder in the Mod Hub folder);
//! - the `"some_mod::..."` strings inside the mod's own files.
//!
//! Each dependency is then looked up in the mods the [`Workspace`] knows (your mods
//! folders, the Mod Hub, the DLCs) and, once found, its own dependencies are
//! followed too, a few levels deep.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::modjson::ModJson;
use crate::workspace::{ModFolder, Workspace};

/// How deep dependencies of dependencies are followed.
const MAX_DEPTH: usize = 4;
/// Text files bigger than this aren't searched for references.
const MAX_TEXT: u64 = 4 * 1024 * 1024;

/// One mod the edited mod needs, directly or through another dependency.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dependency {
    /// The `modId`. Empty when only a mod.io id is known and that mod isn't installed.
    pub mod_id: String,
    /// The mod.io id, when `modinfo.json` names it or it was found in the Mod Hub.
    pub modio_id: Option<String>,
    /// Name to show, from the mod itself or from `mod.json`'s `modInfo.displayName`.
    pub name: Option<String>,
    /// Download link from `mod.json`'s `modInfo.url`.
    pub url: Option<String>,
    /// `mod.json` marks it optional.
    pub optional: bool,
    /// Listed in the edited mod's `mod.json`.
    pub declared: bool,
    /// Listed in the edited mod's `modinfo.json` (by mod.io id).
    pub declared_modio: bool,
    /// Files of the edited mod (content paths) that use `mod_id::` paths.
    pub used_by: Vec<String>,
    /// `None` for a direct dependency; otherwise the `modId` of the mod that needs it.
    pub via: Option<String>,
    /// The mod's folder (the one with `mod.json`), if it is on this machine.
    pub root: Option<PathBuf>,
}

impl Dependency {
    pub fn found(&self) -> bool {
        self.root.is_some()
    }

    /// The best name to show.
    pub fn title(&self) -> String {
        match (&self.name, self.mod_id.is_empty(), &self.modio_id) {
            (Some(n), _, _) => n.clone(),
            (None, false, _) => self.mod_id.clone(),
            (None, true, Some(m)) => format!("mod.io mod {m}"),
            _ => "unknown mod".into(),
        }
    }

    /// Named only by scripts and declared nowhere. Scripts often look whether another
    /// mod is there and do without it if not, so this isn't a mod it surely needs.
    pub fn only_in_scripts(&self) -> bool {
        !self.declared_anywhere()
            && !self.used_by.is_empty()
            && self.used_by.iter().all(|f| is_script(f))
    }

    /// Declared somewhere but never used by a file, or used but not declared.
    pub fn declared_anywhere(&self) -> bool {
        self.declared || self.declared_modio
    }
}

/// Where Mod Hub mods are, by mod.io id → mod folder.
pub fn hub_index(hub_dirs: &[PathBuf]) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    for d in hub_dirs {
        let Ok(rd) = fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            if let Some(root) = crate::modio::find_mod_root(&e.path()) {
                out.entry(e.file_name().to_string_lossy().into_owned())
                    .or_insert(root);
            }
        }
    }
    out
}

/// What one mod's files say it needs.
#[derive(Debug, Default)]
struct Needs {
    /// From mod.json: id → (display name, url, optional).
    declared: BTreeMap<String, (Option<String>, Option<String>, bool)>,
    /// From modinfo.json: mod.io ids.
    modio: Vec<String>,
    /// `id::` found in files → files using it.
    used: BTreeMap<String, BTreeSet<String>>,
}

fn read_needs(root: &Path) -> Needs {
    let mut n = Needs::default();
    let folder = ModFolder::new(root);
    if let Some(mj) = fs::read_to_string(folder.mod_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<ModJson>(&t).ok())
    {
        for d in mj.dependencies {
            let info = d.mod_info.as_ref();
            n.declared.insert(
                d.target.mod_id.clone(),
                (
                    info.and_then(|i| i.display_name.clone()),
                    info.and_then(|i| i.url.clone()).filter(|u| !u.is_empty()),
                    d.optional.unwrap_or(false),
                ),
            );
        }
    }
    if let Some(v) = fs::read_to_string(folder.mod_info_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        if let Some(list) = v.get("dependencies").and_then(Value::as_array) {
            for d in list {
                let id = match d {
                    Value::String(s) => s.trim().to_string(),
                    Value::Number(x) => x.to_string(),
                    _ => continue,
                };
                if !id.is_empty() {
                    n.modio.push(id);
                }
            }
        }
    }
    for f in folder.content_files() {
        if !is_text_kind(&f) {
            continue;
        }
        let p = folder.content_dir().join(&f);
        if fs::metadata(&p).map(|m| m.len() > MAX_TEXT).unwrap_or(true) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        for id in scoped_ids(&text) {
            n.used.entry(id).or_default().insert(f.clone());
        }
    }
    n
}

/// Files that can hold paths: everything except the known binary kinds.
pub fn is_text_kind(content_path: &str) -> bool {
    let lower = content_path.to_ascii_lowercase();
    const BINARY: &[&str] = &[
        ".dds", ".tga", ".png", ".jpg", ".jpeg", ".blob", ".wav", ".ogg", ".mp3", ".zip", ".ttf",
        ".otf", ".fbx", ".blend", ".psd", ".kra", ".xcf", ".bin",
    ];
    !BINARY.iter().any(|e| lower.ends_with(e))
}

/// Files that run code (`x.script.lua`, `x.gs.lua`, `x.tl`, a plain `x.lua`), as
/// against those that describe a resource, such as `x.con.lua` or `x.mdl`.
pub fn is_script(content_path: &str) -> bool {
    let lower = content_path.to_ascii_lowercase();
    if lower.ends_with(".tl") {
        return true;
    }
    let Some(stem) = lower.strip_suffix(".lua") else {
        return false;
    };
    match stem.rsplit('/').next().unwrap_or(stem).rsplit_once('.') {
        Some((_, kind)) => kind == "script" || kind == "gs",
        None => true,
    }
}

/// Mod ids written as `"some_mod::...` (or with `'`) in a text file. The base
/// game's `::` (empty id) isn't included.
pub fn scoped_ids(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' || b[i] == b'\'' {
            let start = i + 1;
            let mut j = start;
            while j < b.len()
                && (b[j].is_ascii_lowercase() || b[j].is_ascii_digit() || b[j] == b'_')
            {
                j += 1;
            }
            if j > start && b[j..].starts_with(b"::") {
                out.insert(text[start..j].to_string());
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// Every mod the mod in `ws.current` needs, direct ones first, then the ones they
/// need. `hub` comes from [`hub_index`].
pub fn find(ws: &Workspace, hub: &BTreeMap<String, PathBuf>) -> Vec<Dependency> {
    let own_id = ws.current_id.clone().unwrap_or_default();
    // modId → Mod Hub folder name, for showing mod.io ids.
    let mut modio_of: BTreeMap<String, String> = BTreeMap::new();
    for (mid, root) in hub {
        if let Some(id) = ModFolder::new(root).mod_id() {
            modio_of.entry(id).or_insert_with(|| mid.clone());
        }
    }
    let locate = |id: &str| -> Option<PathBuf> {
        ws.other_mods
            .get(id)
            .and_then(|c| c.parent())
            .map(Path::to_path_buf)
    };

    let mut out: Vec<Dependency> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    seen.insert(own_id.clone());
    let mut queue: VecDeque<(PathBuf, Option<String>, usize)> = VecDeque::new();
    queue.push_back((ws.current.root.clone(), None, 0));

    while let Some((root, via, depth)) = queue.pop_front() {
        let needs = read_needs(&root);
        let direct = via.is_none();
        let mut ids: BTreeSet<String> = needs.declared.keys().cloned().collect();
        // What only a dependency's scripts name is its own business.
        ids.extend(
            (needs.used.iter())
                .filter(|(_, files)| direct || !files.iter().all(|f| is_script(f)))
                .map(|(id, _)| id.clone()),
        );

        let mut found_here: Vec<Dependency> = Vec::new();
        for id in &ids {
            if seen.contains(id) {
                // Already listed: just add what this level knows.
                if direct {
                    if let Some(d) = out.iter_mut().find(|d| &d.mod_id == id) {
                        merge_level(d, &needs, id);
                    }
                }
                continue;
            }
            seen.insert(id.clone());
            let mut d = Dependency {
                mod_id: id.clone(),
                root: locate(id),
                modio_id: modio_of.get(id).cloned(),
                via: via.clone(),
                ..Default::default()
            };
            merge_level(&mut d, &needs, id);
            if !direct {
                d.declared = false;
                d.used_by.clear();
            }
            found_here.push(d);
        }
        // modinfo.json dependencies are mod.io ids.
        for mid in &needs.modio {
            let root_here = hub.get(mid).cloned();
            let id = root_here
                .as_deref()
                .and_then(|r| ModFolder::new(r).mod_id())
                .unwrap_or_default();
            if !id.is_empty() {
                if let Some(d) = found_here
                    .iter_mut()
                    .chain(out.iter_mut())
                    .find(|d| d.mod_id == id)
                {
                    d.modio_id = Some(mid.clone());
                    d.declared_modio |= direct;
                    continue;
                }
                if !seen.insert(id.clone()) {
                    continue;
                }
            } else if out
                .iter()
                .chain(found_here.iter())
                .any(|d| d.modio_id.as_deref() == Some(mid.as_str()))
            {
                continue;
            }
            found_here.push(Dependency {
                root: if id.is_empty() {
                    None
                } else {
                    locate(&id).or(root_here)
                },
                mod_id: id,
                modio_id: Some(mid.clone()),
                declared_modio: direct,
                via: via.clone(),
                ..Default::default()
            });
        }
        for d in &mut found_here {
            if let Some(r) = &d.root {
                if let Some(name) = read_name(r) {
                    d.name = Some(name);
                }
                if depth + 1 < MAX_DEPTH {
                    queue.push_back((r.clone(), Some(d.mod_id.clone()), depth + 1));
                }
            }
        }
        out.extend(found_here);
    }
    out
}

fn merge_level(d: &mut Dependency, needs: &Needs, id: &str) {
    if let Some((name, url, optional)) = needs.declared.get(id) {
        d.declared = true;
        d.optional = *optional;
        if d.name.is_none() {
            d.name = name.clone();
        }
        if d.url.is_none() {
            d.url = url.clone();
        }
    }
    if let Some(files) = needs.used.get(id) {
        for f in files {
            if !d.used_by.contains(f) {
                d.used_by.push(f.clone());
            }
        }
    }
}

fn read_name(root: &Path) -> Option<String> {
    let text = fs::read_to_string(ModFolder::new(root).mod_info_path()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("name")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn make_mod(root: &Path, id: &str, deps: &[&str]) {
        let deps: Vec<String> = deps
            .iter()
            .map(|d| format!(r#"{{ "mod": {{ "modId": "{d}" }}, "modInfo": {{ "displayName": "The {d}", "url": "https://x/{d}" }} }}"#))
            .collect();
        write(
            &root.join("mod.json"),
            &format!(
                r#"{{ "modId": "{id}", "revision": 1, "dependencies": [{}] }}"#,
                deps.join(",")
            ),
        );
    }

    #[test]
    fn finds_ids_in_strings_only() {
        let ids = scoped_ids(
            r#"materials = { "base_bus::/vehicle/bus/mat/a.mtl", '::/x.mtl', "rel/b.mtl" }
               -- ::label:: not_a_mod::x  "Other_Case::x"  "x_1::y""#,
        );
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec!["base_bus", "x_1"]);
    }

    #[test]
    fn a_mod_only_scripts_name_may_be_absent() {
        let t = tempfile::tempdir().unwrap();
        let mods = t.path().join("mods");
        let me = mods.join("me");
        make_mod(&me, "me", &["base"]);
        make_mod(&mods.join("base"), "base", &[]);
        let ask = r#"local ok, m = pcall(require, "extra::/x.lua")"#;
        write(&me.join("content/a/look.lua"), ask);
        write(&me.join("content/a/b.script.lua"), ask);
        write(
            &me.join("content/a/b.con.lua"),
            r#"function data() return { m = "needed::/x.mdl" } end"#,
        );
        write(
            &mods.join("base/content/c.script.tl"),
            r#"pcall(require, "deeper::/x.lua")"#,
        );
        let mut ws = Workspace::new(&me);
        ws.add_mods_dir(&mods);
        let deps = find(&ws, &BTreeMap::new());
        let get = |id: &str| deps.iter().find(|d| d.mod_id == id);
        assert!(get("extra").unwrap().only_in_scripts());
        assert!(!get("needed").unwrap().only_in_scripts());
        assert!(!get("base").unwrap().only_in_scripts());
        assert!(get("deeper").is_none());
    }

    #[test]
    fn direct_transitive_missing_and_modio() {
        let t = tempfile::tempdir().unwrap();
        let mods = t.path().join("mods");
        let hub = t.path().join("hub");
        // The edited repaint: declares base_bus, uses base_bus and textures_pack,
        // and names mod.io mod 777 in modinfo.json.
        let me = mods.join("my_repaint");
        make_mod(&me, "my_repaint", &["base_bus", "gone_mod"]);
        write(
            &me.join("content/vehicle/bus/a.mdl"),
            r#"function data() return { m = "base_bus::/vehicle/bus/a.msh", t = "textures_pack::/t.dds", own = "my_repaint::/x" } end"#,
        );
        write(
            &me.join("_metadata/modinfo.json"),
            r#"{ "name": "Mine", "dependencies": ["777", 888] }"#,
        );
        // base_bus is in the Mod Hub as mod.io 777 and needs lib_core.
        let bb = hub.join("777");
        make_mod(&bb, "base_bus", &["lib_core"]);
        write(
            &bb.join("_metadata/modinfo.json"),
            r#"{ "name": "Base Bus" }"#,
        );
        // textures_pack and lib_core are in the mods folder.
        make_mod(&mods.join("textures_pack"), "textures_pack", &[]);
        make_mod(&mods.join("lib_core"), "lib_core", &[]);

        let mut ws = Workspace::new(&me);
        ws.add_mods_dir(&mods);
        ws.add_hub_dir(&hub);
        assert_eq!(ws.modio_ids["base_bus"], "777");
        let deps = find(&ws, &hub_index(std::slice::from_ref(&hub)));
        let get = |id: &str| deps.iter().find(|d| d.mod_id == id).unwrap();

        let bb = get("base_bus");
        assert!(bb.declared && bb.declared_modio && bb.found());
        assert_eq!(bb.modio_id.as_deref(), Some("777"));
        assert_eq!(bb.name.as_deref(), Some("Base Bus"));
        assert_eq!(bb.used_by, vec!["vehicle/bus/a.mdl"]);
        assert!(bb.via.is_none());

        let tp = get("textures_pack");
        assert!(!tp.declared && tp.found() && !tp.used_by.is_empty());

        let gone = get("gone_mod");
        assert!(!gone.found());
        assert_eq!(gone.url.as_deref(), Some("https://x/gone_mod"));

        let lib = get("lib_core");
        assert_eq!(lib.via.as_deref(), Some("base_bus"));
        assert!(lib.found());

        // mod.io 888 isn't installed: listed by its mod.io id.
        let m888 = deps
            .iter()
            .find(|d| d.modio_id.as_deref() == Some("888"))
            .unwrap();
        assert!(m888.mod_id.is_empty() && !m888.found());
        // The mod itself is never its own dependency.
        assert!(deps.iter().all(|d| d.mod_id != "my_repaint"));
    }
}
