//! Opens an old mod: a folder, or a ZIP that is unpacked to a temporary folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const MAX_FILES: usize = 60_000;
const MAX_BYTES: u64 = 16 << 30;

/// A folder that goes away with the value.
#[derive(Debug)]
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
pub struct Source {
    /// The folder with `mod.lua` and `res`.
    pub root: PathBuf,
    /// What the person picked.
    pub picked: PathBuf,
    /// Every file, by its path below `root` in lower case: Windows didn't mind.
    files: BTreeMap<String, File>,
    _temp: Option<Temp>,
}

#[derive(Debug)]
struct File {
    path: String,
    len: u64,
}

fn junk(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "Thumbs.db" | "desktop.ini" | "__MACOSX")
}

/// `a\b/./c` → `a/b/c`
fn tidy(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

impl Source {
    pub fn open(picked: &Path) -> Result<Source, String> {
        if picked.is_dir() {
            return Self::in_folder(picked, picked, None);
        }
        let ending = picked
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        match ending.as_str() {
            "zip" => {
                let temp = unpack(picked)?;
                let folder = temp.0.clone();
                Self::in_folder(&folder, picked, Some(temp))
            }
            "rar" | "7z" => Err(format!(
                "A .{ending} file can't be opened here. Unpack it first, then pick the folder."
            )),
            _ if !picked.exists() => Err("There's nothing there any more.".into()),
            _ => Err("Pick the mod's folder or a .zip of it.".into()),
        }
    }

    fn in_folder(folder: &Path, picked: &Path, temp: Option<Temp>) -> Result<Source, String> {
        let root = find_root(folder)?;
        let mut files = BTreeMap::new();
        let mut bytes = 0;
        walk(&root, "", &mut files, &mut bytes)?;
        if !files.keys().any(|f| f.starts_with("res/")) {
            return Err("There's no res folder in it, so it isn't a mod for TPF1 or TPF2.".into());
        }
        Ok(Source {
            root,
            picked: picked.to_path_buf(),
            files,
            _temp: temp,
        })
    }

    /// The name of the mod's folder or ZIP.
    pub fn name(&self) -> String {
        let from = if self._temp.is_some() {
            self.picked.file_stem()
        } else {
            self.root.file_name()
        };
        from.unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The real spelling of a path, whatever case it is asked for in.
    pub fn find(&self, path: &str) -> Option<&str> {
        self.files
            .get(&tidy(path).to_lowercase())
            .map(|f| f.path.as_str())
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        fs::read(self.root.join(self.find(path)?)).ok()
    }

    /// A text file. Old mods are in all sorts of encodings; the odd wrong letter in a
    /// comment is no reason to stop.
    pub fn text(&self, path: &str) -> Option<String> {
        let b = self.read(path)?;
        Some(match String::from_utf8(b) {
            Ok(s) => s,
            // Western European, one byte per letter.
            Err(e) => e.as_bytes().iter().map(|b| *b as char).collect(),
        })
    }

    /// Files below `folder` with this ending, in their real spelling.
    pub fn list<'a>(&'a self, folder: &str, ending: &'a str) -> impl Iterator<Item = &'a str> {
        let folder = folder.to_lowercase();
        self.files
            .iter()
            .filter(move |(k, _)| k.starts_with(&folder) && k.ends_with(ending))
            .map(|(_, f)| f.path.as_str())
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn bytes(&self) -> u64 {
        self.files.values().map(|f| f.len).sum()
    }

    /// One of the mod's own scripts, as `require` names it.
    pub fn script(&self, name: &str) -> Option<String> {
        let as_path = name.trim_end_matches(".lua");
        let dotted = as_path.replace('.', "/");
        // TPF1 mods also kept settings in a `config` folder of their own.
        ["res/scripts/", "", "config/", "res/config/"]
            .iter()
            .flat_map(|dir| [format!("{dir}{as_path}.lua"), format!("{dir}{dotted}.lua")])
            .find_map(|p| self.text(&p))
    }
}

/// The folder that holds `res`: the one picked, or the only one inside it.
fn find_root(folder: &Path) -> Result<PathBuf, String> {
    let mut level = vec![folder.to_path_buf()];
    for _ in 0..4 {
        let mods: Vec<&PathBuf> = level.iter().filter(|d| is_mod(d)).collect();
        match mods[..] {
            [] => {}
            [one] => return Ok(one.clone()),
            _ => {
                let names: Vec<String> = mods
                    .iter()
                    .take(4)
                    .map(|m| {
                        m.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect();
                return Err(format!(
                    "There are {} mods in it. Pick the folder of one, such as {}.",
                    mods.len(),
                    names.join(", ")
                ));
            }
        }
        level = level.iter().flat_map(|d| folders(d)).take(2000).collect();
    }
    // Picked inside the mod.
    folder
        .ancestors()
        .skip(1)
        .take(8)
        .find(|d| is_mod(d))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            "There's no res folder in it, so it isn't a mod for TPF1 or TPF2.".to_string()
        })
}

fn is_mod(d: &Path) -> bool {
    // The game's own folder has a `res` too.
    folders(d)
        .iter()
        .any(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("res")))
        && !d.join("TransportFever2.exe").exists()
        && !d.join("TransportFever.exe").exists()
}

fn folders(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !junk(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

fn walk(
    dir: &Path,
    below: &str,
    files: &mut BTreeMap<String, File>,
    bytes: &mut u64,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        if junk(&name) || kind.is_symlink() {
            continue;
        }
        let path = if below.is_empty() {
            name
        } else {
            format!("{below}/{name}")
        };
        if kind.is_dir() {
            walk(&e.path(), &path, files, bytes)?;
            continue;
        }
        let len = e.metadata().map_or(0, |m| m.len());
        *bytes += len;
        if files.len() >= MAX_FILES || *bytes > MAX_BYTES {
            return Err("It's far larger than a mod. Pick the folder of one mod.".into());
        }
        files.insert(path.to_lowercase(), File { path, len });
    }
    Ok(())
}

fn unpack(zip: &Path) -> Result<Temp, String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let bad = |e: &dyn std::fmt::Display| format!("Can't open the ZIP: {e}");
    let file = fs::File::open(zip).map_err(|e| bad(&e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| bad(&e))?;
    if zip.len() > MAX_FILES {
        return Err("There are far more files in it than in a mod.".into());
    }
    let dir = std::env::temp_dir().join(format!(
        "tpf3-port-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).map_err(|e| bad(&e))?;
    let temp = Temp(dir);
    let mut bytes = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| bad(&e))?;
        // ZIPs made on Windows may use `\`.
        let name = entry.name().replace('\\', "/");
        if entry.is_dir() || entry.is_symlink() || name.ends_with('/') {
            continue;
        }
        let path = tidy(&name);
        if path.is_empty() || path.contains(':') || path.split('/').any(junk) {
            continue;
        }
        let to = temp.0.join(&path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| bad(&e))?;
        }
        let mut out = fs::File::create(&to).map_err(|e| bad(&e))?;
        // The size the ZIP claims may be a lie.
        let mut limited = std::io::Read::take(&mut entry, MAX_BYTES - bytes + 1);
        bytes += std::io::copy(&mut limited, &mut out).map_err(|e| bad(&e))?;
        if bytes > MAX_BYTES {
            return Err("It's far larger than a mod.".into());
        }
    }
    Ok(temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, path: &str, text: &str) {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn finds_the_mod_and_its_files_whatever_the_case() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "My Train_1/mod.lua", "x");
        put(t.path(), "My Train_1/res/Textures/A.TGA", "t");
        put(t.path(), "My Train_1/res/scripts/sub/seats.lua", "s");
        put(t.path(), "My Train_1/res/.DS_Store", "junk");
        for from in ["", "My Train_1", "My Train_1/res/Textures"] {
            let s = Source::open(&t.path().join(from)).unwrap();
            assert_eq!(s.name(), "My Train_1");
            assert_eq!(s.len(), 3);
            assert_eq!(
                s.find("res/textures\\x/../a.tga"),
                Some("res/Textures/A.TGA")
            );
            assert_eq!(s.script("sub.seats").as_deref(), Some("s"));
            assert_eq!(s.list("res/textures/", ".tga").count(), 1);
        }
        put(t.path(), "Other/res/a", "");
        let e = Source::open(t.path()).unwrap_err();
        assert!(e.contains("2 mods") && e.contains("Other"), "{e}");
    }

    #[test]
    fn a_zip_is_unpacked_inside_its_folder_and_cleared_away() {
        let t = tempfile::tempdir().unwrap();
        let zip = t.path().join("Old mod.zip");
        crate::archive::tests::make_zip(
            &zip,
            &[
                ("pack/mod.lua", b"x"),
                ("pack\\res\\a.lua", b"y"),
                ("../../escaped", b"z"),
            ],
        );
        let s = Source::open(&zip).unwrap();
        assert_eq!(s.name(), "Old mod");
        assert_eq!(s.text("RES/A.lua").as_deref(), Some("y"));
        let temp = s._temp.as_ref().unwrap().0.clone();
        assert!(temp.join("escaped").is_file());
        drop(s);
        assert!(!temp.exists());
        fs::write(t.path().join("a.rar"), "").unwrap();
        assert!(Source::open(&t.path().join("a.rar"))
            .unwrap_err()
            .contains("Unpack"));
        assert!(Source::open(t.path()).unwrap_err().contains("no res"));
    }
}
