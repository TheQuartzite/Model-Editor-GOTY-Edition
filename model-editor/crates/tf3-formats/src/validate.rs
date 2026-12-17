//! Check a whole mod and report every problem at once, each with a file and line.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;

use serde_json::Value;

use crate::lua::{line_col, ParseError, Span};
use crate::mdl::Mdl;
use crate::modjson::{check_mod_info, check_mod_json};
use crate::msh;
use crate::mtl::Mtl;
use crate::names::content_path_problems;
use crate::path::{ResPath, Resolved, Scope};
use crate::workspace::{Location, Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// The game will fail or show something broken.
    Error,
    /// Probably wrong, or against the naming rules.
    Warning,
    /// Worth knowing; nothing to fix.
    Info,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "note",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    /// Path relative to the mod folder, e.g. `content/vehicle/x/x.mdl`.
    pub file: Option<String>,
    pub line: Option<usize>,
    pub message: String,
    /// What to do about it, when there's something obvious.
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub issues: Vec<Issue>,
    pub models_checked: usize,
    pub materials_checked: usize,
    pub files_seen: usize,
}

impl Report {
    pub fn count(&self, s: Severity) -> usize {
        self.issues.iter().filter(|i| i.severity == s).count()
    }
    pub fn has_errors(&self) -> bool {
        self.count(Severity::Error) > 0
    }
    fn push(
        &mut self,
        severity: Severity,
        file: Option<&str>,
        line: Option<usize>,
        message: impl Into<String>,
        hint: Option<&str>,
    ) {
        self.issues.push(Issue {
            severity,
            file: file.map(str::to_string),
            line,
            message: message.into(),
            hint: hint.map(str::to_string),
        });
    }
}

struct Ctx<'a> {
    ws: &'a Workspace,
    report: Report,
    dependencies: BTreeSet<String>,
    /// Files in this mod that something points to (content paths).
    referenced: BTreeSet<String>,
    /// Missing dependency → files that need it.
    undeclared: BTreeMap<String, BTreeSet<String>>,
    /// Why some references couldn't be checked → how many.
    unchecked: BTreeMap<String, usize>,
}

/// Validate the mod in `ws.current`.
pub fn validate(ws: &Workspace) -> Report {
    let mut cx = Ctx {
        ws,
        report: Report::default(),
        dependencies: BTreeSet::new(),
        referenced: BTreeSet::new(),
        undeclared: BTreeMap::new(),
        unchecked: BTreeMap::new(),
    };
    cx.check_mod_json();
    cx.check_mod_info();

    let content = ws.current.content_dir();
    if !content.is_dir() {
        cx.report.push(
            Severity::Error,
            Some("content/"),
            None,
            "the content/ folder is missing",
            Some("everything the game loads (models, materials, textures) goes in content/"),
        );
        return cx.report;
    }

    let files = ws.current.content_files();
    cx.report.files_seen = files.len();
    for f in &files {
        for p in content_path_problems(f) {
            cx.report.push(
                Severity::Warning,
                Some(&format!("content/{f}")),
                None,
                format!("file name {p}"),
                None,
            );
        }
    }
    for f in files.iter().filter(|f| f.ends_with(".mdl")) {
        cx.check_mdl(f);
    }
    for f in files.iter().filter(|f| f.ends_with(".mtl")) {
        cx.check_mtl(f);
    }
    for f in files
        .iter()
        .filter(|f| f.to_ascii_lowercase().ends_with(".mu.lua"))
    {
        cx.check_mu(f);
    }

    // Materials and meshes nothing points to.
    for f in files
        .iter()
        .filter(|f| f.ends_with(".mtl") || f.ends_with(".msh"))
    {
        if !cx.referenced.contains(f.as_str()) {
            cx.report.push(
                Severity::Info,
                Some(&format!("content/{f}")),
                None,
                "not used by any model in this mod",
                None,
            );
        }
    }

    for (id, users) in std::mem::take(&mut cx.undeclared) {
        let first = users.iter().next().cloned();
        let more = if users.len() > 1 {
            format!(" (and {} more files)", users.len() - 1)
        } else {
            String::new()
        };
        cx.report.push(
            Severity::Error,
            first.as_deref(),
            None,
            format!(
                "uses files from mod '{id}'{more}, but mod.json doesn't list it as a dependency"
            ),
            Some("add it to \"dependencies\" in mod.json so the game loads it first"),
        );
    }
    for (why, n) in std::mem::take(&mut cx.unchecked) {
        let s = if n == 1 { "" } else { "s" };
        cx.report.push(
            Severity::Info,
            None,
            None,
            format!("{n} reference{s} not checked: {why}"),
            None,
        );
    }

    cx.report
        .issues
        .sort_by(|a, b| (a.severity, &a.file, a.line).cmp(&(b.severity, &b.file, b.line)));
    cx.report
}

impl Ctx<'_> {
    fn read_json(
        &mut self,
        path: &std::path::Path,
        display: &str,
        missing_hint: &str,
    ) -> Option<Value> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(_) => {
                self.report.push(
                    Severity::Error,
                    Some(display),
                    None,
                    format!("{display} is missing"),
                    Some(missing_hint),
                );
                return None;
            }
        };
        if text.starts_with('\u{feff}') {
            self.report.push(
                Severity::Warning,
                Some(display),
                Some(1),
                "file starts with a byte order mark",
                Some("save as UTF-8 without BOM"),
            );
        }
        match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
            Ok(v) => Some(v),
            Err(e) => {
                self.report.push(
                    Severity::Error,
                    Some(display),
                    Some(e.line()),
                    format!("not valid JSON: {e}"),
                    None,
                );
                None
            }
        }
    }

    fn check_mod_json(&mut self) {
        let path = self.ws.current.mod_json_path();
        let Some(v) = self.read_json(
            &path,
            "mod.json",
            "every TF3 mod needs mod.json with at least modId and revision",
        ) else {
            return;
        };
        for p in check_mod_json(&v) {
            self.report
                .push(Severity::Error, Some("mod.json"), None, p, None);
        }
        if let Some(list) = v.get("dependencies").and_then(Value::as_array) {
            for d in list {
                if let Some(id) = d
                    .get("mod")
                    .and_then(|m| m.get("modId"))
                    .and_then(Value::as_str)
                {
                    self.dependencies.insert(id.to_string());
                }
            }
        }
    }

    fn check_mod_info(&mut self) {
        let path = self.ws.current.mod_info_path();
        let Some(v) = self.read_json(
            &path,
            "_metadata/modinfo.json",
            "this holds the name, description and authors players see",
        ) else {
            return;
        };
        for p in check_mod_info(&v) {
            self.report.push(
                Severity::Error,
                Some("_metadata/modinfo.json"),
                None,
                p,
                None,
            );
        }
    }

    fn read_lua(&mut self, rel: &str) -> Option<String> {
        let display = format!("content/{rel}");
        match fs::read(self.ws.current.content_dir().join(rel)) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(s) => {
                    if s.starts_with('\u{feff}') {
                        self.report.push(
                            Severity::Warning,
                            Some(&display),
                            Some(1),
                            "file starts with a byte order mark",
                            Some("save as UTF-8 without BOM"),
                        );
                    }
                    Some(s)
                }
                Err(_) => {
                    self.report.push(
                        Severity::Error,
                        Some(&display),
                        None,
                        "file is not valid UTF-8 text",
                        None,
                    );
                    None
                }
            },
            Err(e) => {
                self.report.push(
                    Severity::Error,
                    Some(&display),
                    None,
                    format!("can't read file: {e}"),
                    None,
                );
                None
            }
        }
    }

    fn parse_failed(&mut self, rel: &str, src: &str, e: &ParseError) {
        let (line, _) = line_col(src, e.offset);
        self.report.push(
            Severity::Error,
            Some(&format!("content/{rel}")),
            Some(line),
            format!("can't read this file: {}", e.message),
            None,
        );
    }

    /// Check one reference written in `from`. Returns where it points, if it was found.
    fn check_ref(
        &mut self,
        from: &str,
        src: &str,
        span: Span,
        written: &str,
        what: &str,
    ) -> Option<(Resolved, std::path::PathBuf)> {
        let display = format!("content/{from}");
        let (line, _) = line_col(src, span.start);
        let parsed = match ResPath::parse(written) {
            Ok(p) => p,
            Err(e) => {
                self.report.push(
                    Severity::Error,
                    Some(&display),
                    Some(line),
                    format!("{what} path \"{written}\": {e}"),
                    None,
                );
                return None;
            }
        };
        let resolved = parsed.resolve(from, &Scope::Current);
        if let Scope::Mod(id) = &resolved.scope {
            if !self.ws.is_current(&resolved.scope) && !self.dependencies.contains(id) {
                self.undeclared
                    .entry(id.clone())
                    .or_default()
                    .insert(display.clone());
            }
        }
        if self.ws.is_current(&resolved.scope) {
            self.referenced.insert(resolved.content_path.clone());
        }
        match self.ws.locate(&resolved) {
            Location::Found(p) => Some((resolved, p)),
            Location::Missing(p) => {
                // A missing .dds with a .tga beside it (or the other way round).
                let alt = swap_texture_ext(&p);
                if let Some(alt) = alt.filter(|a| a.is_file()) {
                    self.report.push(
                        Severity::Warning,
                        Some(&display),
                        Some(line),
                        format!(
                            "{what} \"{written}\" isn't there, but {} is",
                            alt.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                        ),
                        Some("the official editor converts .tga to .dds when it saves; whether the game converts at runtime is unconfirmed, so ship the file the material names"),
                    );
                } else if let Some((found, how)) = self.ws.locate_loosely(
                    &resolved,
                    (!parsed.absolute).then_some(parsed.path.as_str()),
                ) {
                    let rel = self
                        .ws
                        .content_root(&resolved.scope)
                        .ok()
                        .and_then(|r| {
                            found
                                .strip_prefix(&r)
                                .ok()
                                .map(|p| p.to_string_lossy().into_owned())
                        })
                        .unwrap_or_else(|| found.display().to_string());
                    let tf2 = how.contains("TF2");
                    self.report.push(
                        if tf2 { Severity::Info } else { Severity::Warning },
                        Some(&display),
                        Some(line),
                        format!("{what} \"{written}\" was only found {how}: content/{rel}"),
                        Some(if tf2 {
                            "an old TF2-style path; the official editor's Convert tool rewrites these to TF3 paths"
                        } else {
                            "write the path exactly as the file is named, so it loads the same on every system"
                        }),
                    );
                    return Some((resolved, found));
                } else {
                    let place = if self.ws.is_current(&resolved.scope) {
                        String::new()
                    } else {
                        format!(" in {}", resolved.scope)
                    };
                    self.report.push(
                        Severity::Error,
                        Some(&display),
                        Some(line),
                        format!(
                            "{what} \"{written}\" not found{place} (looked for {})",
                            p.display()
                        ),
                        None,
                    );
                }
                None
            }
            Location::Unknown(why) => {
                *self.unchecked.entry(why).or_default() += 1;
                None
            }
        }
    }

    fn check_mdl(&mut self, rel: &str) {
        let display = format!("content/{rel}");
        let Some(src) = self.read_lua(rel) else {
            return;
        };
        let mdl = match Mdl::parse(src.clone()) {
            Ok(m) => m,
            Err(e) => return self.parse_failed(rel, &src, &e),
        };
        self.report.models_checked += 1;
        if !mdl.is_tf3() {
            self.report.push(
                Severity::Warning,
                Some(&display),
                None,
                "no `version = 2`, so this looks like a TF2 model",
                Some("TF3 models start with version = 2; convert it with the official editor's Convert tool"),
            );
        }
        if mdl.lods().is_empty() {
            self.report.push(
                Severity::Error,
                Some(&display),
                None,
                "the model has no LODs; at least one is needed",
                None,
            );
        }
        for m in mdl.mesh_refs() {
            let Some((_, path)) = self.check_ref(rel, &src, m.span, &m.path, "mesh") else {
                continue;
            };
            let blob = std::path::PathBuf::from(msh::blob_path(&path.to_string_lossy()));
            let (line, _) = line_col(&src, m.span.start);
            if !blob.is_file() {
                self.report.push(
                    Severity::Error,
                    Some(&display),
                    Some(line),
                    format!("mesh \"{}\" has no .msh.blob next to it", m.path),
                    None,
                );
            }
            if let Some(n) = fs::read_to_string(&path)
                .ok()
                .and_then(|s| msh::submesh_count(&s))
            {
                if n != m.material_count {
                    self.report.push(
                        Severity::Error,
                        Some(&display),
                        Some(line),
                        format!("node \"{}\" in LOD {} lists {} material(s) but its mesh has {n} part(s)", m.node_path, m.lod, m.material_count),
                        Some("each part of the mesh needs exactly one material, in order"),
                    );
                }
            }
        }
        for m in mdl.material_refs() {
            if !m.path.ends_with(".mtl") {
                let (line, _) = line_col(&src, m.span.start);
                self.report.push(
                    Severity::Warning,
                    Some(&display),
                    Some(line),
                    format!("material \"{}\" doesn't end in .mtl", m.path),
                    None,
                );
            }
            self.check_ref(rel, &src, m.span, &m.path, "material");
        }
    }

    /// A multiple unit: every car must be a model that exists.
    fn check_mu(&mut self, rel: &str) {
        let display = format!("content/{rel}");
        let Some(src) = self.read_lua(rel) else {
            return;
        };
        let file = match crate::lua::LuaFile::parse(src.clone()) {
            Ok(f) => f,
            Err(e) => return self.parse_failed(rel, &src, &e),
        };
        let cars: Vec<(String, Span)> = file
            .table()
            .get_table("vehicles")
            .map(|v| {
                v.array()
                    .filter_map(|n| n.as_table()?.get("name"))
                    .filter_map(|n| Some((n.as_str()?.to_string(), n.span)))
                    .collect()
            })
            .unwrap_or_default();
        if cars.is_empty() {
            self.report.push(
                Severity::Error,
                Some(&display),
                None,
                "this multiple unit has no cars (vehicles = { { name = \"car.mdl\", forward = true }, ... })",
                None,
            );
        }
        for (name, span) in cars {
            if !name.to_ascii_lowercase().ends_with(".mdl") {
                let (line, _) = line_col(&src, span.start);
                self.report.push(
                    Severity::Warning,
                    Some(&display),
                    Some(line),
                    format!("car \"{name}\" doesn't end in .mdl"),
                    None,
                );
            }
            self.check_ref(rel, &src, span, &name, "car");
        }
    }

    fn check_mtl(&mut self, rel: &str) {
        let display = format!("content/{rel}");
        let Some(src) = self.read_lua(rel) else {
            return;
        };
        let mtl = match Mtl::parse(src.clone()) {
            Ok(m) => m,
            Err(e) => return self.parse_failed(rel, &src, &e),
        };
        self.report.materials_checked += 1;
        match mtl.material_type() {
            None => self.report.push(
                Severity::Error,
                Some(&display),
                None,
                "material has no `type`",
                Some("e.g. type = \"PHYSICAL_NRML_MAP\""),
            ),
            Some(t) if !mtl.is_known_type() => self.report.push(
                Severity::Info,
                Some(&display),
                None,
                format!(
                    "material type \"{t}\" isn't one the editor knows yet; it may still be fine"
                ),
                None,
            ),
            _ => {}
        }
        for t in mtl.textures() {
            let what = format!("texture ({})", crate::mtl::friendly_map_name(&t.map));
            self.check_ref(rel, &src, t.span, &t.path, &what);
        }
    }
}

pub(crate) fn swap_texture_ext(p: &std::path::Path) -> Option<std::path::PathBuf> {
    match p.extension()?.to_str()? {
        "dds" => Some(p.with_extension("tga")),
        "tga" => Some(p.with_extension("dds")),
        _ => None,
    }
}
