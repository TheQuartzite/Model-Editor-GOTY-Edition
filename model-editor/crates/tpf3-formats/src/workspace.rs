//! Finding files: the mod being edited, the base game, and other installed mods.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::archive::Extracted;
use crate::path::{Resolved, Scope};

/// `root/rel`, matching each folder and file name without regard to case.
/// A `.dds` may also turn up as a `.tga` of the same name, and the other way round.
pub fn find_ignoring_case(root: &Path, rel: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    let mut at = root.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let want = part.to_ascii_lowercase();
        let swapped = if last {
            want.strip_suffix(".dds")
                .map(|s| format!("{s}.tga"))
                .or_else(|| want.strip_suffix(".tga").map(|s| format!("{s}.dds")))
        } else {
            None
        };
        let mut found = None;
        let mut alt = None;
        for e in fs::read_dir(&at).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name == want {
                found = Some(e.path());
                break;
            }
            if swapped.as_deref() == Some(name.as_str()) {
                alt = Some(e.path());
            }
        }
        at = found.or(alt)?;
    }
    (at.is_file()).then_some(at)
}

/// The dirt and rust textures the game gives every vehicle. Its own materials name
/// them, and so does nearly every mod's.
const GAME_DEFAULT_TEXTURES: [&str; 4] = [
    "vehicle/shared/mat/tex/dirt_albedo.dds",
    "vehicle/shared/mat/tex/dirt_normal.dds",
    "vehicle/shared/mat/tex/rust_albedo.dds",
    "vehicle/shared/mat/tex/rust_normal.dds",
];

/// A mod folder on disk: `mod.json`, `_metadata/`, `content/`.
#[derive(Debug, Clone)]
pub struct ModFolder {
    pub root: PathBuf,
}

impl ModFolder {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        ModFolder { root: root.into() }
    }
    pub fn content_dir(&self) -> PathBuf {
        self.root.join("content")
    }
    pub fn mod_json_path(&self) -> PathBuf {
        self.root.join("mod.json")
    }
    pub fn mod_info_path(&self) -> PathBuf {
        self.root.join("_metadata").join("modinfo.json")
    }

    /// The `modId` from `mod.json`, if it can be read.
    pub fn mod_id(&self) -> Option<String> {
        let text = fs::read_to_string(self.mod_json_path()).ok()?;
        let v: serde_json::Value =
            serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        v.get("modId")?.as_str().map(str::to_string)
    }

    /// Every file below `content/`, as `/`-separated paths, sorted.
    pub fn content_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        list_files(&self.content_dir(), "", &mut out);
        out.sort();
        out
    }

    /// Every file below a `content/` folder, not looking into archives.
    pub fn files_in(content: &Path) -> Vec<String> {
        let mut out = Vec::new();
        list_files(content, "", &mut out);
        out
    }
}

fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        match e.file_type() {
            Ok(t) if t.is_dir() => list_files(&e.path(), &rel, out),
            Ok(_) => out.push(rel),
            Err(_) => {}
        }
    }
}

/// Where a resolved reference lives on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Found(PathBuf),
    Missing(PathBuf),
    /// We can't check it, e.g. the game folder wasn't given.
    Unknown(String),
}

/// The mod being edited plus everything it may point into.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub current: ModFolder,
    pub current_id: Option<String>,
    /// The base game's `content/` folder.
    pub base_content: Option<PathBuf>,
    /// Other mods by `modId` → their `content/` folder.
    pub other_mods: BTreeMap<String, PathBuf>,
    /// The Mod.io numbers of mods in the Mod Hub folder, by `modId`.
    pub modio_ids: BTreeMap<String, String>,
    /// Mods the game itself finds outside the Mod Hub, by `modId` → their folder. Empty if
    /// it isn't known where the game looks.
    pub game_mods: BTreeMap<String, PathBuf>,
    /// Folders of mods that were added.
    pub mods_dirs: Vec<PathBuf>,
    /// Where the game looks for them.
    pub game_dirs: Vec<PathBuf>,
}

impl Workspace {
    pub fn new(mod_root: impl Into<PathBuf>) -> Self {
        let current = ModFolder::new(mod_root);
        let current_id = current.mod_id();
        Workspace {
            current,
            current_id,
            base_content: None,
            other_mods: BTreeMap::new(),
            modio_ids: BTreeMap::new(),
            game_mods: BTreeMap::new(),
            mods_dirs: Vec::new(),
            game_dirs: Vec::new(),
        }
    }

    /// Say where the game looks for mods beside the Mod Hub: its staging area first, then
    /// its folder for mods installed by hand.
    pub fn set_game_mod_dirs(&mut self, dirs: &[PathBuf]) {
        let found = (dirs.iter())
            .filter_map(|d| fs::read_dir(d).ok())
            .flat_map(|d| d.flatten())
            .map(|e| ModFolder::new(e.path()));
        for m in found {
            if let Some(id) = m.mod_id() {
                self.game_mods.entry(id).or_insert(m.root);
            }
        }
        self.game_dirs = dirs.to_vec();
    }

    /// Whether the game finds this mod. `None` if that isn't known.
    pub fn game_sees(&self, id: &str) -> Option<bool> {
        let install = self
            .base_content
            .as_ref()
            .and_then(|c| c.ancestors().nth(2));
        let dlc =
            || (self.other_mods.get(id).zip(install)).is_some_and(|(m, dir)| m.starts_with(dir));
        let hub = || self.modio_ids.contains_key(id);
        (!self.game_dirs.is_empty()).then(|| self.game_mods.contains_key(id) || hub() || dlc())
    }

    /// Point at the game install. Accepts the install folder (containing
    /// `base/content`), the `base` folder, or the `content` folder itself.
    /// Returns false if none of those exist.
    pub fn set_game_dir(&mut self, dir: &Path) -> bool {
        for candidate in [
            dir.join("base").join("content"),
            dir.join("content"),
            dir.to_path_buf(),
        ] {
            if candidate.is_dir() && candidate.file_name().is_some_and(|n| n == "content") {
                // The DLCs are built like mods and their vehicles can be repainted too.
                if let Some(install) = candidate.parent().and_then(Path::parent) {
                    self.add_mods_dir(&install.join("dlcs"));
                }
                self.base_content = Some(candidate);
                return true;
            }
        }
        false
    }

    /// Register every mod found directly inside `dir` (each a folder with a
    /// `mod.json`). Returns how many were found.
    pub fn add_mods_dir(&mut self, dir: &Path) -> usize {
        let mut n = 0;
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        self.mods_dirs.push(dir.to_path_buf());
        for e in entries.flatten() {
            let m = ModFolder::new(e.path());
            if let Some(id) = m.mod_id() {
                self.other_mods.entry(id).or_insert_with(|| m.content_dir());
                n += 1;
            }
        }
        n
    }

    /// Register one mod folder (the one holding `mod.json`). Unlike the folders
    /// above, it replaces a mod with the same id found earlier. Returns its id.
    pub fn add_mod_root(&mut self, root: &Path) -> Option<String> {
        let m = ModFolder::new(root);
        let id = m.mod_id()?;
        self.other_mods.insert(id.clone(), m.content_dir());
        Some(id)
    }

    /// Register every mod in a Mod Hub (mod.io) folder, where each mod sits in a
    /// folder named by its mod.io id, sometimes a level or two further down. Mods
    /// already registered keep their folder, so add your own mods folders first:
    /// then an edited copy wins over the Mod Hub original. Returns how many were found.
    pub fn add_hub_dir(&mut self, dir: &Path) -> usize {
        let mut n = 0;
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        for e in entries.flatten() {
            let Some(root) = crate::modio::find_mod_root(&e.path()) else {
                continue;
            };
            let m = ModFolder::new(root);
            if let Some(id) = m.mod_id() {
                let number = e.file_name().to_string_lossy().into_owned();
                if number.bytes().all(|b| b.is_ascii_digit()) {
                    self.modio_ids.insert(id.clone(), number);
                }
                self.other_mods.entry(id).or_insert_with(|| m.content_dir());
                n += 1;
            }
        }
        n
    }

    pub fn content_root(&self, scope: &Scope) -> Result<PathBuf, String> {
        match scope {
            Scope::Current => Ok(self.current.content_dir()),
            Scope::Mod(id) if self.current_id.as_deref() == Some(id) => {
                Ok(self.current.content_dir())
            }
            Scope::BaseGame => self.base_content.clone().ok_or_else(|| {
                "the game folder isn't set, so base-game files can't be checked".to_string()
            }),
            Scope::Mod(id) => self
                .other_mods
                .get(id)
                .cloned()
                .ok_or_else(|| format!("mod '{id}' wasn't found in the mod folders given")),
        }
    }

    /// Find a file on disk. A file that is only inside one of the game's `.zip`
    /// archives is unpacked into the cache first (see [`crate::archive`]).
    pub fn locate(&self, r: &Resolved) -> Location {
        match self.content_root(&r.scope) {
            Ok(root) => {
                let p = root.join(&r.content_path);
                if p.is_file() {
                    return Location::Found(p);
                }
                match crate::archive::extract(&root, &r.content_path) {
                    Extracted::File(x) => Location::Found(x),
                    Extracted::NotPacked => Location::Missing(p),
                    Extracted::Failed(why) => Location::Unknown(why),
                }
            }
            Err(why) => Location::Unknown(why),
        }
    }

    /// Like [`Self::locate`], but for a file that wasn't found as written: tries
    /// the same path with different upper/lower case (mods made on Windows often
    /// say `Body.DDS` for `body.dds`), and for a relative texture path the TPF2
    /// layout, where textures sat under `textures/` and materials under
    /// `models/material/`. Returns the file and why it needed this.
    pub fn locate_loosely(
        &self,
        r: &Resolved,
        written_rel: Option<&str>,
    ) -> Option<(PathBuf, &'static str)> {
        let root = self.content_root(&r.scope).ok()?;
        if let Some(p) = find_ignoring_case(&root, &r.content_path) {
            return Some((p, "only with different upper/lower case"));
        }
        if let Some(real) = crate::archive::find_loosely(&root, &r.content_path) {
            if let Extracted::File(p) = crate::archive::extract(&root, &real) {
                return Some((p, "only with different upper/lower case"));
            }
        }
        let written = written_rel?;
        let lower = written.to_ascii_lowercase();
        let tpf2_root = if lower.ends_with(".dds") || lower.ends_with(".tga") {
            "textures"
        } else if lower.ends_with(".mtl") {
            "models/material"
        } else if lower.ends_with(".msh") {
            "models/mesh"
        } else {
            return None;
        };
        let path = format!("{tpf2_root}/{}", written.trim_start_matches('/'));
        let alt = Resolved {
            scope: r.scope.clone(),
            content_path: path.clone(),
        };
        if let Location::Found(p) = self.locate(&alt) {
            return Some((p, "in the TPF2 folder layout"));
        }
        find_ignoring_case(&root, &path).map(|p| (p, "in the TPF2 folder layout"))
    }

    /// Why a base-game file that wasn't found may be there all the same, so that
    /// saying it's missing would be wrong. `None` if it really looks missing.
    pub fn base_file_doubt(&self, r: &Resolved) -> Option<String> {
        let root = self.base_content.as_ref()?;
        if r.scope != Scope::BaseGame {
            return None;
        }
        if GAME_DEFAULT_TEXTURES.contains(&r.content_path.as_str()) {
            return Some(
                "the game's default dirt and rust textures weren't found in the game folder; the game has its own, so this isn't a fault in the mod"
                    .into(),
            );
        }
        // Every kind of content (vehicle/, assets/...) is a folder or an archive in
        // content/. Without it, this install can't tell us anything.
        let top = r.content_path.split('/').next()?;
        if root.join(top).is_dir() || root.join(format!("{top}.zip")).is_file() {
            return None;
        }
        Some(format!(
            "the game folder set in the editor has no {top}/, so it can't be checked whether the game has them"
        ))
    }

    /// Why a file that wasn't found can't be called missing, if there's a reason.
    pub fn lookup_doubt(&self, r: &Resolved) -> Option<String> {
        match self.locate(r) {
            Location::Found(_) => None,
            Location::Missing(_) => self.base_file_doubt(r),
            Location::Unknown(why) => Some(why),
        }
    }

    /// Every content folder this workspace knows, with its scope.
    pub fn roots(&self) -> Vec<(Scope, PathBuf)> {
        std::iter::once((Scope::Current, self.current.content_dir()))
            .chain(self.base_content.clone().map(|c| (Scope::BaseGame, c)))
            .chain(
                self.other_mods
                    .iter()
                    .map(|(id, c)| (Scope::Mod(id.clone()), c.clone())),
            )
            .filter(|(_, c)| !c.as_os_str().is_empty() && c != Path::new("content"))
            .collect()
    }

    /// Which mod (or the base game) a file on disk belongs to, and its content
    /// path. Files unpacked from an archive count as their original location.
    pub fn resolve_file(&self, file: &Path) -> Option<Resolved> {
        let found = |scope: Scope, rel: &Path| Resolved {
            scope,
            content_path: rel.to_string_lossy().replace('\\', "/"),
        };
        // Most files are the open mod's own. This is asked often, so the other
        // mods, of which there can be hundreds, are only gone through if needed.
        let own = self.current.content_dir();
        if own != Path::new("content") {
            if let Ok(rel) = file.strip_prefix(&own) {
                return Some(found(Scope::Current, rel));
            }
        }
        let cache = crate::archive::cache_dir();
        let unpacked = file.starts_with(&cache);
        for (scope, root) in self.roots() {
            if let Ok(rel) = file.strip_prefix(&root) {
                return Some(found(scope, rel));
            }
            if unpacked {
                let shadow = crate::archive::shadow_root_in(&cache, &root);
                if let Ok(rel) = file.strip_prefix(&shadow) {
                    return Some(found(scope, rel));
                }
            }
        }
        None
    }

    /// True if the scope is this mod, however it's spelled.
    pub fn is_current(&self, scope: &Scope) -> bool {
        match scope {
            Scope::Current => true,
            Scope::Mod(id) => self.current_id.as_deref() == Some(id),
            Scope::BaseGame => false,
        }
    }
}
