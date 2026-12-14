//! Content packed in `.zip` archives.
//!
//! The game ships the base game, the DLCs and mods it has cooked with most of
//! `content/` packed into zip archives (listed in the mod's `_content.json`). An
//! archive's entry names are relative to the folder the archive sits in, so
//! `content/vehicle/bus/ecitaro.zip` holding `ecitaro/ecitaro.mdl` is the file the
//! game calls `/vehicle/bus/ecitaro/ecitaro.mdl`.
//!
//! The rest of the editor reads plain files, so when a file is only found inside
//! an archive, the whole archive is unpacked once into a cache folder that mirrors
//! `content/` (its "shadow"), and the file there is used. Unpacking the whole
//! archive keeps a model's meshes, blobs, materials and textures together, so
//! relative paths inside them keep working. A newer archive (after a game update)
//! is unpacked again.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// The cache folder that holds every unpacked archive.
pub fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("TF3ME_UNPACK_DIR") {
        return PathBuf::from(d);
    }
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("tf3-model-editor")
        .join("unpacked")
}

/// Where the archives of `content_root` are unpacked to. The folder mirrors
/// `content_root`, so a content path joins onto it just like onto the real one.
pub fn shadow_root(content_root: &Path) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    content_root.hash(&mut h);
    // A readable hint first (the mod's folder name), then the hash for uniqueness.
    let hint: String = content_root
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    cache_dir().join(format!("{hint}-{:016x}", h.finish()))
}

/// What one archive holds.
struct Listing {
    stamp: (Option<SystemTime>, u64),
    /// Entry names (files only), `/`-separated.
    files: BTreeSet<String>,
}

fn stamp(p: &Path) -> (Option<SystemTime>, u64) {
    match fs::metadata(p) {
        Ok(m) => (m.modified().ok(), m.len()),
        Err(_) => (None, 0),
    }
}

fn listings() -> &'static Mutex<HashMap<PathBuf, Arc<Listing>>> {
    static L: OnceLock<Mutex<HashMap<PathBuf, Arc<Listing>>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Entry names of `zip`, cached until the archive changes. `None` if it can't be read.
fn listing(zip: &Path) -> Option<Arc<Listing>> {
    let st = stamp(zip);
    if let Some(l) = listings().lock().unwrap().get(zip) {
        if l.stamp == st {
            return Some(l.clone());
        }
    }
    let file = fs::File::open(zip).ok()?;
    let ar = zip::ZipArchive::new(io::BufReader::new(file)).ok()?;
    let files = ar
        .file_names()
        .filter(|n| !n.ends_with('/'))
        .map(|n| n.replace('\\', "/"))
        .collect();
    let l = Arc::new(Listing { stamp: st, files });
    listings()
        .lock()
        .unwrap()
        .insert(zip.to_path_buf(), l.clone());
    Some(l)
}

/// `.zip` files directly inside `dir`, sorted.
fn zips_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && p.is_file())
        .collect();
    v.sort();
    v
}

/// The archive (and the entry name in it) that holds `content_path`, if any.
/// Archives sit in one of the folders above the file, so only those are checked.
pub fn find_entry(content_root: &Path, content_path: &str) -> Option<(PathBuf, String)> {
    let parts: Vec<&str> = content_path.split('/').filter(|s| !s.is_empty()).collect();
    let mut dir = content_root.to_path_buf();
    for k in 0..parts.len() {
        let entry = parts[k..].join("/");
        for zip in zips_in(&dir) {
            if listing(&zip).is_some_and(|l| l.files.contains(&entry)) {
                return Some((zip, entry));
            }
        }
        dir.push(parts[k]);
        if !dir.is_dir() {
            break;
        }
    }
    None
}

/// Every file packed in archives below `content_root` whose content path starts
/// with `prefix` (e.g. `vehicle/`), as content paths.
pub fn packed_files(content_root: &Path, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut walk = vec![content_root.to_path_buf()];
    while let Some(dir) = walk.pop() {
        let rel_dir = dir
            .strip_prefix(content_root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        // A folder that can't hold anything under `prefix`, and that `prefix`
        // doesn't continue into, is skipped.
        let rel_slash = if rel_dir.is_empty() {
            String::new()
        } else {
            format!("{rel_dir}/")
        };
        if !(rel_slash.starts_with(prefix) || prefix.starts_with(&rel_slash)) {
            continue;
        }
        for zip in zips_in(&dir) {
            if let Some(l) = listing(&zip) {
                out.extend(
                    l.files
                        .iter()
                        .map(|e| format!("{rel_slash}{e}"))
                        .filter(|p| p.starts_with(prefix)),
                );
            }
        }
        if let Ok(rd) = fs::read_dir(&dir) {
            walk.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    out.sort();
    out.dedup();
    out
}

fn unpack_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Unpack `zip` (which sits in `content_root`/`rel_dir`) into the shadow folder,
/// unless it already was and hasn't changed since.
fn unpack(content_root: &Path, zip: &Path) -> io::Result<()> {
    let _g = unpack_lock().lock().unwrap();
    let rel_dir = zip
        .parent()
        .and_then(|d| d.strip_prefix(content_root).ok())
        .unwrap_or(Path::new(""));
    let shadow = shadow_root(content_root);
    let target = shadow.join(rel_dir);
    let marker = shadow.join(".unpacked").join(format!(
        "{}.stamp",
        rel_dir
            .join(zip.file_name().unwrap_or_default())
            .to_string_lossy()
            .replace(['/', '\\'], "__")
    ));
    let (mtime, len) = stamp(zip);
    let want = format!(
        "{} {len}",
        mtime
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    if fs::read_to_string(&marker).is_ok_and(|s| s == want) {
        return Ok(());
    }
    let file = fs::File::open(zip)?;
    let mut ar = zip::ZipArchive::new(io::BufReader::new(file)).map_err(io::Error::other)?;
    for i in 0..ar.len() {
        let mut f = ar.by_index(i).map_err(io::Error::other)?;
        // enclosed_name refuses entries that would land outside the target.
        let Some(rel) = f.enclosed_name() else {
            continue;
        };
        let out = target.join(rel);
        if f.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p)?;
        }
        let tmp = out.with_extension("unpacking");
        io::copy(&mut f, &mut fs::File::create(&tmp)?)?;
        fs::rename(&tmp, &out)?;
    }
    if let Some(p) = marker.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(&marker, want)
}

/// The file at `content_path` as a plain file on disk: unpacked from its archive
/// into the shadow folder if needed. `None` if no archive holds it.
pub fn extract(content_root: &Path, content_path: &str) -> Option<PathBuf> {
    let (zip, _) = find_entry(content_root, content_path)?;
    unpack(content_root, &zip).ok()?;
    let p = shadow_root(content_root).join(content_path);
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    pub fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn finds_lists_and_unpacks_packed_files() {
        let d = tempfile::tempdir().unwrap();
        std::env::set_var("TF3ME_UNPACK_DIR", d.path().join("cache"));
        let content = d.path().join("game/base/content");
        make_zip(
            &content.join("vehicle/bus/ecitaro.zip"),
            &[
                ("ecitaro/ecitaro.mdl", b"model"),
                ("ecitaro/msh/body.msh", b"mesh"),
                ("ecitaro/mat/tex/body_alb.dds", b"tex"),
            ],
        );
        make_zip(&content.join("animal.zip"), &[("animal/cat/cat.mdl", b"x")]);

        let (zip, entry) = find_entry(&content, "vehicle/bus/ecitaro/ecitaro.mdl").unwrap();
        assert!(zip.ends_with("vehicle/bus/ecitaro.zip"));
        assert_eq!(entry, "ecitaro/ecitaro.mdl");
        assert!(find_entry(&content, "vehicle/bus/ecitaro/nope.mdl").is_none());
        assert!(find_entry(&content, "animal/cat/cat.mdl").is_some());

        assert_eq!(
            packed_files(&content, "vehicle/"),
            vec![
                "vehicle/bus/ecitaro/ecitaro.mdl",
                "vehicle/bus/ecitaro/mat/tex/body_alb.dds",
                "vehicle/bus/ecitaro/msh/body.msh",
            ]
        );

        let p = extract(&content, "vehicle/bus/ecitaro/ecitaro.mdl").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"model");
        assert!(p.starts_with(shadow_root(&content)));
        // Siblings come along, so relative paths keep working.
        let tex = shadow_root(&content).join("vehicle/bus/ecitaro/mat/tex/body_alb.dds");
        assert!(tex.is_file());

        // Through a workspace: found, and known to be the base game's file.
        use crate::path::{Resolved, Scope};
        use crate::workspace::{Location, Workspace};
        let mut ws = Workspace::new(d.path().join("my_mod"));
        assert!(ws.set_game_dir(&d.path().join("game")));
        let r = Resolved {
            scope: Scope::BaseGame,
            content_path: "vehicle/bus/ecitaro/msh/body.msh".into(),
        };
        let Location::Found(f) = ws.locate(&r) else {
            panic!("not found")
        };
        assert_eq!(ws.resolve_file(&f), Some(r));
        assert_eq!(
            crate::livery::list_vehicle_models(&content),
            vec!["vehicle/bus/ecitaro/ecitaro.mdl"]
        );
        std::env::remove_var("TF3ME_UNPACK_DIR");
    }
}
