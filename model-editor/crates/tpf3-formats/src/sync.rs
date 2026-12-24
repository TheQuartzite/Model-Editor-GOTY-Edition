//! Keeping two staging areas the same: the folder you work in, and the one the game
//! reads (`<steam>/userdata/<account>/3493540/local/staging_area`).
//!
//! [`compare`] pairs up the mods of both and lists the files that differ. Each
//! [`Preset`] turns that into one [`Act`] per file, which can be changed file by file,
//! and [`apply`] carries them out. A replaced or removed file is backed up first.
//!
//! The game writes into its staging area too: `_metadata/mod.io_fileid.txt` holds the
//! mod's mod.io id after the first upload. Without it the next upload would make a
//! second mod.io entry, so no preset ever replaces or removes it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::workspace::ModFolder;
use crate::write::{is_protected, strip_root, timestamp_folder};

/// Written by the game after a mod's first upload.
pub const MODIO_ID_FILE: &str = "_metadata/mod.io_fileid.txt";

/// How a file differs between your copy of a mod and the game's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    OnlyMine,
    OnlyGame,
    /// In both, saved later in yours.
    NewerMine,
    /// In both, saved later in the game's.
    NewerGame,
    /// In both and different, but saved at the same time.
    SameAge,
}

/// What to do with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Leave,
    ToGame,
    ToMine,
    RemoveMine,
    RemoveGame,
}

/// Which way a whole mod goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Each file goes from the copy where it was saved last to the other.
    Newest,
    ToGame,
    ToMine,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileDiff {
    /// `/`-separated path below the mod folder.
    pub rel: String,
    pub how: How,
    /// Size in your copy and in the game's, 0 where it's missing.
    pub mine_len: u64,
    pub game_len: u64,
}

impl FileDiff {
    /// What can be done with it, besides leaving it.
    pub fn choices(&self) -> &'static [Act] {
        match self.how {
            How::OnlyMine => &[Act::ToGame, Act::RemoveMine, Act::Leave],
            How::OnlyGame => &[Act::ToMine, Act::RemoveGame, Act::Leave],
            _ => &[Act::ToGame, Act::ToMine, Act::Leave],
        }
    }
}

/// One mod in either staging area, or both.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub name: String,
    /// Its folder in your staging area, and in the game's. It may not exist yet.
    pub mine: PathBuf,
    pub game: PathBuf,
    pub in_mine: bool,
    pub in_game: bool,
    /// The files that differ, by path.
    pub files: Vec<FileDiff>,
    /// How many files are the same in both.
    pub same: usize,
    /// The mod.io id, if the game has uploaded it.
    pub modio_id: Option<String>,
    /// The two folders share a name but hold mods with different ids.
    pub other_mod: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Some files are newer in yours and some in the game's.
    BothChanged,
    MineNewer,
    GameNewer,
    /// Different, but nothing says which way it should go.
    Unclear,
    OnlyMine,
    OnlyGame,
    Same,
}

impl Pair {
    pub fn state(&self) -> State {
        if !self.in_game {
            return State::OnlyMine;
        }
        if !self.in_mine {
            return State::OnlyGame;
        }
        if self.files.is_empty() {
            return State::Same;
        }
        let acts = self.plan(Preset::Newest, false);
        match (acts.contains(&Act::ToGame), acts.contains(&Act::ToMine)) {
            (true, true) => State::BothChanged,
            (true, false) => State::MineNewer,
            (false, true) => State::GameNewer,
            (false, false) => State::Unclear,
        }
    }

    /// What `preset` does with each of [`Pair::files`]. `remove` also takes away
    /// files that the copy it comes from doesn't have.
    pub fn plan(&self, preset: Preset, remove: bool) -> Vec<Act> {
        self.files
            .iter()
            .map(|f| self.act(f, preset, remove))
            .collect()
    }

    fn act(&self, f: &FileDiff, preset: Preset, remove: bool) -> Act {
        // The mod.io id is only ever added where it's missing.
        if f.rel == MODIO_ID_FILE {
            return match (f.how, preset) {
                (How::OnlyMine, Preset::Newest | Preset::ToGame) => Act::ToGame,
                (How::OnlyGame, Preset::Newest | Preset::ToMine) => Act::ToMine,
                _ => Act::Leave,
            };
        }
        match (preset, f.how) {
            (Preset::ToGame, How::OnlyGame) if remove => Act::RemoveGame,
            (Preset::ToMine, How::OnlyMine) if remove => Act::RemoveMine,
            (Preset::ToGame, How::OnlyGame) | (Preset::ToMine, How::OnlyMine) => Act::Leave,
            (Preset::ToGame, _) => Act::ToGame,
            (Preset::ToMine, _) => Act::ToMine,
            (Preset::Newest, How::OnlyMine | How::NewerMine) => Act::ToGame,
            (Preset::Newest, How::NewerGame) => Act::ToMine,
            // Either the game made it, or you deleted or renamed yours. The game
            // only makes files in `_metadata`.
            (Preset::Newest, How::OnlyGame) if !self.in_mine || f.rel.starts_with("_metadata/") => {
                Act::ToMine
            }
            (Preset::Newest, How::OnlyGame | How::SameAge) => Act::Leave,
        }
    }
}

/// Every mod in either folder, by name. Files whose name starts with a dot are
/// left out.
pub fn compare(mine: &Path, game: &Path) -> Result<Vec<Pair>, String> {
    for d in [mine, game] {
        if !d.is_dir() {
            return Err(format!("{} isn't there.", d.display()));
        }
    }
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (m, g) = (real(mine), real(game));
    if m == g {
        return Err("Both are the same folder.".into());
    }
    if m.starts_with(&g) || g.starts_with(&m) {
        return Err("One of the folders is inside the other.".into());
    }
    let (my, their) = (mods_in(mine)?, mods_in(game)?);
    let mut pairs: Vec<(String, String)> = my
        .keys()
        .filter(|n| their.contains_key(*n))
        .map(|n| (n.clone(), n.clone()))
        .collect();
    // The rest may be the same mod in a folder with another name.
    let left = |a: &BTreeMap<String, String>, b: &BTreeMap<String, String>| {
        let mut by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (folder, id) in a.iter().filter(|(n, _)| !b.contains_key(*n)) {
            by_id.entry(id.clone()).or_default().push(folder.clone());
        }
        by_id
    };
    let (left_mine, mut left_game) = (left(&my, &their), left(&their, &my));
    for (id, folders) in left_mine {
        let twin = match (folders.as_slice(), left_game.get(&id).map(Vec::as_slice)) {
            ([_], Some([twin])) => Some(twin.clone()),
            _ => None,
        };
        if twin.is_some() {
            left_game.remove(&id);
        }
        for f in folders {
            let there = twin.clone().unwrap_or_else(|| f.clone());
            pairs.push((f, there));
        }
    }
    pairs.extend(left_game.into_values().flatten().map(|f| (f.clone(), f)));

    let mut out = Vec::new();
    for (a, b) in pairs {
        out.push(compare_mod(
            &mine.join(&a),
            &game.join(&b),
            my.get(&a),
            their.get(&b),
        )?);
    }
    out.sort_by_key(|p| (p.name.to_lowercase(), p.mine.clone()));
    Ok(out)
}

/// Folder name → mod id of every mod in a staging area.
fn mods_in(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    Ok(fs::read_dir(dir)
        .map_err(|e| format!("couldn't read {}: {e}", dir.display()))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = ModFolder::new(e.path()).mod_id()?;
            (!name.starts_with('.')).then_some((name, id))
        })
        .collect())
}

fn compare_mod(
    mine: &Path,
    game: &Path,
    my_id: Option<&String>,
    their_id: Option<&String>,
) -> Result<Pair, String> {
    let (in_mine, in_game) = (my_id.is_some(), their_id.is_some());
    let mut files = Vec::new();
    let mut same = 0;
    let linked = matches!((mine.canonicalize(), game.canonicalize()), (Ok(a), Ok(b)) if a == b);
    // A folder can be there without being a mod yet, so look at both.
    let a = files_in(mine)?;
    let b = if linked { a.clone() } else { files_in(game)? };
    for rel in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        let (x, y) = (a.get(rel), b.get(rel));
        let how = match (x, y) {
            (Some(_), None) => How::OnlyMine,
            (None, Some(_)) => How::OnlyGame,
            (Some(x), Some(y)) => {
                let (p, q) = (mine.join(rel), game.join(rel));
                let equal = linked
                    || x == y
                    || (x.0 == y.0
                        && same_contents(&p, &q)
                            .map_err(|e| format!("couldn't compare {}: {e}", p.display()))?);
                if equal {
                    same += 1;
                    continue;
                }
                match x.1.cmp(&y.1) {
                    std::cmp::Ordering::Greater => How::NewerMine,
                    std::cmp::Ordering::Less => How::NewerGame,
                    std::cmp::Ordering::Equal => How::SameAge,
                }
            }
            (None, None) => continue,
        };
        files.push(FileDiff {
            rel: rel.clone(),
            how,
            mine_len: x.map_or(0, |x| x.0),
            game_len: y.map_or(0, |y| y.0),
        });
    }
    let modio_id = [game, mine].iter().find_map(|r| {
        let t = fs::read_to_string(r.join(MODIO_ID_FILE)).ok()?;
        Some(t.trim().to_string()).filter(|t| !t.is_empty())
    });
    Ok(Pair {
        name: crate::modio::display_name(if in_mine { mine } else { game }),
        mine: mine.to_path_buf(),
        game: game.to_path_buf(),
        in_mine,
        in_game,
        files,
        same,
        modio_id,
        other_mod: in_mine && in_game && my_id != their_id,
    })
}

type Stamp = (u64, SystemTime);

/// Size and time of every file below `root`, following links.
fn files_in(root: &Path) -> Result<BTreeMap<String, Stamp>, String> {
    fn walk(
        dir: &Path,
        rel: &str,
        above: &mut Vec<PathBuf>,
        out: &mut BTreeMap<String, Stamp>,
    ) -> io::Result<()> {
        // A link back to a folder it's in would never end.
        let real = dir.canonicalize()?;
        if above.contains(&real) {
            return Ok(());
        }
        above.push(real);
        for e in fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().into_string().map_err(|n| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unreadable file name {n:?}"),
                )
            })?;
            if name.starts_with('.') {
                continue;
            }
            let rel = format!("{rel}{name}");
            let meta = fs::metadata(e.path())?;
            if meta.is_dir() {
                walk(&e.path(), &format!("{rel}/"), above, out)?;
            } else {
                out.insert(rel, (meta.len(), meta.modified()?));
            }
        }
        above.pop();
        Ok(())
    }
    let mut out = BTreeMap::new();
    if root.is_dir() {
        walk(root, "", &mut Vec::new(), &mut out)
            .map_err(|e| format!("couldn't read {}: {e}", root.display()))?;
    }
    Ok(out)
}

fn same_contents(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut x, mut y) = (Vec::new(), Vec::new());
    loop {
        x.clear();
        y.clear();
        (&mut a).take(1 << 18).read_to_end(&mut x)?;
        (&mut b).take(1 << 18).read_to_end(&mut y)?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
    }
}

/// What [`apply`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    pub to_game: usize,
    pub to_mine: usize,
    pub removed: usize,
    /// Where replaced and removed files were kept, if there were any.
    pub backup: Option<PathBuf>,
}

/// Do `acts` (one per file of the pair, see [`Pair::plan`]) for each pair. Files keep
/// their time, so the next comparison is quick. Nothing is touched if any file would
/// go into a folder in `protected`; an error later on names the file it stopped at.
pub fn apply(
    jobs: &[(Pair, Vec<Act>)],
    backup_dir: &Path,
    protected: &[PathBuf],
) -> Result<Done, String> {
    let steps: Vec<(Act, PathBuf, PathBuf)> = jobs
        .iter()
        .flat_map(|(p, acts)| p.files.iter().zip(acts).map(move |(f, a)| (p, f, *a)))
        .filter_map(|(p, f, act)| {
            let (mine, game) = (p.mine.join(&f.rel), p.game.join(&f.rel));
            match act {
                Act::Leave => None,
                Act::ToGame | Act::RemoveMine => Some((act, mine, game)),
                Act::ToMine | Act::RemoveGame => Some((act, game, mine)),
            }
        })
        .collect();
    // `from` is what's copied or removed; `to` is where a copy goes.
    let changed = |(act, from, to): &(Act, PathBuf, PathBuf)| match act {
        Act::RemoveMine | Act::RemoveGame => from.clone(),
        _ => to.clone(),
    };
    if let Some(p) = steps
        .iter()
        .map(changed)
        .find(|p| is_protected(p, protected))
    {
        return Err(format!(
            "{} is in the game or Mod Hub folder, which the editor never writes to.",
            p.display()
        ));
    }
    let backup = backup_dir.join(timestamp_folder());
    let mut done = Done::default();
    for step in &steps {
        let target = changed(step);
        let (act, from, to) = step;
        let r = (|| -> io::Result<()> {
            if target.is_file() {
                copy_file(&target, &backup.join(strip_root(&target)))?;
                done.backup = Some(backup.clone());
            }
            match act {
                Act::ToGame | Act::ToMine => copy_file(from, to),
                _ => fs::remove_file(from),
            }
        })();
        if let Err(e) = r {
            let kept = done.backup.as_ref().map_or(String::new(), |b| {
                format!(" What they replaced is in {}.", b.display())
            });
            return Err(format!(
                "Stopped at {}: {e}. {} of {} files were done before it.{kept}",
                target.display(),
                done.to_game + done.to_mine + done.removed,
                steps.len()
            ));
        }
        match act {
            Act::ToGame => done.to_game += 1,
            Act::ToMine => done.to_mine += 1,
            _ => {
                done.removed += 1;
                // Folders this leaves empty go too, but never the mod's own.
                let roots = jobs.iter().flat_map(|(p, _)| [&p.mine, &p.game]);
                if let Some(root) = roots.into_iter().find(|r| from.starts_with(r)) {
                    for d in from.ancestors().skip(1).take_while(|d| d != root) {
                        if fs::remove_dir(d).is_err() {
                            break;
                        }
                    }
                }
            }
        }
    }
    Ok(done)
}

/// Copy by way of a temporary file, so the target is never half written.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut src = fs::File::open(from)?;
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    let name = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = to.with_file_name(format!(".{name}.tpf3me-tmp"));
    let r = (|| {
        let mut dst = fs::File::create(&tmp)?;
        io::copy(&mut src, &mut dst)?;
        dst.set_modified(src.metadata()?.modified()?)?;
        dst.sync_all()?;
        drop(dst);
        fs::rename(&tmp, to)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}
