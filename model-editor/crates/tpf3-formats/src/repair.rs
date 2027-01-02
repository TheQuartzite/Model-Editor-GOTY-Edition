//! Problems that Validate finds and the editor can put right by itself.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::fileops::looks_like_file;
use crate::lua::{string_tokens, Edits, Span};
use crate::mdl::Mdl;
use crate::modjson::{ModJson, SEVERITIES, SEVERITY_KEYS};
use crate::needs;
use crate::panwell::CutModel;
use crate::path::{ResPath, Resolved, Scope};
use crate::ride::{self, Loose};
use crate::rise::script;
use crate::running::{self, Idle};
use crate::scene::ModelLocation;
use crate::texture;
use crate::workspace::{Location, Workspace};
use crate::write::WritePlan;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Repair {
    /// `severityAdd` and `severityRemove` in mod.json, in the spelling the game reads,
    /// and the fields that the game's own mods have besides.
    Severity,
    /// The mip levels that textures lack.
    Mipmaps,
    /// Parts that hang beside the body rather than on it, so the game lets them drift
    /// from it.
    Loose,
    /// Wheels of road vehicles that the vehicle doesn't list, so the game never turns them.
    Wheels,
    /// Doors that the game never opens, as the vehicle has others for one side only.
    Doors,
    /// Paths to the game's own files that leave out its `::`, so the game looks for them
    /// in the mod.
    GamePaths,
    /// Mods that files of this one come from and mod.json doesn't list, or not in full.
    Dependencies,
    /// Paths to files of a mod that this one needs, without that mod's id.
    ModPaths,
    /// Pantograph scripts of a test build that call what the game's Lua lacks.
    Pantographs,
}

impl Repair {
    pub fn about(self) -> &'static str {
        match self {
            Repair::Severity => "Correct the spelling in mod.json and add the fields it lacks beside the game's own mods",
            Repair::Mipmaps => {
                "Add the smaller sizes to every texture of the mod that lacks them. The full size stays as it is"
            }
            Repair::Loose => {
                "Attach them to the body in every model of the mod. They stay where they are in the preview"
            }
            Repair::Wheels => "Give them the names the vehicle lists, or list them as wheels, in every model of the mod. Front ones steer, the others only roll",
            Repair::Doors => {
                "Give them the animations they have in the next LOD, or have them open at stops on either side, in every model of the mod"
            }
            Repair::GamePaths => {
                "Put :: before the paths of the game's own files, in every model, material, sound set, set of vehicles and scenery file of the mod. Files that the mod has itself are left alone"
            }
            Repair::Dependencies => "List every mod whose files this one uses in mod.json, with all the fields that published mods write",
            Repair::ModPaths => {
                "Put the id of the needed mod before the paths of its files, in every model, material, sound set, set of vehicles and scenery file of the mod"
            }
            Repair::Pantographs => "Replace that call in every pantograph script of the mod. The models stay as they are",
        }
    }

    /// The files it changes in this mod.
    pub fn plan(self, ws: &Workspace) -> Result<WritePlan, String> {
        let folder = &ws.current;
        let mut plan = WritePlan::new();
        match self {
            Repair::Severity => {
                let path = folder.mod_json_path();
                let text = fs::read_to_string(&path)
                    .map_err(|e| format!("can't read {}: {e}", path.display()))?;
                plan.add(path, complete(&severities(&text)));
            }
            Repair::Mipmaps => {
                let short: Vec<PathBuf> = folder
                    .content_files()
                    .into_iter()
                    .map(|rel| folder.content_dir().join(rel))
                    .filter(|p| short_of_levels(p).is_some())
                    .collect();
                // A few at a time: large ones take a while each, and much memory.
                let at_once = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
                for some in short.chunks(at_once) {
                    let done: Vec<_> = std::thread::scope(|s| {
                        let jobs: Vec<_> = some.iter().map(|p| s.spawn(|| whole(p))).collect();
                        jobs.into_iter()
                            .map(|j| j.join().unwrap_or_else(|_| Err("it can't be read".into())))
                            .collect()
                    });
                    for (path, done) in some.iter().zip(done) {
                        let done = done.map_err(|e| format!("{}: {e}", path.display()))?;
                        if let Some(b) = done {
                            plan.add(path, b);
                        }
                    }
                }
            }
            Repair::Loose => every_model(ws, &mut plan, |path, mdl| {
                ride::attach(mdl, &loose_parts(ws, path, mdl))
            })?,
            Repair::Wheels => every_model(ws, &mut plan, |path, mdl| {
                let named = running::name_back(mdl)?;
                let now = named.as_ref().unwrap_or(mdl);
                let turning = running::set_turning(now, &idle_wheels(ws, path, now))?;
                Ok(turning.or(named))
            })?,
            Repair::Doors => every_model(ws, &mut plan, |_, mdl| {
                let dressed = running::dress_doors(mdl)?;
                let freed = running::free_doors(dressed.as_ref().unwrap_or(mdl))?;
                Ok(freed.or(dressed))
            })?,
            Repair::GamePaths => every_path(ws, &mut plan, |rel, src| {
                let found = game_paths(ws, rel, src).into_iter();
                found
                    .map(|(span, path)| (span, format!("::{path}")))
                    .collect()
            })?,
            Repair::Dependencies => {
                for (path, _, after) in needs::repaired(ws)? {
                    plan.add(path, after);
                }
            }
            Repair::Pantographs => {
                for rel in folder.content_files() {
                    let path = folder.content_dir().join(&rel);
                    let text = match script::is_ours(&rel) {
                        true => fs::read_to_string(&path).unwrap_or_default(),
                        false => continue,
                    };
                    if let Some((new, _)) = script::mended(&rel, &text) {
                        plan.add(path, new);
                    }
                }
            }
            Repair::ModPaths => {
                let listed = needs::Listed::of(ws);
                every_path(ws, &mut plan, |rel, src| {
                    needs::stray_paths(ws, &listed, rel, src)
                })?;
            }
        }
        Ok(plan)
    }
}

/// Write the definition files of the mod with the strings replaced that `mend` finds.
fn every_path(
    ws: &Workspace,
    plan: &mut WritePlan,
    mend: impl Fn(&str, &str) -> Vec<(Span, String)>,
) -> Result<(), String> {
    let files = ws.current.content_files().into_iter();
    for rel in files.filter(|f| needs::has_paths(f)) {
        let path = ws.current.content_dir().join(&rel);
        // One that can't be read has a message of its own.
        let Ok(src) = fs::read_to_string(&path) else {
            continue;
        };
        let found = mend(&rel, &src);
        if found.is_empty() {
            continue;
        }
        let mut e = Edits::new();
        for (span, new) in found {
            e.replace_string(span, &new);
        }
        let text = e.apply(&src);
        plan.add(&path, text.map_err(|e| format!("{}: {e}", path.display()))?);
    }
    Ok(())
}

/// Write the models of the mod that `mend` changes.
fn every_model(
    ws: &Workspace,
    plan: &mut WritePlan,
    mend: impl Fn(&Path, &Mdl) -> Result<Option<Mdl>, String>,
) -> Result<(), String> {
    let folder = &ws.current;
    for rel in folder.content_files() {
        let path = folder.content_dir().join(rel);
        if path.extension().is_none_or(|e| e != "mdl") {
            continue;
        }
        // One that can't be read has a message of its own.
        let Some(mdl) = fs::read_to_string(&path)
            .ok()
            .and_then(|t| Mdl::parse(t).ok())
        else {
            continue;
        };
        let new = mend(&path, &mdl).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(new) = new {
            plan.add(path, new.file.src);
        }
    }
    Ok(())
}

/// True if there is such a file, or a definition written without its `.lua` or `.tl`.
/// `None` if that can't be told.
pub fn is_there(ws: &Workspace, at: &Resolved) -> Option<bool> {
    let mut sure = true;
    for end in ["", ".lua", ".tl"] {
        let content_path = format!("{}{end}", at.content_path);
        match ws.locate(&Resolved {
            scope: at.scope.clone(),
            content_path,
        }) {
            Location::Found(_) => return Some(true),
            Location::Missing(_) => {}
            Location::Unknown(_) => sure = false,
        }
    }
    sure.then_some(false)
}

/// Paths in the file at `rel` such as `/vehicle/shared/default_road.trf` that lead into the mod, which has no
/// such file, while the game has. The game's own models are written so, and a copy of one
/// in a mod must say `::/vehicle/...`. Without the game folder, only what lies in a
/// `shared` folder for vehicles is taken for the game's.
pub fn game_paths(ws: &Workspace, rel: &str, src: &str) -> Vec<(Span, String)> {
    let strings = string_tokens(src).unwrap_or_default().into_iter();
    strings
        .filter(|t| !t.joined && looks_like_file(&t.text))
        .filter_map(|t| {
            let path = ResPath::parse(&t.text).ok()?;
            let own = path.resolve(rel, &Scope::Current);
            if own.scope != Scope::Current || is_there(ws, &own) != Some(false) {
                return None;
            }
            let games = Resolved {
                scope: Scope::BaseGame,
                content_path: own.content_path.clone(),
            };
            // `/vehicle/shared/…` and `/vehicle/train/shared/…`: mods have `shared`
            // folders of their own elsewhere.
            let shared = || {
                let dirs: Vec<&str> = own.content_path.split('/').collect();
                path.absolute
                    && dirs[0] == "vehicle"
                    && dirs.iter().skip(1).take(2).any(|d| *d == "shared")
            };
            is_there(ws, &games)
                .unwrap_or_else(shared)
                .then(|| (t.span, format!("/{}", own.content_path)))
        })
        .collect()
}

/// Wheels of a road vehicle that it doesn't list. Reads its meshes only if there may be
/// any.
pub fn idle_wheels(ws: &Workspace, file: &Path, mdl: &Mdl) -> Vec<Idle> {
    if !running::may_idle(mdl) {
        return Vec::new();
    }
    let model = CutModel::load(ws, &ModelLocation::find(ws, file), mdl);
    let first = model.lods.first();
    first.map_or_else(Vec::new, |list| running::idle_wheels(mdl, list))
}

/// Parts of a model that the game lets drift from the body. Reads its meshes only if
/// there may be any.
pub fn loose_parts(ws: &Workspace, file: &Path, mdl: &Mdl) -> Vec<Loose> {
    if !ride::may_be_loose(mdl) {
        return Vec::new();
    }
    let model = CutModel::load(ws, &ModelLocation::find(ws, file), mdl);
    ride::loose(mdl, &model.lods)
}

fn whole(path: &Path) -> Result<Option<Vec<u8>>, String> {
    texture::with_all_levels(&fs::read(path).map_err(|e| e.to_string())?)
}

/// The size of a `.dds` and its number of mip levels, if some are missing.
pub fn short_of_levels(path: &Path) -> Option<(u32, u32, u32)> {
    if !path.extension()?.eq_ignore_ascii_case("dds") {
        return None;
    }
    let mut head = [0; 128];
    File::open(path).ok()?.read_exact(&mut head).ok()?;
    texture::dds_levels(&head).filter(|(w, h, n)| *n < texture::levels_for(*w, *h))
}

/// `mod.json` with the fields a new one has and this one lacks. As it was if it has all.
fn complete(text: &str) -> String {
    let Ok(mut m) = ModJson::read(text) else {
        return text.to_string();
    };
    let had = m.extra.len();
    for (k, v) in ModJson::new("").extra {
        m.extra.entry(k).or_insert(v);
    }
    if m.extra.len() == had {
        return text.to_string();
    }
    m.to_json()
}

/// `mod.json` with both severities spelt right, and otherwise as it was.
fn severities(text: &str) -> String {
    let mut text = text.to_string();
    // Port a mod wrote both like this up to 0.7.0, and meant what a new mod has.
    let ours = serde_json::from_str::<Value>(&text)
        .is_ok_and(|v| SEVERITY_KEYS.iter().all(|k| v[*k] == "WARNING"));
    for key in SEVERITY_KEYS {
        let quoted = format!("\"{key}\"");
        let Some(from) = text.find(&quoted).map(|i| i + quoted.len()) else {
            continue;
        };
        let Some(from) = text[from..].find(':').map(|i| from + i + 1) else {
            continue;
        };
        let from = from + text[from..].len() - text[from..].trim_start().len();
        let len = text[from..].find([',', '}', '\n']).unwrap_or(0);
        let old = text[from..from + len].trim_end();
        let to = from + old.len();
        let word = serde_json::from_str::<Value>(old)
            .ok()
            .and_then(|v| v.as_str().map(str::to_lowercase));
        let new = SEVERITIES
            .iter()
            .find(|s| word.as_deref() == Some(&s.to_lowercase()))
            .filter(|_| !(ours && key == "severityAdd"))
            .unwrap_or(if key == "severityAdd" {
                &"None"
            } else {
                &"Warning"
            });
        text.replace_range(from..to, &format!("\"{new}\""));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::validate;
    use crate::workspace::Workspace;

    #[test]
    fn only_the_severities_change() {
        let old = "{\n  \"modId\": \"a\",\n  \"severityAdd\": \"WARNING\",\n  \"severityRemove\" : \"none\"\n}\n";
        let new = "{\n  \"modId\": \"a\",\n  \"severityAdd\": \"Warning\",\n  \"severityRemove\" : \"None\"\n}\n";
        assert_eq!(severities(old), new);
        assert_eq!(severities(new), new);
        assert_eq!(
            severities("{\"severityAdd\":3}"),
            "{\"severityAdd\":\"None\"}"
        );
    }

    #[test]
    fn what_port_a_mod_wrote_before() {
        let old = r#"{"severityAdd":"WARNING","severityRemove":"WARNING"}"#;
        let new = r#"{"severityAdd":"None","severityRemove":"Warning"}"#;
        assert_eq!(severities(old), new);
    }

    /// What we write ourselves has the fields of the game's own mods and nothing to repair.
    #[test]
    fn a_new_mod_json_is_complete() {
        let text = crate::modjson::ModJson::new("a").to_json();
        assert_eq!(complete(&severities(&text)), text);
        let short = r#"{ "modId": "a", "revision": 1, "severityAdd": "NONE" }"#;
        let whole = complete(&severities(short));
        let read = |t: &str| serde_json::from_str::<Value>(t).unwrap();
        assert_eq!(read(&whole), read(&text));
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            serde_json::json!({
                "dependencies": null, "incompatibilities": null, "modId": "a", "options": null,
                "params": [], "postRunScript": { "fileName": "" }, "preRunScript": { "fileName": "" },
                "revision": 1, "runScript": { "fileName": "" },
                "severityAdd": "None", "severityRemove": "Warning"
            })
        );
    }

    #[test]
    fn found_and_put_right() {
        let tmp = tempfile::tempdir().unwrap();
        let tex = tmp.path().join("content/x/tex");
        fs::create_dir_all(&tex).unwrap();
        let picture = image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 20, 20, 255]));
        let lone = texture::encode_dds(&[picture], texture::DdsKind::Bc1);
        fs::write(tex.join("a.dds"), &lone).unwrap();
        fs::write(
            tmp.path().join("content/x/a.mtl"),
            "function data() return { type = \"PHYSICAL\", params = { map_albedo = { fragmentSamplers = { albedoTex = { fileName = \"tex/a.dds\" } } } } } end",
        )
        .unwrap();
        fs::write(
            tmp.path().join("mod.json"),
            r#"{ "modId": "a", "revision": 1, "severityAdd": "WARNING" }"#,
        )
        .unwrap();
        let ws = Workspace::new(tmp.path());
        let found = || -> Vec<Repair> {
            let r = validate(&ws);
            r.issues.iter().filter_map(|i| i.repair).collect()
        };
        assert_eq!(found(), [Repair::Mipmaps, Repair::Severity]);
        for r in found() {
            for c in r.plan(&ws).unwrap().preview() {
                assert!(c.path.starts_with(tmp.path()));
            }
            let opts = crate::write::CommitOptions {
                allow_overwrite: true,
                backup_dir: None,
                protected: Vec::new(),
            };
            r.plan(&ws).unwrap().commit(&opts).unwrap();
        }
        assert_eq!(found(), []);
        let new = fs::read(tex.join("a.dds")).unwrap();
        // Untouched where it was, and 7 levels from 64x32 down.
        assert_eq!(new[128..lone.len()], lone[128..]);
        assert_eq!(texture::dds_levels(&new), Some((64, 32, 7)));
    }
}
