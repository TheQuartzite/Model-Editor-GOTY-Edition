//! Mods installed through TPF3's in-game Mod Hub, which uses mod.io.
//!
//! The Mod Hub keeps its downloads in a folder of its own, one folder per mod.io mod
//! (named by the mod.io id), separate from the manual mods folder. The game owns that
//! folder: it updates and deletes mods there, so the editor only ever *reads* it.
//! To change one of those mods, [`plan_port`] + [`port`] copy it into your own mods
//! folder first.
//!
//! Where the folder is (TPF3 wiki, "Game File Locations", and the mod.io SDK):
//!
//! | Setup | Folder |
//! |---|---|
//! | Native Linux build | `~/mod.io/common/10640/mods/` |
//! | Older mod.io SDK layout | `~/mod.io/10640/mods/` |
//! | Flatpak Steam (home is redirected) | `~/.var/app/com.valvesoftware.Steam/mod.io/...` |
//! | Windows | `C:\Users\Public\mod.io\10640\mods\` |
//! | Windows build under Proton | `<steam>/steamapps/compatdata/3493540/pfx/drive_c/users/Public/mod.io/10640/mods/` |
//!
//! 10640 is TPF3's game id on mod.io and 3493540 its Steam app id.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::livery::list_vehicle_models;
use crate::workspace::ModFolder;

/// TPF3's game id on mod.io.
pub const MODIO_GAME_ID: &str = "10640";
/// TPF3's Steam app id.
pub const STEAM_APP_ID: &str = "3493540";

/// Where Steam itself may be. On Linux: native, the `~/.steam` link, and Flatpak
/// Steam. On Windows: where the registry says, then the usual folder.
#[cfg(not(windows))]
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
    ]
}

#[cfg(windows)]
pub fn steam_roots(_home: &Path) -> Vec<PathBuf> {
    let set = platform::registry::user_string(r"Software\Valve\Steam", "SteamPath");
    // The registry has it with forward slashes.
    let mut out: Vec<PathBuf> = set
        .map(|p| PathBuf::from(p.replace('/', "\\")))
        .into_iter()
        .collect();
    if let Some(p) = platform::env_dir("ProgramFiles(x86)") {
        out.push(p.join("Steam"));
    }
    out
}

/// The game's own data folder for copies that aren't from Steam (GOG, Epic).
fn non_steam_userdata(home: &Path) -> PathBuf {
    let base = if cfg!(windows) {
        platform::config_dir()
    } else {
        None
    };
    base.unwrap_or_else(|| home.join(".local/share"))
        .join("Transport Fever 3")
}

/// Every Steam library: Steam's own folder and the ones added on other drives,
/// which Steam lists in `steamapps/libraryfolders.vdf`.
pub fn steam_libraries(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in steam_roots(home) {
        let listed = fs::read_to_string(root.join("steamapps/libraryfolders.vdf"))
            .map(|t| library_paths(&t))
            .unwrap_or_default();
        for d in std::iter::once(root).chain(listed) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// The `"path"  "D:\\Games\\Steam"` lines of a `libraryfolders.vdf`.
fn library_paths(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| {
            let value = l.trim().strip_prefix("\"path\"")?.trim();
            let value = value.strip_prefix('"')?.strip_suffix('"')?;
            Some(PathBuf::from(value.replace("\\\\", "\\")))
        })
        .collect()
}

/// The TPF3 install folder, looked for in every Steam library and, on Windows,
/// where GOG and Epic install games by default.
pub fn detect_game_dir(home: &Path) -> Option<PathBuf> {
    let mut parents: Vec<PathBuf> = steam_libraries(home)
        .into_iter()
        .map(|l| l.join("steamapps").join("common"))
        .collect();
    if cfg!(windows) {
        parents.push(PathBuf::from(r"C:\GOG Games"));
        for (var, sub) in [
            ("ProgramFiles(x86)", r"GOG Galaxy\Games"),
            ("ProgramFiles", "Epic Games"),
        ] {
            parents.extend(platform::env_dir(var).map(|p| p.join(sub)));
        }
    }
    parents
        .iter()
        .flat_map(|p| ["Transport Fever 3", "TransportFever3"].map(|n| p.join(n)))
        .find(|d| d.join("base/content").is_dir())
}

/// Every place the Mod Hub folder may be, most likely first. They may not exist.
pub fn candidate_dirs(home: &Path) -> Vec<PathBuf> {
    let flatpak_home = home.join(".var/app/com.valvesoftware.Steam");
    let mut out = Vec::new();
    if cfg!(windows) {
        let public = platform::env_dir("PUBLIC").unwrap_or_else(|| r"C:\Users\Public".into());
        for h in [public.as_path(), home] {
            out.push(h.join("mod.io").join(MODIO_GAME_ID).join("mods"));
            let common = h.join("mod.io").join("common");
            out.push(common.join(MODIO_GAME_ID).join("mods"));
        }
        return out;
    }
    for h in [home, flatpak_home.as_path()] {
        out.push(h.join("mod.io/common").join(MODIO_GAME_ID).join("mods"));
        out.push(h.join("mod.io").join(MODIO_GAME_ID).join("mods"));
        out.push(
            h.join(".local/share/mod.io")
                .join(MODIO_GAME_ID)
                .join("mods"),
        );
    }
    for root in steam_roots(home) {
        out.push(
            root.join("steamapps/compatdata")
                .join(STEAM_APP_ID)
                .join("pfx/drive_c/users/Public/mod.io")
                .join(MODIO_GAME_ID)
                .join("mods"),
        );
    }
    out
}

/// The Mod Hub folders that exist on this machine, without duplicates (the
/// `~/.steam/steam` link often points at `~/.local/share/Steam`).
pub fn detect_dirs(home: &Path) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for d in candidate_dirs(home) {
        if !d.is_dir() {
            continue;
        }
        let real = fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
        if !seen.contains(&real) {
            seen.push(real);
            out.push(d);
        }
    }
    out
}

/// The manual mods folders TPF3 reads for Steam players:
/// `<steam>/userdata/<account>/3493540/local/mods`, one per Steam account that has
/// played TPF3. Also the GOG and Epic folder, `~/.local/share/Transport Fever 3/mods`
/// (`%APPDATA%\Transport Fever 3\mods` on Windows).
pub fn detect_local_mods_dirs(home: &Path) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    let mut push = |d: PathBuf| {
        if d.is_dir() {
            let real = fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
            if !seen.contains(&real) {
                seen.push(real);
                out.push(d);
            }
        }
    };
    for root in steam_roots(home) {
        let Ok(accounts) = fs::read_dir(root.join("userdata")) else {
            continue;
        };
        let mut accounts: Vec<PathBuf> = accounts.flatten().map(|e| e.path()).collect();
        accounts.sort();
        for acc in accounts {
            push(acc.join(STEAM_APP_ID).join("local").join("mods"));
        }
    }
    push(non_steam_userdata(home).join("mods"));
    out
}

/// One mod from the Mod Hub folder.
#[derive(Debug, Clone, PartialEq)]
pub struct HubMod {
    /// The mod.io id (the folder name under `mods/`).
    pub modio_id: String,
    /// The TPF3 mod folder: the one holding `mod.json`.
    pub root: PathBuf,
    /// `modId` from `mod.json`.
    pub mod_id: String,
    /// `name` from `_metadata/modinfo.json`, if there is one.
    pub name: Option<String>,
    /// Vehicle models (`vehicle/**.mdl`) it has, as content paths.
    pub vehicles: Vec<String>,
}

impl HubMod {
    /// What to show in lists: the name, else the modId.
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.mod_id)
    }
}

/// The TPF3 mod folder inside one Mod Hub entry. mod.io unpacks the uploaded zip
/// as it is, so `mod.json` can be right there or one or two folders down.
pub fn find_mod_root(entry: &Path) -> Option<PathBuf> {
    fn search(dir: &Path, depth: usize) -> Option<PathBuf> {
        if dir.join("mod.json").is_file() {
            return Some(dir.to_path_buf());
        }
        if depth == 0 {
            return None;
        }
        let mut subdirs: Vec<PathBuf> = fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        subdirs.into_iter().find_map(|d| search(&d, depth - 1))
    }
    search(entry, 2)
}

/// What to call a mod folder in lists: the name in `_metadata/modinfo.json`, else
/// the `modId` when the folder is only a number (a Mod Hub download), else the
/// folder's own name.
pub fn display_name(root: &Path) -> String {
    if let Some(n) = read_name(root) {
        return n;
    }
    let folder = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if folder.chars().all(|c| c.is_ascii_digit()) {
        if let Some(id) = ModFolder::new(root).mod_id() {
            return id;
        }
    }
    folder
}

/// TPF3's staging area for Steam players, which the game loads mods from and uploads
/// them from: `<steam>/userdata/<account>/3493540/local/staging_area`. Only the
/// ones that exist.
pub fn detect_staging_dirs(home: &Path) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for root in steam_roots(home) {
        let Ok(accounts) = fs::read_dir(root.join("userdata")) else {
            continue;
        };
        let mut accounts: Vec<PathBuf> = accounts.flatten().map(|e| e.path()).collect();
        accounts.sort();
        for acc in accounts {
            let d = acc.join(STEAM_APP_ID).join("local").join("staging_area");
            if d.is_dir() {
                let real = fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
                if !seen.contains(&real) {
                    seen.push(real);
                    out.push(d);
                }
            }
        }
    }
    let gog = non_steam_userdata(home).join("staging_area");
    if gog.is_dir() {
        out.push(gog);
    }
    out
}

/// Folders named `staging_area` that people make for themselves: in home, in
/// Documents, or one folder further down (`~/Documents/tpf3/staging_area`).
pub fn own_staging_dirs(home: &Path) -> Vec<PathBuf> {
    let docs = home.join("Documents");
    let mut parents = vec![docs.clone(), home.to_path_buf()];
    let mut inside: Vec<PathBuf> = fs::read_dir(&docs)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    inside.sort();
    parents.extend(inside);
    parents
        .into_iter()
        .map(|p| p.join("staging_area"))
        .filter(|p| p.is_dir())
        .collect()
}

fn read_name(root: &Path) -> Option<String> {
    let text = fs::read_to_string(ModFolder::new(root).mod_info_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("name")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Every mod in a Mod Hub folder, sorted by name. Entries without a readable
/// `mod.json` (half-finished downloads, temp folders) are skipped.
pub fn scan(dir: &Path) -> Vec<HubMod> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<HubMod> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let root = find_mod_root(&e.path())?;
            let mod_id = ModFolder::new(&root).mod_id()?;
            Some(HubMod {
                modio_id: e.file_name().to_string_lossy().into_owned(),
                name: read_name(&root),
                vehicles: list_vehicle_models(&root.join("content")),
                root,
                mod_id,
            })
        })
        .collect();
    out.sort_by_key(|m| m.title().to_lowercase());
    out
}

/// How to copy a Mod Hub mod into your own mods folder.
#[derive(Debug, Clone, PartialEq)]
pub struct PortOptions {
    /// Your mods folder; the copy goes in a new folder inside it.
    pub dest_mods_dir: PathBuf,
    /// The copy's `modId`. Same as the original means the copy replaces it in game
    /// (turn the Mod Hub one off, or the game sees the same mod twice).
    pub new_mod_id: String,
}

/// What [`port`] will do, for showing before anything is written.
#[derive(Debug, Clone, PartialEq)]
pub struct PortPlan {
    pub source: PathBuf,
    pub dest: PathBuf,
    pub old_mod_id: String,
    pub new_mod_id: String,
    pub files: usize,
    pub bytes: u64,
    /// `.mdl`/`.mtl`/`.lua`/`.json` files whose `old_id::` references will be
    /// changed to `new_id::` (empty when the id is kept).
    pub rewrites: Vec<PathBuf>,
    /// Things to know; none of them stop the copy.
    pub notes: Vec<String>,
}

/// The suggested id for a copy you can edit, e.g. `bus_pack` → `bus_pack_local`.
pub fn suggest_local_id(mod_id: &str) -> String {
    format!("{mod_id}_local")
}

/// Work out a copy without writing anything. Fails if the id is invalid or the
/// destination folder already exists.
pub fn plan_port(m: &HubMod, opts: &PortOptions) -> Result<PortPlan, String> {
    let new_id = opts.new_mod_id.trim();
    if !crate::names::is_valid_mod_id(new_id) {
        return Err(format!(
            "'{new_id}' isn't a valid mod id: use only a-z, 0-9 and _"
        ));
    }
    if !opts.dest_mods_dir.is_dir() {
        return Err(format!(
            "the mods folder {} doesn't exist",
            opts.dest_mods_dir.display()
        ));
    }
    let dest = opts.dest_mods_dir.join(new_id);
    if dest.exists() {
        return Err(format!(
            "{} already exists: pick another mod id, or delete that folder first",
            dest.display()
        ));
    }
    if dest.starts_with(&m.root) || m.root.starts_with(&dest) {
        return Err("the copy can't go inside the original".into());
    }
    let mut files = 0;
    let mut bytes = 0;
    let mut rewrites = Vec::new();
    let renaming = new_id != m.mod_id;
    walk(&m.root, &mut |p| {
        files += 1;
        bytes += fs::metadata(p).map(|md| md.len()).unwrap_or(0);
        if renaming && is_text_file(p) {
            if let Ok(t) = fs::read_to_string(p) {
                if replace_scope(&t, &m.mod_id, new_id).is_some() {
                    rewrites.push(p.strip_prefix(&m.root).unwrap_or(p).to_path_buf());
                }
            }
        }
    })
    .map_err(|e| format!("couldn't read {}: {e}", m.root.display()))?;
    let mut notes = Vec::new();
    if renaming {
        notes.push(format!(
            "The copy is a separate mod, '{new_id}'. It can be on in game alongside the Mod Hub original."
        ));
        if !rewrites.is_empty() {
            notes.push(format!(
                "{} file(s) refer to '{}::' paths; those will say '{new_id}::' so the copy uses its own files.",
                rewrites.len(),
                m.mod_id
            ));
        }
    } else {
        notes.push(format!(
            "The copy keeps the id '{}'. Turn the Mod Hub original off in game, or the game sees the same mod twice.",
            m.mod_id
        ));
    }
    notes.push(
        "The Mod Hub folder itself is never changed. Updates from the Mod Hub won't reach the copy.".into(),
    );
    Ok(PortPlan {
        source: m.root.clone(),
        dest,
        old_mod_id: m.mod_id.clone(),
        new_mod_id: new_id.to_string(),
        files,
        bytes,
        rewrites,
        notes,
    })
}

/// Copy the mod as planned. Files go into a hidden temporary folder first, which is
/// renamed into place at the end, so a failed copy never leaves half a mod behind.
/// Returns the new mod folder.
pub fn port(plan: &PortPlan) -> Result<PathBuf, String> {
    if plan.dest.exists() {
        return Err(format!("{} already exists", plan.dest.display()));
    }
    let parent = plan
        .dest
        .parent()
        .ok_or("the destination has no parent folder")?;
    let tmp = parent.join(format!(
        ".{}.copying-{}",
        plan.new_mod_id,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let result = copy_into(plan, &tmp).and_then(|()| {
        fs::rename(&tmp, &plan.dest).map_err(|e| format!("couldn't move the copy into place: {e}"))
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result.map(|()| plan.dest.clone())
}

fn copy_into(plan: &PortPlan, tmp: &Path) -> Result<(), String> {
    let renaming = plan.new_mod_id != plan.old_mod_id;
    let mut err = None;
    walk(&plan.source, &mut |src| {
        if err.is_some() {
            return;
        }
        let rel = src.strip_prefix(&plan.source).unwrap_or(src);
        let dst = tmp.join(rel);
        let r = (|| -> io::Result<()> {
            if let Some(d) = dst.parent() {
                fs::create_dir_all(d)?;
            }
            if renaming && is_text_file(src) {
                if let Ok(t) = fs::read_to_string(src) {
                    let mut out = replace_scope(&t, &plan.old_mod_id, &plan.new_mod_id);
                    if rel == Path::new("mod.json") {
                        out = Some(set_mod_id(out.as_deref().unwrap_or(&t), &plan.new_mod_id)?);
                    }
                    if let Some(o) = out {
                        return fs::write(&dst, o);
                    }
                }
            }
            fs::copy(src, &dst).map(|_| ())
        })();
        if let Err(e) = r {
            err = Some(format!("couldn't copy {}: {e}", src.display()));
        }
    })
    .map_err(|e| format!("couldn't read {}: {e}", plan.source.display()))?;
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Change `modId` in a `mod.json`, keeping every other field and their order.
fn set_mod_id(text: &str, id: &str) -> io::Result<String> {
    let mut v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Some(o) = v.as_object_mut() {
        o.insert("modId".into(), serde_json::Value::String(id.into()));
    }
    let mut s = serde_json::to_string_pretty(&v).expect("JSON value always serializes");
    s.push('\n');
    Ok(s)
}

fn is_text_file(p: &Path) -> bool {
    crate::deps::is_text_kind(&p.to_string_lossy())
}

/// Replace every `old::` path prefix with `new::`, only where `old` is the whole id
/// (so `bus::` inside `my_bus::` is left alone). None if there was nothing to change.
pub fn replace_scope(text: &str, old: &str, new: &str) -> Option<String> {
    let needle = format!("{old}::");
    let is_id_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut changed = false;
    while let Some(i) = rest.find(&needle) {
        let prev = if i > 0 {
            rest[..i].chars().last()
        } else {
            out.chars().last()
        };
        out.push_str(&rest[..i]);
        if prev.is_some_and(is_id_char) {
            out.push_str(&needle);
        } else {
            out.push_str(new);
            out.push_str("::");
            changed = true;
        }
        rest = &rest[i + needle.len()..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// Visit every file below `dir` (not following links to folders), sorted.
fn walk(dir: &Path, f: &mut dyn FnMut(&Path)) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let t = e.file_type()?;
        if t.is_dir() {
            walk(&e.path(), f)?;
        } else {
            f(&e.path());
        }
    }
    Ok(())
}

/// "12.3 MB" and so on.
pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    /// A Mod Hub folder with one mod nested a level down, like an unpacked zip.
    fn hub(home: &Path) -> PathBuf {
        let mods = home.join("mod.io/common/10640/mods");
        let m = mods.join("4242/bus_pack_1");
        write(
            &m.join("mod.json"),
            r#"{"modId": "bus_pack", "revision": 3, "extra": true}"#,
        );
        write(&m.join("_metadata/modinfo.json"), r#"{"name": "Bus Pack"}"#);
        write(
            &m.join("content/vehicle/bus/a.mdl"),
            "materials = { \"bus_pack::/vehicle/bus/mat/a.mtl\", \"my_bus_pack::/x.mtl\", \"mat/b.mtl\" }",
        );
        write(&m.join("content/vehicle/bus/tex/a.dds"), "DDS bytes");
        // A half-finished download with no mod.json.
        fs::create_dir_all(mods.join("9999")).unwrap();
        mods
    }

    #[test]
    fn display_names_prefer_modinfo_then_mod_id_for_number_folders() {
        let home = tempfile::tempdir().unwrap();
        let mods = hub(home.path());
        assert_eq!(display_name(&mods.join("4242/bus_pack_1")), "Bus Pack");
        let bare = mods.join("6587675");
        write(&bare.join("mod.json"), r#"{"modId": "pb_class99"}"#);
        assert_eq!(display_name(&bare), "pb_class99");
        let mine = home.path().join("mymods/my_repaint_1");
        write(&mine.join("mod.json"), r#"{"modId": "my_repaint"}"#);
        assert_eq!(display_name(&mine), "my_repaint_1");
    }

    #[test]
    #[cfg(not(windows))] // Linux folder layout
    fn finds_the_staging_area() {
        let home = tempfile::tempdir().unwrap();
        let s = home
            .path()
            .join(".local/share/Steam/userdata/123/3493540/local/staging_area");
        fs::create_dir_all(&s).unwrap();
        fs::create_dir_all(
            home.path()
                .join(".local/share/Steam/userdata/456/3493540/local"),
        )
        .unwrap();
        assert_eq!(detect_staging_dirs(home.path()), vec![s]);
    }

    #[test]
    fn reads_steam_library_paths() {
        let vdf = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"apps" { "3493540" "1" }
	}
	"1"
	{
		"path"		"/run/media/games"
	}
}"#;
        assert_eq!(
            library_paths(vdf),
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from("/run/media/games")
            ]
        );
    }

    #[test]
    #[cfg(not(windows))] // Linux folder layout
    fn finds_the_game_in_another_steam_library() {
        let home = tempfile::tempdir().unwrap();
        let lib = home.path().join("games");
        let game = lib.join("steamapps/common/Transport Fever 3");
        fs::create_dir_all(game.join("base/content")).unwrap();
        assert_eq!(detect_game_dir(home.path()), None);
        write(
            &home
                .path()
                .join(".local/share/Steam/steamapps/libraryfolders.vdf"),
            &format!("\t\t\"path\"\t\t\"{}\"\n", lib.display()),
        );
        assert_eq!(detect_game_dir(home.path()), Some(game));
    }

    #[test]
    fn finds_and_scans_the_hub_folder() {
        let home = tempfile::tempdir().unwrap();
        let mods = hub(home.path());
        assert_eq!(detect_dirs(home.path()), vec![mods.clone()]);
        let found = scan(&mods);
        assert_eq!(found.len(), 1);
        let m = &found[0];
        assert_eq!(m.modio_id, "4242");
        assert_eq!(m.mod_id, "bus_pack");
        assert_eq!(m.title(), "Bus Pack");
        assert_eq!(m.vehicles, vec!["vehicle/bus/a.mdl".to_string()]);
        assert!(m.root.ends_with("4242/bus_pack_1"));
    }

    #[test]
    #[cfg(not(windows))] // Linux folder layout
    fn finds_proton_and_steam_userdata_folders() {
        let home = tempfile::tempdir().unwrap();
        let proton = home
            .path()
            .join(".local/share/Steam/steamapps/compatdata/3493540/pfx/drive_c/users/Public/mod.io/10640/mods");
        fs::create_dir_all(&proton).unwrap();
        assert_eq!(detect_dirs(home.path()), vec![proton]);
        let local = home
            .path()
            .join(".local/share/Steam/userdata/123/3493540/local/mods");
        fs::create_dir_all(&local).unwrap();
        assert_eq!(detect_local_mods_dirs(home.path()), vec![local]);
    }

    #[test]
    fn replaces_only_whole_ids() {
        assert_eq!(
            replace_scope("a bus::/x my_bus::/y bus::z", "bus", "bus_local").unwrap(),
            "a bus_local::/x my_bus::/y bus_local::z"
        );
        assert_eq!(
            replace_scope("\"bus::/x\"", "bus", "b2").unwrap(),
            "\"b2::/x\""
        );
        assert!(replace_scope("my_bus::/y ::/base", "bus", "b2").is_none());
    }

    #[test]
    fn ports_with_a_new_id() {
        let home = tempfile::tempdir().unwrap();
        let mods = hub(home.path());
        let m = scan(&mods).remove(0);
        write(
            &m.root.join("content/vehicle/bus/b.script.tl"),
            "return \"bus_pack::/vehicle/bus/a.mdl\"",
        );
        let mine = home.path().join("my_mods");
        fs::create_dir_all(&mine).unwrap();
        let opts = PortOptions {
            dest_mods_dir: mine.clone(),
            new_mod_id: suggest_local_id(&m.mod_id),
        };
        let plan = plan_port(&m, &opts).unwrap();
        assert_eq!(plan.files, 5);
        assert_eq!(
            plan.rewrites,
            [
                "content/vehicle/bus/a.mdl",
                "content/vehicle/bus/b.script.tl"
            ]
            .map(PathBuf::from)
        );
        let dest = port(&plan).unwrap();
        let script = fs::read_to_string(dest.join("content/vehicle/bus/b.script.tl")).unwrap();
        assert_eq!(script, "return \"bus_pack_local::/vehicle/bus/a.mdl\"");
        assert_eq!(dest, mine.join("bus_pack_local"));
        let mdl = fs::read_to_string(dest.join("content/vehicle/bus/a.mdl")).unwrap();
        assert!(mdl.contains("\"bus_pack_local::/vehicle/bus/mat/a.mtl\""));
        assert!(mdl.contains("\"my_bus_pack::/x.mtl\""));
        let mj = fs::read_to_string(dest.join("mod.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&mj).unwrap();
        assert_eq!(v["modId"], "bus_pack_local");
        assert_eq!(v["revision"], 3);
        assert_eq!(v["extra"], true);
        assert_eq!(
            fs::read(dest.join("content/vehicle/bus/tex/a.dds")).unwrap(),
            b"DDS bytes"
        );
        // The original is untouched, and no temp folder is left.
        assert!(fs::read_to_string(m.root.join("content/vehicle/bus/a.mdl"))
            .unwrap()
            .contains("\"bus_pack::/"));
        assert_eq!(fs::read_dir(&mine).unwrap().count(), 1);
        // A second copy to the same place is refused.
        assert!(plan_port(&m, &opts).unwrap_err().contains("already exists"));
    }

    #[test]
    fn ports_keeping_the_id() {
        let home = tempfile::tempdir().unwrap();
        let m = scan(&hub(home.path())).remove(0);
        let mine = home.path().join("my_mods");
        fs::create_dir_all(&mine).unwrap();
        let plan = plan_port(
            &m,
            &PortOptions {
                dest_mods_dir: mine.clone(),
                new_mod_id: "bus_pack".into(),
            },
        )
        .unwrap();
        assert!(plan.rewrites.is_empty());
        let dest = port(&plan).unwrap();
        assert_eq!(
            fs::read(dest.join("mod.json")).unwrap(),
            fs::read(m.root.join("mod.json")).unwrap()
        );
        assert!(plan_port(
            &m,
            &PortOptions {
                dest_mods_dir: mine,
                new_mod_id: "Bad Id".into()
            }
        )
        .is_err());
    }
}
