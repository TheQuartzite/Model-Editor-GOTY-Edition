//! Settings, saved to `~/.config/tf3-model-editor/config.json`, and the state
//! folders (autosave, backups, crash logs) under `~/.local/state/tf3-model-editor/`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The TF3 install folder (contains `base/content`).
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
    /// Where exported mods go, e.g. the staging area.
    pub export_dir: Option<PathBuf>,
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
    /// You said "Not now" to adding the AppImage to the app menu.
    pub app_menu_declined: bool,
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
        .unwrap_or_else(std::env::temp_dir)
        .join("tf3-model-editor")
}

pub fn config_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("config.json")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state")
}

pub fn autosave_path() -> PathBuf {
    state_dir().join("autosave").join("livery-wizard.json")
}

pub fn backup_dir() -> PathBuf {
    state_dir().join("backups")
}

impl Config {
    pub fn load() -> Self {
        Self::load_from(&config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let mut cfg: Config = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if cfg.game_dir.is_none() {
            cfg.game_dir = detect_game_dir();
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if cfg.mods_dirs.is_empty() {
            if let Some(h) = &home {
                cfg.mods_dirs = tf3_formats::modio::detect_local_mods_dirs(h);
            }
            if let Some(g) = &cfg.game_dir {
                let mods = g.join("mods");
                if mods.is_dir() {
                    cfg.mods_dirs.push(mods);
                }
            }
        }
        cfg.adopt_staging_from_mods_dirs();
        if cfg.hub_dirs.is_empty() {
            if let Some(h) = &home {
                cfg.hub_dirs = tf3_formats::modio::detect_dirs(h);
            }
        }
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&config_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).expect("config always serializes");
        tf3_formats::write::write_atomic(path, text.as_bytes())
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
        let home = std::env::var_os("HOME")?;
        tf3_formats::modio::detect_staging_dirs(Path::new(&home))
            .into_iter()
            .find(ok)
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

/// Look in the usual Steam locations on Linux (native and Flatpak Steam).
pub fn detect_game_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    for root in tf3_formats::modio::steam_roots(&home) {
        for name in ["Transport Fever 3", "TransportFever3"] {
            let dir = root.join("steamapps/common").join(name);
            if dir.join("base/content").is_dir() {
                return Some(dir);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn staging_area_is_never_in_the_game() {
        let c = Config {
            game_dir: Some("/g/TF3".into()),
            staging_dir: Some("/g/TF3/mods".into()),
            ..Default::default()
        };
        assert_ne!(c.staging_area(), Some(PathBuf::from("/g/TF3/mods")));
    }
}
