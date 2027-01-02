//! The script that plays the pantographs.
//!
//! A model is animated by one transformator script. Trains' own doesn't look at the
//! overhead line (as far as the API reference shows, only the trams' does), so the
//! model gets one that calls the script it had before and then moves the
//! pantographs. It is made from that script's own `.trf.lua`, so wheels, doors,
//! lights, tilting and smoke go on as they did.

use std::path::{Path, PathBuf};

use crate::archive;
use crate::lua::{quote, LuaFile};
use crate::mdl::Mdl;
use crate::panto;
use crate::path::{absolute_form, ResPath, Resolved, Scope};
use crate::workspace::Workspace;

/// How the names of the scripts written here begin.
pub const PREFIX: &str = "pantograph_over_";

/// How the names of those end that do all that the ones written now do: level the heads
/// on a leaning body, follow higher wires, and spark by the weather. Models made before keep the script
/// they came with until they are set up again.
const SUFFIX: &str = "_6";

/// What the scripts ending in `_5` called, and what does the same in the game's Lua, which
/// is 5.1 and has no `math.tointeger`. Only test builds wrote those.
const LACKING: (&str, &str) = (
    r#"math.tointeger(tonumber(id:match("^pantograph(%d)_")))"#,
    r#"tonumber(id:match("^pantograph(%d)_")) as integer"#,
);

/// The text of a script of ours at `path` without the call that the game stops at, and the
/// line that had it. None for one without it.
pub fn mended(path: &str, text: &str) -> Option<(String, usize)> {
    if !is_ours(path) || !path.ends_with(".script.tl") {
        return None;
    }
    let (before, _) = text.split_once(LACKING.0)?;
    let line = before.matches('\n').count() + 1;
    Some((text.replace(LACKING.0, LACKING.1), line))
}

/// How many pantographs of one model the script moves.
pub const MOST: usize = 4;

/// A script for the model, and the files it needs beside it.
pub struct Script {
    /// What `transformatorConfig.transformator.name` becomes.
    pub name: String,
    /// File name and text, both beside the `.mdl`.
    pub files: Vec<(String, String)>,
}

impl Script {
    /// The files that aren't in the folder `dir` yet. Fails if one is there with
    /// something else in it.
    pub fn new_files(&self, dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
        let mut new = Vec::new();
        for (n, text) in &self.files {
            let f = dir.join(n);
            match std::fs::read_to_string(&f) {
                Ok(old) if old == *text => {}
                Ok(_) => {
                    return Err(format!(
                    "{} is there already with something else in it, so rename or remove it first",
                    f.display()
                ))
                }
                Err(_) => new.push((f, text.clone().into_bytes())),
            }
        }
        Ok(new)
    }
}

/// True for the name of a script written here.
pub fn is_ours(name: &str) -> bool {
    name.rsplit(['/', ':'])
        .next()
        .is_some_and(|f| f.starts_with(PREFIX))
}

/// True for one that does all that the ones written now do.
pub fn is_newest(name: &str) -> bool {
    is_ours(name) && name.trim_end_matches(".trf").ends_with(SUFFIX)
}

/// The start of the first line of a script written here. The script it runs follows.
///
/// It keeps the app's old name, as does the first line of `pantograph.script.tl`:
/// [`runs`] looks for it, and [`Script::new_files`] refuses to write a script when the
/// one in the mod has any other text.
const FIRST_LINE: &str = "-- Written by the TPF3 Model Editor: ";

/// The script that one of ours, in the folder `dir`, runs before it moves the
/// pantographs.
pub fn runs(dir: &Path, name: &str) -> Option<String> {
    let file = name.rsplit(['/', ':']).next().filter(|_| is_ours(name))?;
    let text = std::fs::read_to_string(dir.join(format!("{file}.lua"))).ok()?;
    let (base, _) = text.strip_prefix(FIRST_LINE)?.split_once(',')?;
    Some(base.to_string())
}

/// Text of a script file as the game would find it.
fn text_of(ws: &Workspace, at: &Resolved) -> Option<String> {
    let root = ws.content_root(&at.scope).ok()?;
    std::fs::read(root.join(&at.content_path))
        .ok()
        .or_else(|| archive::read_entry(&root, &at.content_path))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Wrap the script `base` (a path as the model at `at` writes it).
pub fn over(ws: &Workspace, at: &Resolved, base: &str) -> Result<Script, String> {
    let asked = ResPath::parse(base).map_err(|e| format!("the model's script \"{base}\": {e}"))?;
    let trf = asked.resolve(&at.content_path, &at.scope);
    let trf_file = Resolved {
        scope: trf.scope.clone(),
        content_path: format!("{}.lua", trf.content_path),
    };
    let text = text_of(ws, &trf_file).ok_or_else(|| {
        if trf.scope == Scope::BaseGame && ws.base_content.is_none() {
            "the game folder isn't set in Settings, and the script that animates this model has to be read from there".to_string()
        } else {
            format!("the script that animates this model, {trf_file}, wasn't found")
        }
    })?;
    let trf_lua = LuaFile::parse(text).map_err(|e| format!("{trf_file} isn't readable: {e}"))?;
    let t = trf_lua.table();

    let mut requires = String::new();
    let mut modules: Vec<String> = Vec::new();
    let mut exports = String::new();
    let mut refs = String::new();
    // What ours calls before it does its own.
    let mut calls: Vec<&str> = Vec::new();
    for (key, field, kind) in [
        ("updateScript", "updateFn", "Transformator.TransfOutput"),
        (
            "updateParticleSystemScript",
            "updateParticleSystemFn",
            "Transformator.ParticleSystem",
        ),
        ("getEmittableModelsScript", "getEmittableModelsFn", ""),
        ("computeEmittedModelsScript", "computeEmittedModelsFn", ""),
    ] {
        let mut params = "{ }".to_string();
        if let Some(s) = t.get_table(key) {
            let written = s
                .get_str("fileName")
                .ok_or_else(|| format!("{trf_file} has no readable {key}.fileName"))?;
            if let Some(p) = s.get("params") {
                params = trf_lua.text(p.span).to_string();
            }
            let (file, function) = written
                .split_once('@')
                .ok_or_else(|| format!("{trf_file}: \"{written}\" names no function"))?;
            let script = ResPath::parse(file)
                .map_err(|e| format!("{trf_file}: \"{file}\": {e}"))?
                .resolve(&trf_file.content_path, &trf_file.scope);
            let path = teal_module(ws, &script)?;
            let n = modules.iter().position(|m| *m == path).unwrap_or_else(|| {
                modules.push(path);
                modules.len() - 1
            });
            let steps: Vec<&str> = function.split('.').collect();
            if !steps.iter().all(|s| crate::names::is_lua_name(s)) {
                return Err(format!("{trf_file}: \"{written}\" isn't a function name"));
            }
            let kind_of = "{string : ".repeat(steps.len()) + "any" + &"}".repeat(steps.len());
            let get: String = steps.iter().map(|s| format!("[{}]", quote(s))).collect();
            let ty = if kind.is_empty() {
                "any".to_string()
            } else {
                format!("function(NativeLuaTable, TransformatorParams, {kind})")
            };
            requires += &format!(
                "local {field}Before = (ug_require {} as {kind_of}){get} as {ty}\n",
                quote(&modules[n])
            );
            if kind.is_empty() {
                exports += &format!("\t\t{field} = {field}Before,\n");
            } else {
                calls.push(field);
            }
        } else if kind.is_empty() {
            continue;
        }
        refs += &format!(
            "\t{key} = {{\n\t\tfileName = \"{{NAME}}.script@pantograph.{field}\",\n\t\tparams = {params},\n\t}},\n"
        );
    }
    let stem: String = trf
        .content_path
        .rsplit('/')
        .next()
        .unwrap_or("script")
        .trim_end_matches(".trf")
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let name = format!("{PREFIX}{stem}{SUFFIX}");
    let before = absolute_form(&trf.scope, &trf.content_path);
    let trf_text = format!(
        "{FIRST_LINE}{before}, and pantographs that follow the wire.\n\
         function data()\nreturn {{\n{}}}\nend\n",
        refs.replace("{NAME}", &name)
    );
    let call = |field: &str, output: &str| {
        if calls.contains(&field) {
            format!("\t{field}Before(captureParams, params, {output})\n")
        } else {
            String::new()
        }
    };
    // Git may have given the file Windows line endings where this was built.
    let teal = include_str!("pantograph.script.tl")
        .replace("\r\n", "\n")
        .replace("--BEFORE--", &before)
        .replace("--REQUIRES--\n", &requires)
        .replace("--CALL--\n", call("updateFn", "transfsOutput").as_str())
        .replace(
            "--PARTICLES--\n",
            call("updateParticleSystemFn", "particleSystem").as_str(),
        )
        .replace("--EXPORTS--\n", &exports);
    Ok(Script {
        name: format!("{name}.trf"),
        files: vec![
            (format!("{name}.trf.lua"), trf_text),
            (format!("{name}.script.tl"), teal),
        ],
    })
}

/// How a script of ours loads the module `script` (a path without its ending).
fn teal_module(ws: &Workspace, script: &Resolved) -> Result<String, String> {
    let with = |end: &str| Resolved {
        scope: script.scope.clone(),
        content_path: format!("{}{end}", script.content_path),
    };
    if text_of(ws, &with(".tl")).is_some() {
        return Ok(with(".tl").to_string());
    }
    match text_of(ws, &with(".lua")) {
        // Loaded by the game itself, such a file hands over what data() returns.
        Some(t) if t.contains("function data") => Err(format!(
            "{} is a script of a kind that can't be called from another one",
            with(".lua")
        )),
        Some(_) => Ok(with(".lua").to_string()),
        None => Err(format!("{} wasn't found", with(".tl"))),
    }
}

/// The script the model is animated by now, or its kind of vehicle's own.
pub fn current(mdl: &Mdl) -> String {
    let tram = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("transportVehicle"))
        .and_then(|t| t.get_str("carrier"))
        == Some("TRAM");
    panto::script(mdl).map_or_else(
        || {
            if tram {
                "::/vehicle/tram/shared/default_tram.trf".into()
            } else {
                panto::TRAIN_SCRIPT.into()
            }
        },
        str::to_string,
    )
}

/// True if both files of a script of ours are where the model names it.
pub fn is_there(dir: &Path, name: &str) -> bool {
    let base = name.trim_end_matches(".trf");
    !name.contains(['/', ':'])
        && dir.join(format!("{base}.trf.lua")).is_file()
        && dir.join(format!("{base}.script.tl")).is_file()
}
