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
    if let Some(d) = std::env::var_os("TPF3ME_UNPACK_DIR") {
        return PathBuf::from(d);
    }
    let base = platform::cache_dir().unwrap_or_else(std::env::temp_dir);
    platform::model_editor_dir(&base).join("unpacked")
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

/// The archives that could hold `content_path`, each with the content path of the
/// folder it sits in (empty, or ending in `/`). Archives sit in one of the
/// folders above the file, so only those are looked at.
fn archives_above(content_root: &Path, content_path: &str) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut dir = content_root.to_path_buf();
    let mut prefix = String::new();
    for part in content_path.split('/').filter(|s| !s.is_empty()) {
        if !dir.is_dir() {
            break;
        }
        out.extend(zips_in(&dir).into_iter().map(|z| (z, prefix.clone())));
        dir.push(part);
        prefix.push_str(part);
        prefix.push('/');
    }
    out
}

/// The archive (and the entry name in it) that holds `content_path`, if any.
pub fn find_entry(content_root: &Path, content_path: &str) -> Option<(PathBuf, String)> {
    archives_above(content_root, content_path)
        .into_iter()
        .find_map(|(zip, prefix)| {
            let entry = content_path.strip_prefix(&prefix)?;
            listing(&zip)?
                .files
                .contains(entry)
                .then(|| (zip, entry.to_string()))
        })
}

/// The contents of a packed file, without unpacking its archive.
pub fn read_entry(content_root: &Path, content_path: &str) -> Option<Vec<u8>> {
    let (zip, entry) = find_entry(content_root, content_path)?;
    let mut ar = zip::ZipArchive::new(io::BufReader::new(fs::File::open(zip).ok()?)).ok()?;
    let mut out = Vec::new();
    // Some archives write their folders with backslashes.
    let i = (0..ar.len()).find(|i| {
        ar.name_for_index(*i)
            .is_some_and(|n| n.replace('\\', "/") == entry)
    })?;
    io::Read::read_to_end(&mut ar.by_index(i).ok()?, &mut out).ok()?;
    Some(out)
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

/// Read the files below `content_root` whose content path starts with `prefix` and
/// passes `want`, loose or packed, each given to `each` with its content path until
/// it returns false. Nothing is unpacked to disk. Returns false if `each` stopped it.
pub fn each_file(
    content_root: &Path,
    prefix: &str,
    want: &dyn Fn(&str) -> bool,
    each: &mut dyn FnMut(&str, &[u8]) -> bool,
) -> bool {
    let mut walk = vec![(content_root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = walk.pop() {
        if !(rel.starts_with(prefix) || prefix.starts_with(&rel)) {
            continue;
        }
        let wanted = |path: &str| path.starts_with(prefix) && want(path);
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = e.path();
            let name = format!("{rel}{}", e.file_name().to_string_lossy());
            // Not links, which could lead round in a circle.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk.push((path, name + "/"));
            } else if wanted(&name) {
                if let Ok(b) = fs::read(&path) {
                    if !each(&name, &b) {
                        return false;
                    }
                }
            }
        }
        for zip in zips_in(&dir) {
            let any =
                listing(&zip).is_some_and(|l| l.files.iter().any(|e| wanted(&format!("{rel}{e}"))));
            if !any {
                continue;
            }
            let Some(mut ar) = fs::File::open(&zip)
                .ok()
                .and_then(|f| zip::ZipArchive::new(io::BufReader::new(f)).ok())
            else {
                continue;
            };
            for i in 0..ar.len() {
                let Some(name) = ar.name_for_index(i) else {
                    continue;
                };
                let name = format!("{rel}{}", name.replace('\\', "/"));
                if name.ends_with('/') || !wanted(&name) {
                    continue;
                }
                let mut b = Vec::new();
                let read = ar
                    .by_index(i)
                    .is_ok_and(|mut f| io::Read::read_to_end(&mut f, &mut b).is_ok());
                if read && !each(&name, &b) {
                    return false;
                }
            }
        }
    }
    true
}

fn unpack_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Entries that couldn't be unpacked since the editor started, by the file they'd
/// have become. Keeps a damaged archive from being unpacked again for every file.
fn failures() -> &'static Mutex<HashMap<PathBuf, String>> {
    static F: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    F.get_or_init(Default::default)
}

/// Unpack `zip` (which sits somewhere below `content_root`) into the shadow
/// folder. Nothing is done if it already was, hasn't changed since, and `wanted`
/// (one of its files) is still there. An entry that can't be unpacked is noted in
/// [`failures`] and doesn't stop the others.
fn unpack(content_root: &Path, zip: &Path, wanted: &Path) -> io::Result<()> {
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
    // The file is checked too: cleaning tools empty cache folders but may leave
    // the hidden marker behind.
    if wanted.is_file() && fs::read_to_string(&marker).is_ok_and(|s| s == want) {
        return Ok(());
    }
    if failures().lock().unwrap().contains_key(wanted) {
        return Ok(());
    }
    let file = fs::File::open(zip)?;
    let mut ar = zip::ZipArchive::new(io::BufReader::new(file)).map_err(io::Error::other)?;
    let mut all_fine = true;
    for i in 0..ar.len() {
        if let Err(e) = unpack_entry(&mut ar, i, &target) {
            all_fine = false;
            let name = ar.name_for_index(i).unwrap_or_default();
            failures()
                .lock()
                .unwrap()
                .insert(target.join(name.replace('\\', "/")), e.to_string());
        }
    }
    if all_fine {
        if let Some(p) = marker.parent() {
            fs::create_dir_all(p)?;
        }
        fs::write(&marker, want)?;
    }
    Ok(())
}

fn unpack_entry<R: io::Read + io::Seek>(
    ar: &mut zip::ZipArchive<R>,
    i: usize,
    target: &Path,
) -> io::Result<()> {
    let mut f = ar.by_index(i).map_err(io::Error::other)?;
    // enclosed_name refuses entries that would land outside the target.
    let Some(rel) = f.enclosed_name() else {
        return Ok(());
    };
    let out = target.join(rel);
    if f.is_dir() {
        return fs::create_dir_all(&out);
    }
    if let Some(p) = out.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = out.with_extension("unpacking");
    let written = fs::File::create(&tmp)
        .and_then(|mut w| io::copy(&mut f, &mut w))
        .and_then(|_| fs::rename(&tmp, &out));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// What [`extract`] found out about a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Extracted {
    /// It was packed; this is the unpacked copy.
    File(PathBuf),
    /// No archive holds it.
    NotPacked,
    /// An archive holds it, or may hold it, but can't be used. Says why.
    Failed(String),
}

/// The file at `content_path` as a plain file on disk: unpacked from its archive
/// into the shadow folder if needed.
pub fn extract(content_root: &Path, content_path: &str) -> Extracted {
    let name = |zip: &Path| {
        zip.strip_prefix(content_root)
            .unwrap_or(zip)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let Some((zip, _)) = find_entry(content_root, content_path) else {
        // It may well be in an archive that can't be read.
        return match archives_above(content_root, content_path)
            .into_iter()
            .find(|(zip, _)| listing(zip).is_none())
        {
            Some((zip, _)) => {
                Extracted::Failed(format!("the archive {} can't be read", name(&zip)))
            }
            None => Extracted::NotPacked,
        };
    };
    let p = shadow_root(content_root).join(content_path);
    let unpacked = unpack(content_root, &zip, &p);
    if p.is_file() {
        return Extracted::File(p);
    }
    let why = match unpacked {
        Err(e) => e.to_string(),
        Ok(()) => failures()
            .lock()
            .unwrap()
            .get(&p)
            .cloned()
            .unwrap_or_else(|| "the file didn't come out".into()),
    };
    Extracted::Failed(format!(
        "the archive {} has them but can't be unpacked ({why})",
        name(&zip)
    ))
}

/// Like [`find_entry`], but without regard to upper/lower case, and a `.dds` may
/// also turn up as a `.tga` or the other way round. Returns the content path as
/// it's really written.
pub fn find_loosely(content_root: &Path, content_path: &str) -> Option<String> {
    let swapped = crate::validate::swap_texture_ext(Path::new(&content_path.to_ascii_lowercase()))
        .map(|p| p.to_string_lossy().replace('\\', "/"));
    let mut other = None;
    for (zip, prefix) in archives_above(content_root, content_path) {
        let Some(l) = listing(&zip) else { continue };
        for e in &l.files {
            let full = format!("{prefix}{e}");
            if full.eq_ignore_ascii_case(content_path) {
                return Some(full);
            }
            if other.is_none()
                && swapped
                    .as_deref()
                    .is_some_and(|s| full.eq_ignore_ascii_case(s))
            {
                other = Some(full);
            }
        }
    }
    other
}

#[cfg(test)]
pub mod tests {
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
        std::env::set_var("TPF3ME_UNPACK_DIR", d.path().join("cache"));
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

        let Extracted::File(p) = extract(&content, "vehicle/bus/ecitaro/ecitaro.mdl") else {
            panic!("not unpacked")
        };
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
        std::env::remove_var("TPF3ME_UNPACK_DIR");
    }
}
