//! What the game asks of the mods that a mod needs, and how MCE sees to it.
//!
//! By the wiki (Mod Definition) and the game's own `mod_util`, a mod that needs another
//! one works only if that one is installed where the game looks, has a revision within the
//! limits in `mod.json`, and is active and loaded first. Its files are reached only as
//! `its_id::/path`: without the id the game looks in the mod itself.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::deps;
use crate::fileops::looks_like_file;
use crate::lua::Span;
use crate::mdl::Mdl;
use crate::modjson::{ModInfo, ModJson, ModRef};
use crate::parts::{dependencies, Rewrite};
use crate::path::{ResPath, Resolved, Scope};
use crate::repair::is_there;
use crate::workspace::{ModFolder, Workspace};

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
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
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
            queue.push_back((theirs, Some(name_of(ws, id))));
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
    let ids = named(ws, texts.iter().map(String::as_str));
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
                serde_json::from_str(&before).map_err(|e| format!("can't read mod.json: {e}"))?;
            if !sparse(&mj).is_empty() {
                out.push((path, before, filled(ws, &mj).to_json()));
            }
        }
    }
    Ok(out)
}

/// The mods that `mod.json` lists and MCE knows, with their `content/` folder.
pub fn listed(ws: &Workspace) -> BTreeMap<String, PathBuf> {
    (read_mod_json(&ws.current).into_iter())
        .flat_map(|m| m.dependencies)
        .filter_map(|d| {
            let content = ws.other_mods.get(&d.target.mod_id)?.clone();
            Some((d.target.mod_id, content))
        })
        .collect()
}

/// Paths in the model at `rel` to files that neither this mod nor the game has, while
/// exactly one of the `listed` mods has them, and how to write them so the game finds them.
pub fn stray_paths(
    ws: &Workspace,
    listed: &BTreeMap<String, PathBuf>,
    rel: &str,
    mdl: &Mdl,
) -> Vec<(Span, String)> {
    if listed.is_empty() {
        return Vec::new();
    }
    let strings = mdl.file.all_strings().into_iter();
    strings
        .filter(|(s, _)| looks_like_file(s))
        .filter_map(|(s, span)| {
            let path = ResPath::parse(s).ok()?;
            let own = path.resolve(rel, &Scope::Current);
            if own.scope != Scope::Current || is_there(ws, &own) != Some(false) {
                return None;
            }
            let within = |scope: Scope| Resolved {
                scope,
                content_path: own.content_path.clone(),
            };
            if is_there(ws, &within(Scope::BaseGame)) == Some(true) {
                return None;
            }
            let mut has = listed
                .keys()
                .filter(|id| is_there(ws, &within(Scope::Mod((*id).clone()))) == Some(true));
            let id = has.next()?;
            has.next()
                .is_none()
                .then(|| (span, format!("{id}::/{}", own.content_path)))
        })
        .collect()
}
