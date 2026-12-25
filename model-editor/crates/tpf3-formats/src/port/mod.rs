//! Ports the vehicles of mods for TPF1 and TPF2 to TPF3.
//!
//! [`OldMod::read`] lists what is in a folder or ZIP, [`port`] writes the chosen
//! vehicles as a new mod. The old mod is only read.

pub mod cargo;
pub mod convert;
pub mod look;
pub mod pictures;
pub mod script;
pub mod sounds;
pub mod source;
pub mod value;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::modjson::{Author, ModInfo, ModJson, MAX_NAME_LEN};
use convert::{Job, Porter, Work};
use look::{group_of, key, OldMod, Vehicle};

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub mod_id: String,
    pub name: String,
    /// One copy of files with the same contents.
    pub merge_same: bool,
    /// The game's dirt and rust pictures instead of the mod's copies of them.
    pub game_dirt: bool,
    /// Turn the gloss of metal/gloss/AO textures round.
    pub flip_gloss: bool,
    /// A game sound set (its old name) for a sound set, by its name in lower case.
    pub sounds: BTreeMap<String, String>,
    /// The sounds of the game itself.
    pub installed: sounds::Installed,
}

impl Options {
    pub fn for_mod(m: &OldMod) -> Options {
        let id = crate::modjson::suggest_mod_id(&m.name);
        // It is part of every path, and those can't be long.
        let mut id = id.as_str();
        while id.len() > 28 {
            id = id.rsplit_once('_').map_or(&id[..28], |(front, _)| front);
        }
        Options {
            mod_id: if id.is_empty() {
                "ported_mod".into()
            } else {
                id.into()
            },
            name: m
                .name
                .chars()
                .take(MAX_NAME_LEN)
                .collect::<String>()
                .trim()
                .into(),
            merge_same: true,
            game_dirt: true,
            flip_gloss: false,
            sounds: BTreeMap::new(),
            installed: Default::default(),
        }
    }

    pub fn folder(&self) -> String {
        format!("{}_1", self.mod_id)
    }
}

/// Where in the editor something can be put right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fix {
    Parts,
    Lights,
    Sounds,
    Materials,
    Loads,
    Details,
    Icons,
}

/// Something that still needs a hand.
#[derive(Debug, Clone, PartialEq)]
pub struct Todo {
    pub fix: Fix,
    pub what: String,
    /// The files or vehicles it is about, without repeats.
    pub about: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub vehicles: usize,
    pub sets: usize,
    pub sound_sets: usize,
    /// Lamps that switch with the direction.
    pub lamps: usize,
    /// Vehicles with smoke.
    pub smoke: usize,
    /// Files left out because another has the same contents.
    pub merged: usize,
    /// See-through materials that had nothing to see through.
    pub made_solid: usize,
    pub game_dirt: bool,
    /// Pictures that changed from `.tga`, were compressed anew, resized, or got
    /// the smaller sizes they lacked.
    pub pictures: [usize; 4],
    pub files: usize,
    pub bytes: u64,
    /// The old mod's files that nothing chosen needs.
    pub unused: usize,
    pub todo: Vec<Todo>,
    /// The new mod.
    pub root: PathBuf,
    /// Its first vehicle.
    pub first: Option<PathBuf>,
}

impl Report {
    pub fn todo(&mut self, fix: Fix, what: &str, about: &str) {
        let i = self
            .todo
            .iter()
            .position(|t| t.what == what)
            .unwrap_or_else(|| {
                self.todo.push(Todo {
                    fix,
                    what: what.into(),
                    about: Vec::new(),
                });
                self.todo.len() - 1
            });
        let list = &mut self.todo[i].about;
        if !list.iter().any(|a| a == about) {
            list.push(about.into());
        }
    }
}

/// A folder that is taken away again unless the port succeeds.
struct Unfinished(Option<PathBuf>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = fs::remove_dir_all(p);
        }
    }
}

/// Port the vehicles with these keys into a new folder in `into`.
pub fn port(
    m: &OldMod,
    picked: &BTreeSet<String>,
    opt: &Options,
    into: &Path,
    progress: &(dyn Fn(f32) + Sync),
    stop: &AtomicBool,
) -> Result<Report, String> {
    if !crate::names::is_valid_mod_id(&opt.mod_id) {
        return Err("The mod id may only have a-z, 0-9 and _ in it.".into());
    }
    let root = into.join(opt.folder());
    if root.exists() {
        return Err(format!(
            "There's already a mod in {}. Choose another id.",
            root.display()
        ));
    }
    let mut vehicles: Vec<&Vehicle> = m
        .vehicles
        .iter()
        .filter(|v| !v.heading && picked.contains(&key(&v.file)))
        .collect();
    if vehicles.is_empty() {
        return Err("Nothing is ticked.".into());
    }
    // The heading of a group comes along with any of its vehicles.
    let groups: BTreeSet<String> = vehicles.iter().filter_map(|v| group_of(&v.data)).collect();
    vehicles.extend(
        m.vehicles
            .iter()
            .filter(|v| v.heading && !v.empty && groups.contains(&key(&v.file))),
    );

    let mut kinds: BTreeMap<look::Carrier, usize> = BTreeMap::new();
    for v in &vehicles {
        *kinds.entry(v.carrier).or_default() += 1;
    }
    let most = kinds.iter().max_by_key(|(_, n)| **n);
    let kind = most.map_or(look::Carrier::Rail, |(k, _)| *k);
    let mut p = Porter::new(m, opt, kind);
    for v in &vehicles {
        let name = p.name("", &v.file, ".mdl");
        p.names.insert(key(&v.file), name);
    }
    let heads = p.groups(&vehicles);
    let total = vehicles.len() as f32;
    for (i, v) in vehicles.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err("Stopped.".into());
        }
        progress(0.4 * i as f32 / total);
        p.vehicle(v, heads.get(&key(&v.file)).cloned());
    }
    p.train_sets();

    let content = format!("content/{}/", p.folder());
    let temp = into.join(format!(".{}.porting", opt.folder()));
    let _ = fs::remove_dir_all(&temp);
    let mut unfinished = Unfinished(Some(temp.clone()));
    let mut bytes = 0;
    let write = |path: &str, contents: &[u8]| -> Result<u64, String> {
        let to = temp.join(path);
        let bad = |e: std::io::Error| format!("Can't write {}: {e}", to.display());
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(bad)?;
        }
        fs::write(&to, contents).map_err(bad)?;
        Ok(contents.len() as u64)
    };
    let mut files = 0;
    for (path, contents) in &p.files {
        bytes += write(&format!("{content}{path}"), contents)?;
        files += 1;
    }

    // Pictures and sounds take the longest, so every core helps.
    let next = AtomicUsize::new(0);
    let written = AtomicUsize::new(0);
    let done = Mutex::new((p.report, None::<String>));
    let jobs = &p.jobs;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads.min(jobs.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(i).filter(|_| !stop.load(Ordering::Relaxed)) else {
                    break;
                };
                let made = work(m, job);
                let wrote = match &made {
                    Ok((b, _)) => write(&format!("{content}{}", job.to), b),
                    Err(_) => Ok(0),
                };
                let mut d = done.lock().unwrap_or_else(|e| e.into_inner());
                match (made, wrote) {
                    (_, Err(e)) => {
                        d.1 = Some(e);
                        break;
                    }
                    (Ok((_, kind)), Ok(n)) => {
                        written.fetch_add(n as usize, Ordering::Relaxed);
                        if let Some(k) = kind.checked_sub(1) {
                            d.0.pictures[k] += 1;
                        }
                    }
                    (Err(e), _) => {
                        let what = format!("{}: {e}", job.from);
                        let (fix, why) = match job.what {
                            Work::Sound => (Fix::Sounds, "Sounds that couldn't be converted"),
                            _ => (Fix::Materials, "Textures that couldn't be converted"),
                        };
                        d.0.todo(fix, why, &what);
                    }
                }
                drop(d);
                progress(0.4 + 0.6 * (i + 1) as f32 / jobs.len() as f32);
            });
        }
    });
    let (mut report, failed) = done.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = failed {
        return Err(e);
    }
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped.".into());
    }
    files += jobs.len();
    bytes += written.into_inner() as u64;

    for (path, contents) in about_the_mod(m, opt, &p.texts) {
        bytes += write(&path, &contents)?;
        files += 1;
    }
    p.used.extend(
        ["mod.lua", "strings.lua", "image_00.tga"]
            .iter()
            .filter_map(|f| m.source.find(f).map(String::from)),
    );
    report.unused = m.source.len().saturating_sub(p.used.len());
    report.files = files;
    report.bytes = bytes;
    for v in vehicles.iter().filter(|v| !v.heading) {
        report.todo(
            Fix::Icons,
            "The game's menus have no pictures of these yet. Take them from the 3D preview",
            &v.name,
        );
    }
    report.todo.sort_by_key(|t| t.fix);
    fs::rename(&temp, &root).map_err(|e| format!("Can't write {}: {e}", root.display()))?;
    unfinished.0 = None;
    // Not one that others are listed under: that may be a mere picture for the menu.
    report.first = vehicles
        .iter()
        .find(|v| !groups.contains(&key(&v.file)))
        .or(vehicles.first())
        .map(|v| root.join(format!("{content}{}", p.names[&key(&v.file)])));
    report.root = root;
    Ok(report)
}

/// Do one job. The number says how a picture was made (see [`pictures::Made`]).
fn work(m: &OldMod, job: &Job) -> Result<(Vec<u8>, usize), String> {
    let bytes = || m.source.read(&job.from).ok_or("can't read it");
    match job.what {
        Work::Copy => Ok((bytes()?, 0)),
        Work::Sound => crate::audio::for_game(&m.source.root.join(&job.from)).map(|(b, _)| (b, 0)),
        Work::Picture { role, flip_gloss } => {
            pictures::for_game(&bytes()?, &job.from, role, flip_gloss)
                .map(|(b, made)| (b, made as usize))
        }
    }
}

/// `mod.json`, `modinfo.json`, the translations and the cover.
fn about_the_mod(m: &OldMod, opt: &Options, texts: &BTreeSet<String>) -> Vec<(String, Vec<u8>)> {
    let mod_json = ModJson::new(&opt.mod_id);
    let info = ModInfo {
        name: opt.name.chars().take(MAX_NAME_LEN).collect(),
        summary: None,
        description: (!m.description.is_empty()).then(|| m.description.clone()),
        // Whoever made it stays its maker.
        authors: m
            .authors
            .iter()
            .map(|(name, _)| Author {
                name: name.clone(),
                role: Some("CREATOR".into()),
                extra: Default::default(),
            })
            .collect(),
        tags: Vec::new(),
        extra: Default::default(),
    };
    let mut out = vec![
        ("mod.json".to_string(), mod_json.to_json().into_bytes()),
        (
            "_metadata/modinfo.json".to_string(),
            info.to_json().into_bytes(),
        ),
    ];
    let strings: BTreeMap<&String, BTreeMap<&String, &String>> = m
        .strings
        .iter()
        .map(|(lang, t)| (lang, t.iter().filter(|(k, _)| texts.contains(*k)).collect()))
        .filter(|(_, t): &(_, BTreeMap<_, _>)| !t.is_empty())
        .collect();
    if !strings.is_empty() {
        let mut text = serde_json::to_string_pretty(&strings).unwrap_or_default();
        text.push('\n');
        out.push(("strings.json".into(), text.into_bytes()));
    }
    let cover = ["image_00.tga", "workshop_preview.jpg", "preview.png"]
        .iter()
        .find_map(|f| pictures::cover(&m.source.read(f)?, f).ok());
    if let Some(c) = cover {
        out.push(("_metadata/0.png".into(), c));
    }
    out
}
