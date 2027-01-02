//! What the game asks of the mods that a mod needs, and how MCE sees to it.
//!
//! By the wiki (Mod Definition) and the game's own `mod_util`, a mod that needs another
//! one works only if that one is installed where the game looks, has a revision within the
//! limits in `mod.json`, and is active and loaded first. Its files are reached only as
//! `its_id::/path`: without the id the game looks in the mod itself.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::defs::{self, Named};
use crate::deps;
use crate::fileops::looks_like_file;
use crate::lua::{string_tokens, Span};
use crate::modjson::{ModInfo, ModJson, ModRef};
use crate::parts::{dependencies, Rewrite};
use crate::path::{ResPath, Resolved, Scope};
use crate::repair::is_there;
use crate::validate::swap_texture_ext;
use crate::workspace::{Location, ModFolder, Workspace};

/// Something about a needed mod that the game will object to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// The mod won't run like this, as against one that only this computer lacks.
    pub sure: bool,
    pub message: String,
    pub hint: &'static str,
}

fn read_mod_json(folder: &ModFolder) -> Option<ModJson> {
    let text = fs::read_to_string(folder.mod_json_path()).ok()?;
    ModJson::read(&text).ok()
}

/// The folder of a mod MCE knows: the copy the game reads, if there is one.
fn folder_of(ws: &Workspace, id: &str) -> Option<ModFolder> {
    let known = || ws.other_mods.get(id)?.parent().map(Path::to_path_buf);
    ws.game_mods
        .get(id)
        .cloned()
        .or_else(known)
        .map(ModFolder::new)
}

/// The name players see, or the id if the mod isn't on this computer.
pub fn name_of(ws: &Workspace, id: &str) -> String {
    folder_of(ws, id)
        .and_then(|f| fs::read_to_string(f.mod_info_path()).ok())
        .and_then(|t| serde_json::from_str::<ModInfo>(t.trim_start_matches('\u{feff}')).ok())
        .map_or_else(|| id.to_string(), |i| i.name)
}

fn takes(m: &ModRef, revision: u32) -> bool {
    let limit = |x: Option<i64>| x.filter(|x| *x != -1);
    limit(m.revision_min).is_none_or(|x| i64::from(revision) >= x)
        && limit(m.revision_max).is_none_or(|x| i64::from(revision) <= x)
}

/// What stands in the way of the mods this one needs, and of those that they need.
pub fn troubles(ws: &Workspace) -> Vec<Trouble> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = ws.current_id.iter().cloned().collect();
    let mut queue: VecDeque<(ModJson, Option<String>)> = read_mod_json(&ws.current)
        .map(|m| (m, None))
        .into_iter()
        .collect();
    while let Some((mj, whose)) = queue.pop_front() {
        for d in &mj.dependencies {
            let id = &d.target.mod_id;
            if d.optional == Some(true) || !seen.insert(id.clone()) {
                continue;
            }
            let by = whose
                .as_ref()
                .map_or_else(|| "this mod".to_string(), |w| format!("\"{w}\""));
            let name = (d.mod_info.as_ref())
                .and_then(|i| i.display_name.clone())
                .filter(|n| !n.is_empty() && n != id)
                .map_or_else(|| format!("'{id}'"), |n| format!("\"{n}\" ('{id}')"));
            let Some(folder) = folder_of(ws, id) else {
                out.push(Trouble {
                    sure: false,
                    message: format!("{by} needs {name}, which isn't on this computer"),
                    hint: "subscribe to it in the Mod Hub, or tell MCE where it is in Tools › Dependencies",
                });
                continue;
            };
            if ws.game_sees(id) == Some(false) {
                out.push(Trouble {
                    sure: true,
                    message: format!(
                        "{by} needs {name}, which the game doesn't find: it is only in {}",
                        folder.root.display()
                    ),
                    hint: "copy it to the staging area the game reads (Tools › Staging areas), then switch it on in the game's mod list",
                });
            }
            let Some(theirs) = read_mod_json(&folder) else {
                continue;
            };
            if !takes(&d.target, theirs.revision) {
                let limit = |x: Option<i64>| {
                    x.filter(|x| *x != -1)
                        .map_or_else(|| "any".to_string(), |x| x.to_string())
                };
                out.push(Trouble {
                    sure: true,
                    message: format!(
                        "{by} accepts revisions {} to {} of {name}, but the one here is {}",
                        limit(d.target.revision_min),
                        limit(d.target.revision_max),
                        theirs.revision
                    ),
                    hint: "in mod.json, -1 as revisionMin or revisionMax means no limit",
                });
            }
            let back = ws.current_id.as_ref().filter(|own| {
                let mut deps = theirs.dependencies.iter();
                deps.any(|d| d.target.mod_id == **own && d.optional != Some(true))
            });
            if let Some(own) = back {
                out.push(Trouble {
                    sure: true,
                    message: format!("{name} needs '{own}' in turn, so each waits for the other"),
                    hint: "the game can't load both first: take one out of the other's mod.json, and keep shared files in one of the two",
                });
            }
            queue.push_back((theirs, Some(name_of(ws, id))));
        }
    }
    out
}

/// Folders side by side that hold the same mod, by its id: the game takes only one of
/// them. Looks in the mods folders and where the game looks, for it and the mods it lists.
pub fn twins(ws: &Workspace) -> Vec<Trouble> {
    let mut ids: BTreeSet<String> = ws.current_id.iter().cloned().collect();
    let deps = read_mod_json(&ws.current).map(|m| m.dependencies);
    ids.extend(deps.into_iter().flatten().map(|d| d.target.mod_id));
    let places: BTreeSet<&PathBuf> = ws.mods_dirs.iter().chain(&ws.game_dirs).collect();
    let mut out = Vec::new();
    for place in places {
        let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for e in fs::read_dir(place).into_iter().flatten().flatten() {
            if let Some(id) = ModFolder::new(e.path())
                .mod_id()
                .filter(|i| ids.contains(i))
            {
                let name = e.file_name().to_string_lossy().into_owned();
                found.entry(id).or_default().push(name);
            }
        }
        for (id, mut names) in found.into_iter().filter(|(_, n)| n.len() > 1) {
            names.sort();
            out.push(Trouble {
                // A spare copy does no harm where the game doesn't look.
                sure: ws.game_dirs.contains(place),
                message: format!(
                    "the folders {} in {} all hold a mod with the id '{id}', and the game shows only one of them",
                    names.join(", "),
                    place.display()
                ),
                hint: "give each its own modId, or move the spare copies somewhere else",
            });
        }
    }
    out
}

/// Entries of `dependencies` without all the fields that published mods write.
pub fn sparse(mj: &ModJson) -> Vec<&str> {
    (mj.dependencies.iter())
        .filter(|d| {
            let info = d.mod_info.as_ref();
            d.load_before.is_none()
                || d.optional.is_none()
                || d.target.revision_min.is_none()
                || d.target.revision_max.is_none()
                || info.is_none_or(|i| i.display_name.is_none() || i.url.is_none())
        })
        .map(|d| d.target.mod_id.as_str())
        .collect()
}

/// `mod.json` with every dependency filled in, with what leaving a field out means.
pub fn filled(ws: &Workspace, mj: &ModJson) -> ModJson {
    let mut mj = mj.clone();
    for d in &mut mj.dependencies {
        let name = name_of(ws, &d.target.mod_id);
        d.complete(&name);
    }
    mj
}

/// Mods whose files these texts name, that are on this computer.
fn named<'a>(ws: &Workspace, texts: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    texts
        .flat_map(deps::scoped_ids)
        .filter(|id| ws.other_mods.contains_key(id) && !ws.is_current(&Scope::Mod(id.clone())))
        .collect()
}

/// Files about to be saved: if they name files of mods that `mod.json` doesn't list, add
/// it (and `modinfo.json`), so that they are listed. Returns what to tell the person.
pub fn add_to(ws: &Workspace, files: &mut Vec<(PathBuf, Option<Vec<u8>>)>) -> Vec<String> {
    let mod_json = ws.current.mod_json_path();
    if files.iter().any(|(p, _)| *p == mod_json) {
        return Vec::new();
    }
    let ids = named(
        ws,
        files.iter().filter_map(|(p, bytes)| {
            let name = p.to_string_lossy();
            // Scripts look whether a mod is there, and do without it if not.
            let counts = deps::is_text_kind(&name) && !deps::is_script(&name);
            std::str::from_utf8(bytes.as_deref().filter(|_| counts)?).ok()
        }),
    );
    let mut notes = BTreeSet::new();
    match dependencies(ws, &ids, &mut notes) {
        Ok(more) => files.extend(more.into_iter().map(|(p, _, t)| (p, Some(t.into_bytes())))),
        Err(e) => {
            notes.insert(format!("Its dependency isn't in mod.json yet: {e}"));
        }
    }
    notes.into_iter().collect()
}

/// Everything about this mod's dependencies that can be put right in its own files.
pub fn repaired(ws: &Workspace) -> Result<Vec<Rewrite>, String> {
    let content = ws.current.content_dir();
    let texts: Vec<String> = (ws.current.content_files().into_iter())
        .filter(|f| deps::is_text_kind(f) && !deps::is_script(f))
        .filter_map(|f| fs::read_to_string(content.join(f)).ok())
        .collect();
    let mut ids = named(ws, texts.iter().map(String::as_str));
    // And what the borrowed files take from mods that their own mod doesn't list.
    ids.extend(
        follow(ws, &borrowed(ws))
            .unlisted
            .into_iter()
            .map(|(_, id)| id),
    );
    let mut out = dependencies(ws, &ids, &mut BTreeSet::new())?;
    let path = ws.current.mod_json_path();
    match out.iter_mut().find(|(p, ..)| *p == path) {
        Some((_, _, after)) => {
            let mj: ModJson = serde_json::from_str(after).map_err(|e| e.to_string())?;
            *after = filled(ws, &mj).to_json();
        }
        None => {
            let before = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let mj: ModJson =
                ModJson::read(&before).map_err(|e| format!("can't read mod.json: {e}"))?;
            if !sparse(&mj).is_empty() {
                out.push((path, before, filled(ws, &mj).to_json()));
            }
        }
    }
    Ok(out)
}

/// The mods that `mod.json` lists and MCE knows, with their `content/` folder.
fn listed(ws: &Workspace) -> BTreeMap<String, PathBuf> {
    (read_mod_json(&ws.current).into_iter())
        .flat_map(|m| m.dependencies)
        .filter_map(|d| {
            let content = ws.other_mods.get(&d.target.mod_id)?.clone();
            Some((d.target.mod_id, content))
        })
        .collect()
}

/// The definition files whose paths are checked and mended: models, materials, sound sets,
/// sets of vehicles and scenery, but no scripts, which may put names together.
pub fn has_paths(content_path: &str) -> bool {
    let lower = content_path.to_ascii_lowercase();
    lower.ends_with(".mdl")
        || lower.ends_with(".mtl")
        || lower.ends_with(".mu.lua")
        || crate::soundset::is_sound_set(&lower)
        || defs::kind(&lower).is_some()
}

/// The mods that `mod.json` lists, and where each of their files is, to find the one that a
/// path without an id means.
#[derive(Debug, Default)]
pub struct Listed {
    ids: Vec<String>,
    /// File name → the mods and content paths that have it.
    files: HashMap<String, Vec<(usize, String)>>,
}

impl Listed {
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn of(ws: &Workspace) -> Self {
        let mut out = Listed::default();
        for (id, content) in listed(ws) {
            for f in ModFolder::files_in(&content) {
                let name = f.rsplit('/').next().unwrap_or(&f).to_string();
                out.files.entry(name).or_default().push((out.ids.len(), f));
            }
            out.ids.push(id);
        }
        out
    }

    /// The only file of these mods at `own`, or else, for a path written relative to its
    /// file, the only one that ends in it: a material copied into another folder still says
    /// `tex/body.dds`.
    fn only(&self, own: &str, relative: Option<&str>) -> Option<(&str, &str)> {
        let name = own.rsplit('/').next()?;
        let alone = |fits: &dyn Fn(&str) -> bool| {
            // A definition is named without its `.lua`.
            let all = ["", ".lua", ".tl"].into_iter().flat_map(|end| {
                let named = self
                    .files
                    .get(&format!("{name}{end}"))
                    .into_iter()
                    .flatten();
                named.filter_map(move |(m, f)| Some((*m, f.strip_suffix(end)?)))
            });
            let mut fitting = all.filter(|(_, f)| fits(f));
            let first = fitting.next()?;
            fitting.next().is_none().then_some(first)
        };
        // Two mods with the same path: no telling which is meant.
        let (m, f) = alone(&|f| f == own).or_else(|| {
            let tail = format!("/{}", relative?);
            alone(&|f| f.ends_with(&tail))
        })?;
        Some((&self.ids[m], f))
    }
}

/// Paths in the file at `rel` to what neither this mod nor the game has, while exactly one
/// file of the `listed` mods fits, and how to write them so the game finds it.
pub fn stray_paths(ws: &Workspace, listed: &Listed, rel: &str, src: &str) -> Vec<(Span, String)> {
    if listed.is_empty() {
        return Vec::new();
    }
    let strings = string_tokens(src).unwrap_or_default().into_iter();
    strings
        .filter(|t| !t.joined)
        .filter_map(|t| {
            let (file, function) = match t.text.find(".script@") {
                Some(i) => t.text.split_at(i + ".script".len()),
                None => (t.text.as_str(), ""),
            };
            // Kinds such as `.street_template` are longer than other endings.
            if !looks_like_file(file) && defs::kind(&format!("{file}.lua")).is_none() {
                return None;
            }
            let path = ResPath::parse(file).ok()?;
            let own = path.resolve(rel, &Scope::Current);
            if own.scope != Scope::Current || is_there(ws, &own) != Some(false) {
                return None;
            }
            // A texture under its other ending, or a menu picture in its double size, is
            // this mod's own after all.
            if let Location::Missing(p) = ws.locate(&own) {
                if swap_texture_ext(&p).is_some_and(|p| p.is_file()) {
                    return None;
                }
            }
            if crate::asset_menu::picture_file(ws, &own).is_some() {
                return None;
            }
            let games = Resolved {
                scope: Scope::BaseGame,
                content_path: own.content_path.clone(),
            };
            if is_there(ws, &games) == Some(true) {
                return None;
            }
            let relative = (!path.absolute).then_some(path.path.as_str());
            let (id, found) = listed.only(&own.content_path, relative)?;
            Some((t.span, format!("{id}::/{found}{function}")))
        })
        .collect()
}

/// A path in another mod's file, which this mod uses, that leads nowhere.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Broken {
    /// The mod whose file names it, and that file.
    pub id: String,
    pub file: String,
    pub path: String,
    /// The other mod it leads to, if that one isn't on this computer.
    pub lacking: Option<String>,
}

/// Follow the files of other mods that this mod uses, down to the textures and sounds
/// they name in turn.
pub fn follow(ws: &Workspace, used: &BTreeSet<Resolved>) -> Deep {
    let mut out = Deep::default();
    let mut seen: BTreeSet<Resolved> = used.clone();
    let mut queue: Vec<Resolved> = used.iter().cloned().collect();
    let mut lists: BTreeMap<String, Option<ModJson>> = BTreeMap::new();
    while let Some(at) = queue.pop() {
        let Scope::Mod(id) = &at.scope else { continue };
        if !has_paths(&at.content_path) {
            continue;
        }
        let Location::Found(file) = ws.locate(&at) else {
            continue;
        };
        let Ok(src) = fs::read_to_string(file) else {
            continue;
        };
        let refs = defs::references(&src).unwrap_or_default();
        for r in refs.into_iter().filter(|r| r.named != Named::Picture) {
            let Ok(path) = ResPath::parse(&r.path) else {
                continue;
            };
            let mut to = path.resolve(&at.content_path, &at.scope);
            let Scope::Mod(other) = &to.scope else {
                continue;
            };
            if ws.is_current(&to.scope) || seen.contains(&to) {
                continue;
            }
            let broken = |lacking: Option<String>| Broken {
                id: id.clone(),
                file: at.content_path.clone(),
                path: r.path.clone(),
                lacking,
            };
            if other != id {
                let lists = lists
                    .entry(id.clone())
                    .or_insert_with(|| folder_of(ws, id).and_then(|f| read_mod_json(&f)));
                if !ws.other_mods.contains_key(other) {
                    out.broken.insert(broken(Some(other.clone())));
                    continue;
                }
                if lists.as_ref().is_none_or(|m| !m.depends_on(other)) {
                    out.unlisted.insert((id.clone(), other.clone()));
                }
            }
            if r.named == Named::WithoutLua {
                to.content_path.push_str(".lua");
            }
            match ws.locate(&to) {
                Location::Found(_) => {
                    if seen.insert(to.clone()) {
                        queue.push(to);
                    }
                }
                Location::Missing(p) => {
                    let other_end = swap_texture_ext(&p).is_some_and(|p| p.is_file());
                    if !other_end && !p.with_extension("tl").is_file() {
                        out.broken.insert(broken(None));
                    }
                }
                Location::Unknown(_) => {}
            }
        }
    }
    out
}

/// The files of other mods that the definition files of this one name.
fn borrowed(ws: &Workspace) -> BTreeSet<Resolved> {
    let mut out = BTreeSet::new();
    let content = ws.current.content_dir();
    for rel in (ws.current.content_files().into_iter()).filter(|f| has_paths(f)) {
        let src = fs::read_to_string(content.join(&rel)).unwrap_or_default();
        for r in defs::references(&src).unwrap_or_default() {
            let Ok(path) = ResPath::parse(&r.path) else {
                continue;
            };
            let mut at = path.resolve(&rel, &Scope::Current);
            if r.named == Named::WithoutLua {
                at.content_path.push_str(".lua");
            }
            if matches!(at.scope, Scope::Mod(_)) && !ws.is_current(&at.scope) {
                out.insert(at);
            }
        }
    }
    out
}

/// What [`follow`] found.
#[derive(Debug, Default)]
pub struct Deep {
    /// A mod whose files this one uses → one that they use and it doesn't list.
    pub unlisted: BTreeSet<(String, String)>,
    pub broken: BTreeSet<Broken>,
}
