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
use std::sync::atomic::{AtomicUsize, Ordering};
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
    shadow_root_in(&cache_dir(), content_root)
}

/// [`shadow_root`] with the [`cache_dir`] already known, for many roots at once.
pub(crate) fn shadow_root_in(cache: &Path, content_root: &Path) -> PathBuf {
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
    cache.join(format!("{hint}-{:016x}", h.finish()))
}

/// What one archive holds.
struct Listing {
    stamp: (Option<SystemTime>, u64),
    /// Entry names (files only), `/`-separated. `None` if the archive can't be
    /// read: finding that out can mean reading all of it, so it's remembered too.
    files: Option<BTreeSet<String>>,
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
            return l.files.is_some().then(|| l.clone());
        }
    }
    let file = fs::File::open(zip).ok()?;
    let files = zip::ZipArchive::new(io::BufReader::new(file))
        .ok()
        .map(|ar| {
            ar.file_names()
                .filter(|n| !n.ends_with('/'))
                .map(|n| n.replace('\\', "/"))
                .collect()
        });
    let l = Arc::new(Listing { stamp: st, files });
    listings()
        .lock()
        .unwrap()
        .insert(zip.to_path_buf(), l.clone());
    l.files.is_some().then_some(l)
}

impl Listing {
    fn files(&self) -> impl Iterator<Item = &String> {
        self.files.iter().flatten()
    }

    fn holds(&self, entry: &str) -> bool {
        self.files.as_ref().is_some_and(|f| f.contains(entry))
    }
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
                .holds(entry)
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
                    l.files()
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
                listing(&zip).is_some_and(|l| l.files().any(|e| wanted(&format!("{rel}{e}"))));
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

/// What this run of the editor did with an archive.
#[derive(Default)]
struct Unpacked {
    /// The archive's stamp when it was unpacked.
    stamp: Option<String>,
    /// Entries that couldn't be unpacked, by the file they'd have become.
    failed: HashMap<PathBuf, String>,
}

/// One lock per archive, so that unpacking one never waits for another.
fn unpacked(zip: &Path) -> Arc<Mutex<Unpacked>> {
    static U: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<Unpacked>>>>> = OnceLock::new();
    U.get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(zip.to_path_buf())
        .or_default()
        .clone()
}

/// The first line of the marker of an archive some of whose entries didn't come
/// out. They're tried again once each time the editor runs.
const INCOMPLETE: &str = "incomplete ";

/// Unpack `zip` (which sits somewhere below `content_root`) into the shadow
/// folder, unless it already was, hasn't changed since, and `wanted` (one of its
/// files) is still there. Returns why `wanted` couldn't be unpacked, if so.
///
/// Files that are there already are left alone. The preview reloads when a file it
/// read changes, so writing them again would make it reload for ever.
fn unpack(content_root: &Path, zip: &Path, wanted: &Path) -> Result<(), String> {
    let state = unpacked(zip);
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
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
    let this_run = state.stamp.as_ref() == Some(&want);
    if this_run {
        if let Some(why) = state.failed.get(wanted) {
            return Err(why.clone());
        }
    }
    let there = fs::read_to_string(&marker).unwrap_or_default();
    let complete = there == want;
    let incomplete = there.strip_prefix(INCOMPLETE) == Some(&want);
    // The file is checked too: cleaning tools empty cache folders but may leave
    // the hidden marker behind.
    if wanted.is_file() && (complete || this_run) {
        return Ok(());
    }

    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    // With this stamp, whatever is in the folder came from this very archive.
    let keep = complete || incomplete || this_run;
    let failed = unpack_entries(zip, &target, keep, threads).map_err(|e| e.to_string())?;
    state.failed = failed;
    if !wanted.is_file() {
        state
            .failed
            .entry(wanted.to_path_buf())
            .or_insert_with(|| "the file didn't come out".into());
    }
    state.stamp = Some(want.clone());
    let text = if state.failed.is_empty() {
        want
    } else {
        format!("{INCOMPLETE}{want}")
    };
    if text != there {
        let _ = marker.parent().map(fs::create_dir_all);
        fs::write(&marker, text).map_err(|e| e.to_string())?;
    }
    state.failed.get(wanted).map_or(Ok(()), |e| Err(e.clone()))
}

/// Unpack every entry of `zip` into `target`, a few at a time. With `keep`, files
/// that are there in the right size stay as they are. An entry that can't be
/// unpacked doesn't stop the others; the result says why, by the file it'd be.
fn unpack_entries(
    zip: &Path,
    target: &Path,
    keep: bool,
    threads: usize,
) -> io::Result<HashMap<PathBuf, String>> {
    let open =
        || zip::ZipArchive::new(io::BufReader::new(fs::File::open(zip)?)).map_err(io::Error::other);
    let first = open()?;
    let count = first.len();
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(HashMap::new());
    let work = |mut ar: zip::ZipArchive<io::BufReader<fs::File>>| loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= count {
            break;
        }
        if let Err(e) = unpack_entry(&mut ar, i, target, keep) {
            let name = ar.name_for_index(i).unwrap_or_default().replace('\\', "/");
            failed
                .lock()
                .unwrap()
                .insert(target.join(name), e.to_string());
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads.min(count) {
            s.spawn(|| {
                if let Ok(ar) = open() {
                    work(ar);
                }
            });
        }
        work(first);
    });
    Ok(failed.into_inner().unwrap())
}

fn unpack_entry<R: io::Read + io::Seek>(
    ar: &mut zip::ZipArchive<R>,
    i: usize,
    target: &Path,
    keep: bool,
) -> io::Result<()> {
    let mut f = ar.by_index(i).map_err(io::Error::other)?;
    // enclosed_name refuses entries that would land outside the target.
    let Some(rel) = f.enclosed_name() else {
        return Err(io::Error::other("its name leads outside the archive"));
    };
    let out = target.join(rel);
    if f.is_dir() {
        return fs::create_dir_all(&out);
    }
    if keep && fs::metadata(&out).is_ok_and(|m| m.is_file() && m.len() == f.size()) {
        return Ok(());
    }
    if let Some(p) = out.parent() {
        fs::create_dir_all(p)?;
    }
    // Numbered, because `a.msh` and `a.dds` may be written at the same time.
    let tmp = out.with_extension(format!("{i}.unpacking"));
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
    match unpack(content_root, &zip, &p) {
        Ok(()) => Extracted::File(p),
        // An older copy may still be there.
        Err(_) if p.is_file() => Extracted::File(p),
        Err(why) => Extracted::Failed(format!(
            "the archive {} has them but can't be unpacked ({why})",
            name(&zip)
        )),
    }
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
        for e in l.files() {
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
        damaged_archives_are_unpacked_once(&content);
        std::env::remove_var("TPF3ME_UNPACK_DIR");
    }

    /// Unpacking an archive again for every file asked for took minutes, and made
    /// the preview reload for ever because its files kept changing.
    fn damaged_archives_are_unpacked_once(content: &Path) {
        let zip = content.join("vehicle/train/el_18.zip");
        make_zip(
            &zip,
            &[
                ("el_18/a.msh", b"mesh a"),
                ("el_18/b.msh", b"mesh b"),
                ("el_18/bad.dds", b""),
            ],
        );
        // An entry packed with bzip2, which the editor has no support for.
        let mut bytes = fs::read(&zip).unwrap();
        for (sig, method) in [(b"PK\x03\x04", 8), (b"PK\x01\x02", 10)] {
            let at = bytes.windows(4).rposition(|w| w == sig).unwrap();
            bytes[at + method] = 12;
        }
        fs::write(&zip, bytes).unwrap();

        let get = |name: &str| extract(content, &format!("vehicle/train/el_18/{name}"));
        let Extracted::File(a) = get("a.msh") else {
            panic!("not unpacked")
        };
        assert!(matches!(get("bad.dds"), Extracted::Failed(_)));
        // Same length, so it can only change by being unpacked again.
        fs::write(&a, b"MESH A").unwrap();
        for _ in 0..2 {
            assert!(matches!(get("b.msh"), Extracted::File(_)));
            assert!(matches!(get("bad.dds"), Extracted::Failed(_)));
            assert_eq!(get("a.msh"), Extracted::File(a.clone()));
            assert_eq!(fs::read(&a).unwrap(), b"MESH A");
            // The second time round, as if the editor had been started again.
            *unpacked(&zip).lock().unwrap() = Unpacked::default();
        }
        // A file that went missing comes back, without touching the others.
        fs::remove_file(a.with_file_name("b.msh")).unwrap();
        assert!(matches!(get("b.msh"), Extracted::File(_)));
        assert_eq!(fs::read(&a).unwrap(), b"MESH A");
        // A new version of the archive replaces them all.
        make_zip(&zip, &[("el_18/a.msh", b"another mesh")]);
        get("a.msh");
        assert_eq!(fs::read(&a).unwrap(), b"another mesh");

        // An archive that can't be read is only gone through once.
        let broken = content.join("vehicle/train/broken.zip");
        fs::write(&broken, b"not a zip").unwrap();
        assert!(listing(&broken).is_none());
        assert!(listings().lock().unwrap().contains_key(&broken));
        assert!(listing(&broken).is_none());
        fs::remove_file(&broken).unwrap();
    }
}
