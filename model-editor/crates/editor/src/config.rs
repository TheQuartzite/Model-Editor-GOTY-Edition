//! Settings, saved to `~/.config/tpf3-model-editor/config.json`, and the state
//! folders (backups, crash logs) under `~/.local/state/tpf3-model-editor/`.
//! On Windows: `%APPDATA%` and `%LOCALAPPDATA%`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tpf3_formats::publish::Audience;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The TPF3 install folder (contains `base/content`).
    pub game_dir: Option<PathBuf>,
    /// Folders that hold mods (each a folder with mod.json).
    pub mods_dirs: Vec<PathBuf>,
    /// The in-game Mod Hub's mod.io folders. Read only: the game manages them.
    pub hub_dirs: Vec<PathBuf>,
    /// Where you last chose to put copies of Mod Hub mods.
    pub port_dir: Option<PathBuf>,
    /// Single mod folders you pointed the editor at for a missing dependency.
    /// They win over the same mod found anywhere else.
    pub extra_mods: Vec<PathBuf>,
    /// Copies made from the Mod Hub: copy's folder → the original's folder, so an
    /// export can leave out what the copy still shares with the original.
    pub copied_from: BTreeMap<PathBuf, PathBuf>,
    /// The staging area: where the mods you're working on live. New mods (Livery
    /// Wizard, Mod Hub copies) go here first. Empty: see [`Config::staging_area`].
    pub staging_dir: Option<PathBuf>,
    /// The staging area the game itself reads, when it isn't the one above. Empty:
    /// see [`Config::game_staging_area`].
    pub game_staging_dir: Option<PathBuf>,
    /// Where exported mods go, e.g. the staging area.
    pub export_dir: Option<PathBuf>,
    /// Mod folder → who the mod is meant for, once chosen.
    pub meant_for: BTreeMap<PathBuf, Audience>,
    /// What was chosen last, for mods without a choice of their own.
    pub meant_for_new: Audience,
    /// Your name, credited as creator in new mods.
    pub author: String,
    /// Command that opens a texture in the art app; the file path is added at the end.
    pub art_app: String,
    /// Command id → shortcut text, e.g. "command_menu" → "Ctrl+K". Missing ids use defaults.
    pub keybindings: BTreeMap<String, String>,
    /// The newest crash log the user has already been told about.
    pub last_seen_crash: Option<PathBuf>,
    /// Recently opened models, newest first.
    pub recent: Vec<PathBuf>,
    /// Decal sheets you opened, newest first.
    pub decal_sheets: Vec<PathBuf>,
    /// You said "Not now" to adding the AppImage to the app menu.
    pub app_menu_declined: bool,
    /// The first-start animation and set-up have been shown. Settings saved before
    /// they existed count as set up.
    #[serde(default = "yes")]
    pub welcomed: bool,
    /// Settings › Embellishments. The wireframe phase has its own setting with the
    /// 3D preview's.
    pub embellishments: crate::theme::Motion,
    /// Settings › Discord.
    pub discord: discord::Options,
    /// Settings › Touch.
    pub touch: crate::theme::touch::Options,
}

fn yes() -> bool {
    true
}

fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn app_dir(base: Option<PathBuf>) -> PathBuf {
    platform::model_editor_dir(&base.unwrap_or_else(std::env::temp_dir))
}

pub fn config_path() -> PathBuf {
    app_dir(platform::config_dir()).join("config.json")
}

pub fn state_dir() -> PathBuf {
    app_dir(platform::state_dir())
}

pub fn backup_dir() -> PathBuf {
    state_dir().join("backups")
}

/// Where the Model Splicer keeps its clipboard, a folder for each piece.
pub fn clipboard_dir() -> PathBuf {
    state_dir().join("clipboard")
}

impl Config {
    pub fn load() -> Self {
        let mut cfg = Self::load_from(&config_path());
        // An older version that never saved its settings still leaves other files
        // behind (view options, crash logs, unpacked archives). That makes this an
        // update, not a first install.
        cfg.welcomed |= [
            platform::config_dir(),
            platform::state_dir(),
            platform::cache_dir(),
        ]
        .into_iter()
        .any(|d| app_dir(d).exists());
        cfg
    }

    pub fn load_from(path: &Path) -> Self {
        let mut cfg: Config = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        cfg.follow_unpacked_files();
        cfg.fill_gaps();
        cfg
    }

    /// Recently opened models from the game's archives lie in the editor's cache
    /// folder, whose name changed after 0.5.36.
    fn follow_unpacked_files(&mut self) {
        let Some(cache) = platform::cache_dir() else {
            return;
        };
        let old = cache.join(platform::MODEL_EDITOR_OLD);
        let new = app_dir(Some(cache));
        for p in &mut self.recent {
            if let Ok(rest) = p.strip_prefix(&old) {
                *p = new.join(rest);
            }
        }
    }

    /// Look for every folder that isn't set yet.
    fn fill_gaps(&mut self) {
        if self.game_dir.is_none() {
            self.game_dir = platform::home().and_then(|h| tpf3_formats::modio::detect_game_dir(&h));
        }
        let home = platform::home();
        if self.mods_dirs.is_empty() {
            if let Some(h) = &home {
                self.mods_dirs = tpf3_formats::modio::detect_local_mods_dirs(h);
            }
            if let Some(g) = &self.game_dir {
                let mods = g.join("mods");
                if mods.is_dir() {
                    self.mods_dirs.push(mods);
                }
            }
        }
        self.adopt_staging_from_mods_dirs();
        if self.hub_dirs.is_empty() {
            if let Some(h) = &home {
                self.hub_dirs = tpf3_formats::modio::detect_dirs(h);
            }
        }
    }

    /// The first start's "Auto": look for folders again, and for a staging area in
    /// Documents too. One you made yourself wins over Steam's own.
    pub fn look_for_folders(&mut self) {
        self.fill_gaps();
        if self.staging_dir.is_none() {
            self.staging_dir = platform::home()
                .into_iter()
                .flat_map(|h| tpf3_formats::modio::own_staging_dirs(&h))
                .find(|d| !self.protected_dirs().iter().any(|p| d.starts_with(p)));
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&config_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).expect("config always serializes");
        tpf3_formats::write::write_atomic(path, text.as_bytes())
    }

    /// Folders nothing may ever be written into: the game install and the Mod Hub.
    /// The staging area: the one set in Settings; else a mods folder named like
    /// one (e.g. `~/Documents/tpf3/staging_area`); else Steam's
    /// `userdata/<account>/3493540/local/staging_area`, if it exists. Never a
    /// folder that doesn't exist, and never one inside the game or Mod Hub folder.
    pub fn staging_area(&self) -> Option<PathBuf> {
        let protected = self.protected_dirs();
        let ok = |d: &PathBuf| !protected.iter().any(|p| d.starts_with(p));
        if let Some(d) = self.staging_dir.as_ref().filter(|d| ok(d)) {
            return Some(d.clone());
        }
        let named = self.mods_dirs.iter().find(|d| {
            ok(d)
                && d.file_name()
                    .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("staging"))
        });
        if let Some(d) = named {
            return Some(d.clone());
        }
        tpf3_formats::modio::detect_staging_dirs(&platform::home()?)
            .into_iter()
            .find(ok)
    }

    /// The staging area the game reads, if you work in another one: the one set in
    /// Settings, else Steam's own if there's just one. With several Steam accounts it
    /// has to be chosen.
    pub fn game_staging_area(&self) -> Option<PathBuf> {
        let set = self.game_staging_dir.clone();
        let found = match (set, self.game_staging_choices().as_slice()) {
            (Some(d), _) => d,
            (None, [only]) => only.clone(),
            _ => return None,
        };
        let own = self.staging_area().is_some_and(|s| same_folder(&s, &found));
        let protected = tpf3_formats::write::is_protected(&found, &self.protected_dirs());
        (!own && !protected).then_some(found)
    }

    /// Where the game looks for mods beside the Mod Hub: its staging area, and the folder
    /// next to it for mods installed by hand. Empty if that isn't known.
    pub fn game_mod_dirs(&self) -> Vec<PathBuf> {
        let steam = || {
            platform::home()
                .map(|h| tpf3_formats::modio::detect_staging_dirs(&h))
                .unwrap_or_default()
        };
        // Your own staging area may be the very one the game reads.
        let own = || {
            self.staging_area()
                .filter(|s| steam().iter().any(|d| same_folder(d, s)))
        };
        let Some(staging) = self.game_staging_area().or_else(own) else {
            return Vec::new();
        };
        let by_hand = staging.with_file_name("mods");
        vec![staging, by_hand]
    }

    /// Steam's staging areas on this computer, one per account, without your own.
    pub fn game_staging_choices(&self) -> Vec<PathBuf> {
        let own = self.staging_area();
        platform::home()
            .map(|h| tpf3_formats::modio::detect_staging_dirs(&h))
            .unwrap_or_default()
            .into_iter()
            .filter(|d| !own.as_ref().is_some_and(|s| same_folder(s, d)))
            .collect()
    }

    /// Before the staging area had its own setting, people added it as a mods
    /// folder. Move such a folder (named like `staging_area`) into the setting.
    pub fn adopt_staging_from_mods_dirs(&mut self) {
        if self.staging_dir.is_some() {
            return;
        }
        let i = self.mods_dirs.iter().position(|d| {
            d.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("staging"))
        });
        if let Some(i) = i {
            self.staging_dir = Some(self.mods_dirs.remove(i));
        }
    }

    /// Who the mod in `root` is meant for.
    pub fn audience(&self, root: &Path) -> Audience {
        (self.meant_for.get(root).copied()).unwrap_or(self.meant_for_new)
    }

    /// Remember who the mod in `root` is meant for, and suggest it for the next one.
    pub fn set_audience(&mut self, root: &Path, to: Audience) {
        self.meant_for.insert(root.to_path_buf(), to);
        self.meant_for_new = to;
    }

    pub fn protected_dirs(&self) -> Vec<PathBuf> {
        self.game_dir
            .iter()
            .chain(self.hub_dirs.iter())
            .cloned()
            .collect()
    }

    pub fn add_recent(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_first_start_is_welcomed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        assert!(!Config::load_from(&path).welcomed);
        std::fs::write(&path, r#"{"author": "Quarter"}"#).unwrap();
        assert!(Config::load_from(&path).welcomed);
    }

    #[test]
    fn round_trips_and_keeps_recent_short() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c/config.json");
        let mut c = Config {
            author: "Quarter".into(),
            ..Default::default()
        };
        for i in 0..12 {
            c.add_recent(Path::new(&format!("/m/{i}.mdl")));
        }
        c.add_recent(Path::new("/m/3.mdl"));
        assert_eq!(c.recent.len(), 10);
        assert_eq!(c.recent[0], Path::new("/m/3.mdl"));
        c.save_to(&path).unwrap();
        let back = Config::load_from(&path);
        assert_eq!(back.author, "Quarter");
        assert_eq!(back.recent, c.recent);
    }
}

#[cfg(test)]
mod staging_tests {
    use super::*;

    #[test]
    fn staging_folder_moves_out_of_mods_folders() {
        let mut c = Config {
            game_dir: Some("/g/Transport Fever 3".into()),
            mods_dirs: vec![
                "/g/Transport Fever 3/mods".into(),
                "/home/q/Documents/tpf3/staging_area".into(),
            ],
            ..Default::default()
        };
        c.adopt_staging_from_mods_dirs();
        assert_eq!(
            c.staging_dir,
            Some(PathBuf::from("/home/q/Documents/tpf3/staging_area"))
        );
        assert_eq!(
            c.mods_dirs,
            vec![PathBuf::from("/g/Transport Fever 3/mods")]
        );
        assert_eq!(c.staging_area(), c.staging_dir);
    }

    #[test]
    fn the_games_staging_area_is_another_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (own, game) = (dir.path().join("own"), dir.path().join("game"));
        let mut c = Config {
            staging_dir: Some(own.clone()),
            game_staging_dir: Some(game.clone()),
            ..Default::default()
        };
        assert_eq!(c.game_staging_area(), Some(game.clone()));
        c.game_dir = Some(game);
        assert_eq!(c.game_staging_area(), None);
        c.game_staging_dir = Some(own);
        assert_eq!(c.game_staging_area(), None);
    }

    #[test]
    fn staging_area_is_never_in_the_game() {
        let c = Config {
            game_dir: Some("/g/TPF3".into()),
            staging_dir: Some("/g/TPF3/mods".into()),
            ..Default::default()
        };
        assert_ne!(c.staging_area(), Some(PathBuf::from("/g/TPF3/mods")));
    }
}
