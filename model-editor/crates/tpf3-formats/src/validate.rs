//! Check a whole mod and report every problem at once, each with a file and line.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use crate::budget;
use crate::defs::{self, Named};
use crate::lua::{line_col, ParseError, Span};
use crate::mdl::Mdl;
use crate::modjson::{check_mod_info, check_mod_json, ModJson, SEVERITY_KEYS};
use crate::msh;
use crate::mtl::Mtl;
use crate::names::content_path_problems;
use crate::needs;
use crate::path::{ResPath, Resolved, Scope};
use crate::publish::{self, Audience};
use crate::repair::{self, Repair};
use crate::rise::script;
use crate::running;
use crate::texture::levels_for;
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

/// Whom an issue concerns. Those that aren't about the game are always notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum About {
    /// Mod.io will probably complain on upload.
    ModIo,
    /// Only the consoles will.
    Consoles,
    /// It works, but takes the game longer to draw than it needs to.
    Speed,
    /// The mod itself, wherever it is used.
    Game,
}

impl About {
    /// How Problems marks it.
    pub fn tag(self) -> &'static str {
        match self {
            About::Game => "NOTE",
            About::ModIo => "MOD.IO",
            About::Consoles => "CONSOLE",
            About::Speed => "SPEED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    pub about: About,
    /// Path relative to the mod folder, e.g. `content/vehicle/x/x.mdl`.
    pub file: Option<String>,
    pub line: Option<usize>,
    pub message: String,
    /// What to do about it, when there's something obvious.
    pub hint: Option<String>,
    /// The editor can put it right.
    pub repair: Option<Repair>,
}

/// A kind of issue that can be picked out of a report on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IssueKind {
    Error,
    Warning,
    Note(About),
}

impl Issue {
    pub fn kind(&self) -> IssueKind {
        match self.severity {
            Severity::Error => IssueKind::Error,
            Severity::Warning => IssueKind::Warning,
            Severity::Info => IssueKind::Note(self.about),
        }
    }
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
    /// Notes that concern `about`.
    pub fn notes(&self, about: About) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Info && i.about == about)
            .count()
    }
    /// The places in `issues` of one kind, or of all of them.
    pub fn of_kind(&self, kind: Option<IssueKind>) -> Vec<usize> {
        let wanted = |i: &Issue| kind.is_none_or(|k| i.kind() == k);
        (0..self.issues.len())
            .filter(|&n| wanted(&self.issues[n]))
            .collect()
    }
    pub fn has_errors(&self) -> bool {
        self.count(Severity::Error) > 0
    }
    /// The last issue can be put right by the editor.
    fn repairable(&mut self, how: Repair) {
        if let Some(i) = self.issues.last_mut() {
            i.repair = Some(how);
        }
    }
    /// A note that isn't about the game itself.
    fn advise(&mut self, about: About, file: Option<&str>, message: String, hint: Option<&str>) {
        self.push(Severity::Info, file, None, message, hint);
        if let Some(i) = self.issues.last_mut() {
            i.about = about;
        }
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
            about: About::Game,
            file: file.map(str::to_string),
            line,
            message: message.into(),
            hint: hint.map(str::to_string),
            repair: None,
        });
    }
}

struct Ctx<'a> {
    ws: &'a Workspace,
    report: Report,
    dependencies: BTreeSet<String>,
    /// Those of them that MCE knows, and their files.
    listed: needs::Listed,
    /// Files of other mods that this one's files name.
    borrowed: BTreeSet<Resolved>,
    /// Files in this mod that something points to (content paths).
    referenced: BTreeSet<String>,
    /// Missing dependency → files that need it.
    undeclared: BTreeMap<String, BTreeSet<String>>,
    /// What definitions point to and isn't there → the places that name it.
    lost: BTreeMap<Resolved, Vec<Issue>>,
    /// Why some references couldn't be checked → how many.
    unchecked: BTreeMap<String, usize>,
    /// What was looked up already: the models of a mod mostly name the same files.
    seen: RefCell<Seen>,
    budget: RefCell<budget::Cache>,
    /// Meshes of this mod in the last LOD of a model → that model.
    last_lods: BTreeMap<PathBuf, String>,
}

#[derive(Default)]
struct Seen {
    places: HashMap<Resolved, Location>,
    /// Material file → its type.
    material_types: HashMap<PathBuf, Option<String>>,
    /// Mesh file → the vertex data it has.
    mesh_attrs: HashMap<PathBuf, Option<Vec<String>>>,
}

/// `map[key]`, worked out by `make` the first time it's asked for.
fn once<K: std::hash::Hash + Eq + Clone, V: Clone>(
    map: &mut HashMap<K, V>,
    key: &K,
    make: impl FnOnce() -> V,
) -> V {
    match map.get(key) {
        Some(v) => v.clone(),
        None => map.entry(key.clone()).or_insert_with(make).clone(),
    }
}

/// Validate the mod in `ws.current`, without a word about Mod.io.
pub fn validate(ws: &Workspace) -> Report {
    validate_for(ws, Audience::JustMe)
}

/// Validate the mod in `ws.current`, with notes on what whoever it is meant for
/// will object to.
pub fn validate_for(ws: &Workspace, audience: Audience) -> Report {
    let mut cx = Ctx {
        ws,
        report: Report::default(),
        dependencies: BTreeSet::new(),
        listed: Default::default(),
        borrowed: BTreeSet::new(),
        referenced: BTreeSet::new(),
        undeclared: BTreeMap::new(),
        lost: BTreeMap::new(),
        unchecked: BTreeMap::new(),
        seen: Default::default(),
        budget: Default::default(),
        last_lods: BTreeMap::new(),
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
    cx.check_mod_flags(&files);
    for f in files.iter().filter(|f| f.ends_with(".mtl")) {
        cx.check_mtl(f);
    }
    for f in files
        .iter()
        .filter(|f| f.to_ascii_lowercase().ends_with(".mu.lua"))
    {
        cx.check_mu(f);
    }
    for f in files.iter().filter(|f| crate::soundset::is_sound_set(f)) {
        cx.check_sound_set(f);
    }
    for f in &files {
        cx.check_menu_entry(f);
    }
    cx.check_mod_scripts();
    for f in files.iter().filter(|f| defs::kind(f).is_some()) {
        cx.check_definition(f);
    }
    for f in files.iter().filter(|f| script::is_ours(f)) {
        let text = fs::read_to_string(ws.current.content_dir().join(f)).unwrap_or_default();
        if let Some((_, line)) = script::mended(f, &text) {
            cx.report.push(
                Severity::Error,
                Some(&format!("content/{f}")),
                Some(line),
                "this pantograph script calls math.tointeger, which the game's Lua lacks, so the game reports an error",
                Some("a test build of 7.1.7 wrote it"),
            );
            cx.report.repairable(Repair::Pantographs);
        }
    }
    for f in files.iter().filter(|f| needs::has_paths(f)) {
        cx.check_strays(f);
    }
    cx.check_borrowed();
    cx.report_lost();
    for f in files
        .iter()
        .filter(|f| f.to_ascii_lowercase().ends_with(".wav"))
    {
        cx.check_wav(f);
    }

    for f in &files {
        cx.check_texture_levels(f);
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
        if ws.other_mods.contains_key(&id) {
            cx.report.repairable(Repair::Dependencies);
        }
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

    cx.check_audience(audience);

    let order = |i: &Issue| (i.severity, i.about, i.file.clone(), i.line);
    cx.report.issues.sort_by_cached_key(order);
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

    /// The game refuses a texture without all its mip levels.
    fn check_texture_levels(&mut self, rel: &str) {
        if !self.referenced.contains(rel) {
            return;
        }
        if let Some((w, h, have)) =
            repair::short_of_levels(&self.ws.current.content_dir().join(rel))
        {
            let want = levels_for(w, h);
            self.report.push(
                Severity::Error,
                Some(&format!("content/{rel}")),
                None,
                format!("has {have} mipmap(s), expected {want} for {w}x{h}"),
                None,
            );
            self.report.repairable(Repair::Mipmaps);
        }
    }

    fn check_mod_json(&mut self) {
        let path = self.ws.current.mod_json_path();
        let Some(v) = self.read_json(
            &path,
            "mod.json",
            "every TPF3 mod needs mod.json with at least modId and revision",
        ) else {
            return;
        };
        for p in check_mod_json(&v) {
            let severity = SEVERITY_KEYS.iter().any(|k| p.starts_with(k));
            self.report
                .push(Severity::Error, Some("mod.json"), None, p, None);
            if severity {
                self.report.repairable(Repair::Severity);
            }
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
        self.listed = needs::Listed::of(self.ws);
        if let Ok(mj) = serde_json::from_value::<ModJson>(v) {
            let sparse = needs::sparse(&mj).join(", ");
            if !sparse.is_empty() {
                self.report.push(
                    Severity::Error,
                    Some("mod.json"),
                    None,
                    format!("the dependency on {sparse} lacks fields, and the game may leave this mod out of its list"),
                    Some("the wiki calls some of them optional, but every published mod writes them all: revisionMin, revisionMax, modInfo with displayName and url, loadBefore and optional"),
                );
                self.report.repairable(Repair::Dependencies);
            }
        }
        let twins = needs::twins(self.ws);
        for t in needs::troubles(self.ws).into_iter().chain(twins) {
            let severity = if t.sure {
                Severity::Error
            } else {
                Severity::Warning
            };
            self.report
                .push(severity, Some("mod.json"), None, t.message, Some(t.hint));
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

    /// [`Workspace::locate`], asked once per file.
    fn locate(&self, r: &Resolved) -> Location {
        once(&mut self.seen.borrow_mut().places, r, || self.ws.locate(r))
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
        match self.locate(&resolved) {
            Location::Found(p) => {
                if !self.ws.is_current(&resolved.scope) {
                    self.borrowed.insert(resolved.clone());
                }
                Some((resolved, p))
            }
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
                        .resolve_file(&found)
                        .map(|r| r.content_path)
                        .unwrap_or_else(|| found.display().to_string());
                    let tpf2 = how.contains("TPF2");
                    self.report.push(
                        if tpf2 { Severity::Info } else { Severity::Warning },
                        Some(&display),
                        Some(line),
                        format!("{what} \"{written}\" was only found {how}: content/{rel}"),
                        Some(if tpf2 {
                            "an old TPF2-style path; the official editor's Convert tool rewrites these to TPF3 paths"
                        } else {
                            "write the path exactly as the file is named, so it loads the same on every system"
                        }),
                    );
                    return Some((resolved, found));
                } else if let Some(why) = self.ws.base_file_doubt(&resolved) {
                    *self.unchecked.entry(why).or_default() += 1;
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
        if !mdl.is_tpf3() {
            self.report.push(
                Severity::Warning,
                Some(&display),
                None,
                "no `version = 2`, so this looks like a TPF2 model",
                Some("TPF3 models start with version = 2; convert it with the official editor's Convert tool"),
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
        for f in crate::model_checks::check_model(&mdl, &src) {
            self.report.issues.push(Issue {
                severity: f.severity,
                about: About::Game,
                file: Some(display.clone()),
                line: f.line,
                message: f.message,
                hint: f.hint,
                repair: None,
            });
        }
        self.check_loose_parts(rel, &mdl);
        self.check_running(rel, &mdl);
        self.check_cost(rel, &mdl);
        self.check_mesh_attributes(rel, &src, &mdl);
        self.check_animations(rel, &src, &mdl);
        self.check_sound_config(rel, &src, &mdl);
        self.check_script(rel, &src, &mdl);
    }

    /// Draw calls, triangles and lights, by the wiki's Best Practices. A model that
    /// only borrows its meshes, as a repaint does, is as its maker left it.
    fn check_cost(&mut self, rel: &str, mdl: &Mdl) {
        let content = self.ws.current.content_dir();
        let drawn = mdl.drawn();
        let own = |mesh: &str| {
            self.find_quietly(rel, mesh)
                .filter(|f| f.starts_with(&content))
        };
        let last = mdl.lods().len().saturating_sub(1);
        let far: Vec<PathBuf> = (drawn.iter())
            .filter(|d| d.lod == last)
            .filter_map(|d| own(&d.mesh))
            .collect();
        if far.is_empty() && !drawn.iter().any(|d| own(&d.mesh).is_some()) {
            return;
        }
        let costs = budget::costs(mdl, &mut self.budget.borrow_mut(), |p| {
            self.find_quietly(rel, p)
        });
        for f in far {
            self.last_lods.entry(f).or_insert_with(|| rel.to_string());
        }
        let remarks = budget::remarks(&costs, budget::long_lights(mdl));
        if !remarks.is_empty() {
            self.report.advise(
                About::Speed,
                Some(&format!("content/{rel}")),
                remarks.join("; "),
                None,
            );
        }
    }

    /// What Mod.io and the consoles will probably object to.
    fn check_audience(&mut self, audience: Audience) {
        if !audience.mod_io() {
            return;
        }
        let wrong = self.report.count(Severity::Error);
        if wrong > 0 {
            let these = match wrong {
                1 => "the error above has".to_string(),
                n => format!("the {n} errors above have"),
            };
            self.report.advise(
                About::ModIo,
                None,
                format!("Mod.io only takes mods that load without errors, so {these} to go first"),
                None,
            );
        }
        let told: BTreeSet<String> = (self.report.issues.iter())
            .filter(|i| i.message.contains("byte order mark") || i.message.contains("UTF-8"))
            .filter_map(|i| i.file.clone())
            .collect();
        for r in publish::check(&self.ws.current.root, &self.referenced, &told) {
            if r.consoles_only && !audience.consoles() {
                continue;
            }
            let about = if r.consoles_only {
                About::Consoles
            } else {
                About::ModIo
            };
            self.report
                .advise(about, r.file.as_deref(), r.message, r.hint);
            if r.severity_missing {
                self.report.repairable(Repair::Severity);
            }
        }
        for (mesh, model) in std::mem::take(&mut self.last_lods) {
            let blob = PathBuf::from(msh::blob_path(&mesh.to_string_lossy()));
            let size = fs::metadata(&blob).map_or(0, |m| m.len());
            if size <= publish::MAX_LAST_LOD_BLOB {
                continue;
            }
            let name = mesh.file_name().unwrap_or_default().to_string_lossy();
            self.report.advise(
                About::ModIo,
                Some(&format!("content/{model}")),
                format!(
                    "the mesh {name} in the farthest LOD is {} KB; the limit there is 256 KB",
                    crate::budget::thousands(size.div_ceil(1024) as usize)
                ),
                Some("add a farther LOD with a simpler mesh"),
            );
        }
    }

    /// Parts that the game lets drift from the body, as they hang beside it.
    fn check_loose_parts(&mut self, rel: &str, mdl: &Mdl) {
        let file = self.ws.current.content_dir().join(rel);
        let found = repair::loose_parts(self.ws, &file, mdl);
        let Some(first) = found.first() else { return };
        let mut names: Vec<&str> = found.iter().map(|l| l.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        let rest = match names.len() - 1 {
            0 => " isn't".to_string(),
            n => format!(" and {n} more aren't"),
        };
        self.report.push(
            Severity::Warning,
            Some(&format!("content/{rel}")),
            None,
            format!(
                "\"{}\"{rest} attached to the body, \"{}\", and will part from it in the game",
                first.name, first.body_name
            ),
            Some("the game sets the body on the track by its bogies, on slopes and in curves; only what is attached to it goes along"),
        );
        self.report.repairable(Repair::Loose);
    }

    /// Wheels that the game won't turn, and doors that it won't open.
    fn check_running(&mut self, rel: &str, mdl: &Mdl) {
        let list = |names: &[String]| match names {
            [one] => (format!("\"{one}\""), true),
            [one, rest @ ..] => (format!("\"{one}\" and {} more", rest.len()), false),
            [] => unreachable!("only called with some"),
        };
        let at = format!("content/{rel}");
        let file = self.ws.current.content_dir().join(rel);
        let renamed = running::renamed(mdl);
        if let Some(first) = renamed.first() {
            self.report.push(
                Severity::Warning,
                Some(&at),
                None,
                format!(
                    "the vehicle lists the wheel \"{}\", but the part is called \"{}\", so the game won't turn it",
                    first.listed, first.name
                ),
                Some("the game finds wheels by the names in `axles`, `wheels` and `steeringParts`"),
            );
            self.report.repairable(Repair::Wheels);
        }
        let idle: Vec<String> = repair::idle_wheels(self.ws, &file, mdl)
            .into_iter()
            .map(|i| i.name)
            .filter(|n| !renamed.iter().any(|r| r.name == *n))
            .collect();
        if !idle.is_empty() {
            let (names, one) = list(&idle);
            let (looks, it) = if one {
                ("looks like a wheel", "it")
            } else {
                ("look like wheels", "them")
            };
            self.report.push(
                Severity::Warning,
                Some(&at),
                None,
                format!("{names} {looks}, but roadVehicle.config doesn't list {it}, so the game won't turn {it}"),
                Some("name front wheels in `wheels`, which roll and steer, and the others in `axles`"),
            );
            self.report.repairable(Repair::Wheels);
        }
        let bare = running::bare_doors(mdl);
        if !bare.is_empty() {
            let (names, _) = list(&bare);
            self.report.push(
                Severity::Warning,
                Some(&at),
                None,
                format!(
                    "{names} won't open close up: the door animations are only in a farther LOD"
                ),
                Some("each LOD needs its own `animations` on the door's node"),
            );
            self.report.repairable(Repair::Doors);
        }
        let stuck = running::stuck_doors(mdl);
        if !stuck.is_empty() {
            let (names, one) = list(&stuck);
            self.report.push(
                Severity::Warning,
                Some(&at),
                None,
                format!("{names} won't open in the game: {} by open_all_doors, while another part has doors for one side", if one { "it opens" } else { "they open" }),
                Some("the game plays open_all_doors only if no part has open_doors_left or open_doors_right"),
            );
            self.report.repairable(Repair::Doors);
        }
    }

    /// The script that moves a vehicle's parts, and paths that lack the game's `::`.
    fn check_script(&mut self, rel: &str, src: &str, mdl: &Mdl) {
        let astray = repair::game_paths(self.ws, rel, src);
        let config = mdl
            .table()
            .get_table("metadata")
            .and_then(|m| m.get_table("transformatorConfig"));
        let script = config
            .and_then(|c| c.get_table("transformator"))
            .and_then(|t| t.get("name"));
        if let Some((n, name)) = script.and_then(|n| Some((n, n.as_str()?))) {
            let at = ResPath::parse(name).map(|p| p.resolve(rel, &Scope::Current));
            // The game's own scripts, and other mods', may lie where MCE can't look.
            let gone = at.is_ok_and(|at| {
                self.ws.is_current(&at.scope) && repair::is_there(self.ws, &at) == Some(false)
            });
            if gone && !name.is_empty() {
                let games = astray.iter().any(|(span, _)| *span == n.span);
                let hint = if games {
                    format!("it is the game's own script, so write \"::{name}\"")
                } else {
                    "scripts of the game start with ::/, e.g. \"::/vehicle/shared/default_road.trf\"".into()
                };
                self.report.push(
                    Severity::Error,
                    Some(&format!("content/{rel}")),
                    Some(line_col(src, n.span.start).0),
                    format!("script \"{name}\" isn't in this mod, so wheels won't turn and doors won't open in the game"),
                    Some(&hint),
                );
                if games {
                    self.report.repairable(Repair::GamePaths);
                }
            }
        }
        let others: Vec<&(Span, String)> = astray
            .iter()
            .filter(|(span, _)| script.is_none_or(|n| n.span != *span))
            .collect();
        self.report_game_paths(rel, src, &others);
    }

    fn report_game_paths(&mut self, rel: &str, src: &str, found: &[&(Span, String)]) {
        if let [(span, first), rest @ ..] = found {
            let more = match rest.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            self.report.push(
                Severity::Error,
                Some(&format!("content/{rel}")),
                Some(line_col(src, span.start).0),
                format!("\"{first}\"{more} should start with ::, as the game has the file and this mod doesn't"),
                Some("a path that starts with / leads into the mod itself; ::/ leads into the game"),
            );
            self.report.repairable(Repair::GamePaths);
        }
    }

    /// Paths to files of the game or of a mod that this one needs, without what says so.
    fn check_strays(&mut self, rel: &str) {
        // Models have their own look at the game's files.
        let model = rel.ends_with(".mdl");
        if model && self.listed.is_empty() {
            return;
        }
        let Ok(src) = fs::read_to_string(self.ws.current.content_dir().join(rel)) else {
            return;
        };
        let games = match model {
            true => Vec::new(),
            false => repair::game_paths(self.ws, rel, &src),
        };
        self.report_game_paths(rel, &src, &games.iter().collect::<Vec<_>>());
        let strays = needs::stray_paths(self.ws, &self.listed, rel, &src);
        if let [(span, new), rest @ ..] = strays.as_slice() {
            let more = match rest.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            self.report.push(
                Severity::Error,
                Some(&format!("content/{rel}")),
                Some(line_col(&src, span.start).0),
                format!("the path of \"{new}\"{more} lacks the id of the mod that has the file"),
                Some("listing a mod in mod.json isn't enough: the game looks in this mod unless the path starts with the other one's id and ::"),
            );
            self.report.repairable(Repair::ModPaths);
        }
    }

    /// What the files that this mod takes from others need in turn.
    fn check_borrowed(&mut self) {
        let deep = needs::follow(self.ws, &self.borrowed);
        let mut by_file: BTreeMap<(&str, &str, Option<&str>), Vec<&str>> = BTreeMap::new();
        for b in &deep.broken {
            let key = (b.id.as_str(), b.file.as_str(), b.lacking.as_deref());
            by_file.entry(key).or_default().push(&b.path);
        }
        for (id, other) in &deep.unlisted {
            if self.dependencies.contains(other) {
                continue;
            }
            self.report.push(
                Severity::Warning,
                Some("mod.json"),
                None,
                format!("files of '{id}' that this mod uses come from '{other}', and neither mod lists it as a dependency"),
                Some("list it in this mod's mod.json, so that players are told to get it"),
            );
            self.report.repairable(Repair::Dependencies);
        }
        for ((id, file, lacking), paths) in by_file {
            let more = match paths.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            let first = paths[0];
            let (message, hint) = match lacking {
                Some(other) => (
                    format!("{id}::/{file}, which this mod uses, takes \"{first}\"{more} from the mod '{other}', which isn't on this computer"),
                    "players need that mod as well; subscribe to it, or tell MCE where it is in Tools › Dependencies",
                ),
                None => (
                    format!("{id}::/{file}, which this mod uses, names \"{first}\"{more}, which isn't there"),
                    "the fault is in the other mod: update it, or use another of its files",
                ),
            };
            self.report
                .push(Severity::Warning, None, None, message, Some(hint));
        }
    }

    /// The sound set a model names, and the files it plays instead of the set's.
    fn check_sound_config(&mut self, rel: &str, src: &str, mdl: &Mdl) {
        let Some(sound) = mdl
            .table()
            .get_table("metadata")
            .and_then(|m| m.get_table("soundConfig"))
        else {
            return;
        };
        let set = sound.get_table("soundSet").and_then(|s| s.get("name"));
        if let Some((n, name)) = set.and_then(|n| Some((n, n.as_str()?))) {
            if name.ends_with(".snd") {
                self.check_ref(rel, src, n.span, &format!("{name}.lua"), "sound set");
            } else if !name.is_empty() {
                self.report.push(
                    Severity::Warning,
                    Some(&format!("content/{rel}")),
                    Some(line_col(src, n.span.start).0),
                    format!("sound set \"{name}\" doesn't end in .snd"),
                    Some("TPF3 names a sound set by its path without the .lua, e.g. \"::/vehicle/train/shared/sound/train_diesel.snd\"; choose one in Tools, Sound sets"),
                );
            }
        }
        let effects = sound.get_table("effects").map(|t| t.named());
        for n in effects.into_iter().flatten().flat_map(|(_, n)| {
            let one = std::iter::once(n);
            one.chain(n.as_table().into_iter().flat_map(|t| t.array()))
        }) {
            if let Some(file) = n.as_str() {
                self.check_ref(rel, src, n.span, file, "sound");
            }
        }
    }

    /// A sound set: every sound in it must be complete, and its files must exist.
    fn check_sound_set(&mut self, rel: &str) {
        use crate::soundset::{ReadError, SoundSet};
        let Some(src) = self.read_lua(rel) else {
            return;
        };
        let set = match SoundSet::parse(&src) {
            Ok(s) => s,
            Err(ReadError::Broken(e)) => return self.parse_failed(rel, &src, &e),
            // Written by hand; the game may well read it.
            Err(ReadError::NoHelper) => return,
        };
        for s in &set.sounds {
            for p in s.problems() {
                self.report.push(
                    Severity::Warning,
                    Some(&format!("content/{rel}")),
                    None,
                    format!("sound \"{}\": {p}", s.helper.label),
                    None,
                );
            }
        }
        let files = set.files();
        for t in crate::lua::string_tokens(&src).unwrap_or_default() {
            if !t.joined && !t.text.is_empty() && files.contains(&t.text.as_str()) {
                self.check_ref(rel, &src, t.span, &t.text, "sound");
            }
        }
    }

    /// Things in the asset menus (`.con.lua`, and models that are listed themselves).
    fn check_menu_entry(&mut self, rel: &str) {
        use crate::asset_menu::{kind_of, problems, Entry};
        let Some(kind) = kind_of(rel) else { return };
        let Ok(src) = fs::read_to_string(self.ws.current.content_dir().join(rel)) else {
            return;
        };
        if !src.contains("menuCategory") {
            return;
        }
        let at = Resolved {
            scope: Scope::Current,
            content_path: rel.to_string(),
        };
        // Constructions may be written in ways only the game can follow.
        let Ok(Some(entry)) = Entry::parse(&src, kind) else {
            return;
        };
        for (_, text) in problems(self.ws, &at, &entry)
            .into_iter()
            .filter(|(model, _)| !model)
        {
            self.report.push(
                Severity::Warning,
                Some(&format!("content/{rel}")),
                None,
                text,
                None,
            );
        }
        // What a construction points to is looked up with the other definitions.
        if kind == crate::asset_menu::Kind::Construction {
            return;
        }
        let Ok(c) = &entry.choices else { return };
        for t in crate::lua::string_tokens(&src).unwrap_or_default() {
            if !t.joined && c.list.iter().any(|x| x.model == t.text) {
                self.check_ref(rel, &src, t.span, &t.text, "model");
            }
        }
    }

    /// The scripts that mod.json has the game run.
    fn check_mod_scripts(&mut self) {
        let Ok(src) = fs::read_to_string(self.ws.current.mod_json_path()) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(src.trim_start_matches('\u{feff}')) else {
            return;
        };
        for key in ["preRunScript", "runScript", "postRunScript"] {
            let Some(name) = v[key]["fileName"].as_str().filter(|n| !n.is_empty()) else {
                continue;
            };
            let file = name.split('@').next().unwrap_or(name);
            let Ok(path) = ResPath::parse(file) else {
                continue;
            };
            let at = path.resolve("mod.json", &Scope::Current);
            if self.ws.is_current(&at.scope) && self.on_disk(&at).is_none() {
                let line = src.find(&format!("\"{key}\"")).map(|i| line_col(&src, i).0);
                self.report.push(
                    Severity::Error,
                    Some("mod.json"),
                    line,
                    format!(
                        "{key} \"{name}\" not found: the mod has no {}.lua or .tl",
                        at.content_path
                    ),
                    None,
                );
            }
        }
    }

    /// The name on disk of something that is named without its `.lua` or `.tl`.
    fn on_disk(&self, r: &Resolved) -> Option<&'static str> {
        [".lua", ".tl"].into_iter().find(|ext| {
            let file = Resolved {
                scope: r.scope.clone(),
                content_path: format!("{}{ext}", r.content_path),
            };
            matches!(self.locate(&file), Location::Found(_))
        })
    }

    /// Stations, scenery, tracks, bridges, ground and so on: the files they point to
    /// must exist.
    fn check_definition(&mut self, rel: &str) {
        let Some(src) = self.read_lua(rel) else {
            return;
        };
        let refs = match defs::references(&src) {
            Ok(r) => r,
            Err(e) => return self.parse_failed(rel, &src, &e),
        };
        for r in refs {
            // Paths that can't be read are for `check_ref` to report.
            let at = ResPath::parse(&r.path)
                .map(|p| p.resolve(rel, &Scope::Current))
                .ok();
            match (r.named, at) {
                (Named::WithoutLua, Some(at)) => {
                    let ext = self.on_disk(&at);
                    if ext.is_none()
                        && at.scope == Scope::BaseGame
                        && self.ws.base_content.is_some()
                    {
                        // The game may keep some of these in ways of its own.
                        let why = "the game's scripts and definitions that weren't found in its folder may be built in";
                        *self.unchecked.entry(why.into()).or_default() += 1;
                        continue;
                    }
                    let file = format!("{}{}", r.path, ext.unwrap_or(".lua"));
                    self.check_named(rel, &src, r.span, &file, r.what, Some(at));
                }
                (Named::Picture, Some(at)) => self.check_picture(rel, &src, r.span, &r.path, &at),
                (_, at) => self.check_named(rel, &src, r.span, &r.path, r.what, at),
            }
        }
    }

    /// [`Self::check_ref`] for a name in a definition, which keeps what is missing for
    /// [`Self::report_lost`]: the files of a station may all name the same thing.
    fn check_named(
        &mut self,
        rel: &str,
        src: &str,
        span: Span,
        written: &str,
        what: &str,
        at: Option<Resolved>,
    ) {
        let before = self.report.issues.len();
        let found = self.check_ref(rel, src, span, written, what).is_some();
        let error = |i: &Issue| i.severity == Severity::Error;
        let Some(at) = at.filter(|_| !found) else {
            return;
        };
        if self.report.issues.len() > before && self.report.issues.last().is_some_and(error) {
            self.lost
                .entry(at)
                .or_default()
                .extend(self.report.issues.pop());
        }
    }

    /// What definitions name and isn't there, once each. Only warnings: a name in a
    /// file that is code may never be used.
    fn report_lost(&mut self) {
        for (at, places) in std::mem::take(&mut self.lost) {
            let n = places.len() - 1;
            let Some(mut first) = places.into_iter().next() else {
                continue;
            };
            if n > 0 {
                let s = if n == 1 { "" } else { "s" };
                first
                    .message
                    .push_str(&format!(", also named in {n} more file{s}"));
            }
            let in_game = Resolved {
                scope: Scope::BaseGame,
                content_path: at.content_path.clone(),
            };
            let games = at.scope != Scope::BaseGame
                && (matches!(self.locate(&in_game), Location::Found(_))
                    || self.on_disk(&in_game).is_some());
            first.severity = Severity::Warning;
            first.hint = Some(if games {
                format!("the game has one there; to use that, write \"{in_game}\"")
            } else {
                "it won't be there in the game if this file uses it".into()
            });
            self.report.issues.push(first);
        }
    }

    /// A picture for the menus. `check_menu_entry` looks after those of constructions.
    fn check_picture(&mut self, rel: &str, src: &str, span: Span, written: &str, at: &Resolved) {
        if defs::kind(rel) == Some("con")
            || self.ws.content_root(&at.scope).is_err()
            || crate::asset_menu::picture_file(self.ws, at).is_some()
            || self.ws.base_file_doubt(at).is_some()
        {
            return;
        }
        self.report.push(
            Severity::Warning,
            Some(&format!("content/{rel}")),
            Some(line_col(src, span.start).0),
            format!("the picture {written} isn't there"),
            None,
        );
    }

    /// The game wants mono, 16-bit, 48,000 Hz sounds.
    fn check_wav(&mut self, rel: &str) {
        let Ok(bytes) = fs::read(self.ws.current.content_dir().join(rel)) else {
            return;
        };
        let problems = match crate::audio::WavInfo::read(&bytes) {
            Some(i) => i.problems(),
            None => vec!["isn't a readable .wav".into()],
        };
        if !problems.is_empty() {
            self.report.push(
                Severity::Warning,
                Some(&format!("content/{rel}")),
                None,
                format!("this sound {}", problems.join(", ")),
                Some("choose the file again in Tools, Sound sets, and the editor converts it"),
            );
        }
    }

    /// Find a file a reference points to without reporting anything.
    fn find_quietly(&self, from: &str, written: &str) -> Option<std::path::PathBuf> {
        let parsed = ResPath::parse(written).ok()?;
        let resolved = parsed.resolve(from, &Scope::Current);
        match self.locate(&resolved) {
            Location::Found(p) => Some(p),
            _ => self
                .ws
                .locate_loosely(
                    &resolved,
                    (!parsed.absolute).then_some(parsed.path.as_str()),
                )
                .map(|(p, _)| p),
        }
    }

    fn material_type_of(&self, from: &str, written: &str) -> Option<String> {
        let p = self.find_quietly(from, written)?;
        once(&mut self.seen.borrow_mut().material_types, &p, || {
            let mtl = Mtl::parse(fs::read_to_string(&p).ok()?).ok()?;
            mtl.material_type().map(str::to_string)
        })
    }

    /// Material types that need vertex data the mesh lacks (`uv1`, joint
    /// weights), and skinned meshes with unskinned materials.
    fn check_mesh_attributes(&mut self, rel: &str, src: &str, mdl: &Mdl) {
        let display = format!("content/{rel}");
        let mats = mdl.material_refs();
        for m in mdl.mesh_refs() {
            let Some(path) = self.find_quietly(rel, &m.path) else {
                continue;
            };
            let attrs = once(&mut self.seen.borrow_mut().mesh_attrs, &path, || {
                msh::vertex_attrs(&fs::read_to_string(&path).ok()?)
            });
            let Some(attrs) = attrs else {
                continue;
            };
            let has = |a: &str| attrs.iter().any(|x| x == a);
            for mat in mats
                .iter()
                .filter(|r| r.lod == m.lod && r.node_path == m.node_path)
            {
                let Some(t) = self.material_type_of(rel, &mat.path) else {
                    continue;
                };
                let need = if crate::mtl::type_needs_uv1(&t) && !has("uv1") {
                    Some("uv1 (a second UV set)")
                } else if crate::mtl::type_is_skinned(&t) && !has("jointWeights") {
                    Some("jointWeights (skinning data)")
                } else {
                    None
                };
                if let Some(need) = need {
                    let (line, _) = line_col(src, mat.span.start);
                    self.report.push(
                        Severity::Error,
                        Some(&display),
                        Some(line),
                        format!(
                            "node \"{}\" in LOD {}: material \"{}\" ({t}) requires missing mesh attribute {need}",
                            m.node_path, m.lod, mat.path
                        ),
                        Some("pick a material type the mesh supports, or re-export the mesh with that data"),
                    );
                }
            }
        }
        // Skinned nodes (`skin` + `skinMaterials`) need skinned materials.
        let mut skinned: Vec<(usize, String, String, Span)> = Vec::new();
        mdl.walk(|lod, path, node| {
            if node.get("skin").is_some() {
                for m in node
                    .get_table("skinMaterials")
                    .into_iter()
                    .flat_map(|t| t.array())
                {
                    if let Some(s) = m.as_str() {
                        skinned.push((lod, path.to_string(), s.to_string(), m.span));
                    }
                }
            }
        });
        for (lod, path, mat, span) in skinned {
            if let Some(t) = self.material_type_of(rel, &mat) {
                if !crate::mtl::type_is_skinned(&t) {
                    let (line, _) = line_col(src, span.start);
                    self.report.push(
                        Severity::Error,
                        Some(&display),
                        Some(line),
                        format!("skinned node \"{path}\" in LOD {lod} uses unskinned material \"{mat}\" ({t})"),
                        Some("skinned meshes need a SKINNING_* material type"),
                    );
                }
            }
        }
    }

    /// Animation keyframes: `.ani` files need as many times as transfs, at least
    /// one keyframe, and the first at time 0. Inline keyframes likewise.
    fn check_animations(&mut self, rel: &str, src: &str, mdl: &Mdl) {
        let display = format!("content/{rel}");
        let mut found: Vec<(String, String, crate::lua::Node)> = Vec::new();
        mdl.walk(|_, path, node| {
            if let Some(anims) = node.get_table("animations") {
                for (event, a) in anims.named() {
                    found.push((path.to_string(), event.to_string(), a.clone()));
                }
            }
        });
        let mut ani_checked = BTreeSet::new();
        for (path, event, a) in found {
            let Some(t) = a.as_table() else { continue };
            let (line, _) = line_col(src, a.span.start);
            let at = format!("node \"{path}\", animation \"{event}\"");
            let params = t.get_table("params");
            match t.get_str("type").unwrap_or("") {
                "FILE_REF" => {
                    let Some(idn) = params.and_then(|p| p.get("id")) else {
                        continue;
                    };
                    let Some(id) = idn.as_str() else { continue };
                    let Some((_, file)) = self.check_ref(rel, src, idn.span, id, "animation")
                    else {
                        continue;
                    };
                    if !ani_checked.insert(file.clone()) {
                        continue;
                    }
                    let shown = self
                        .ws
                        .current
                        .content_dir()
                        .canonicalize()
                        .ok()
                        .and_then(|c| {
                            file.canonicalize().ok()?.strip_prefix(c).ok().map(|p| {
                                format!("content/{}", p.to_string_lossy().replace('\\', "/"))
                            })
                        })
                        .unwrap_or_else(|| display.clone());
                    let line = if shown == display { Some(line) } else { None };
                    if let Some(problem) =
                        fs::read_to_string(&file).ok().and_then(|s| ani_problem(&s))
                    {
                        self.report
                            .push(Severity::Error, Some(&shown), line, problem, None);
                    }
                }
                "KEYFRAME" | "KEYFRAME_MATRIX" => {
                    let times: Vec<Option<f64>> = params
                        .and_then(|p| p.get_table("keyframes"))
                        .map(|k| {
                            k.array()
                                .map(|f| f.as_table().and_then(|f| f.get_number("time")))
                                .collect()
                        })
                        .unwrap_or_default();
                    if times.is_empty() {
                        self.report.push(
                            Severity::Error,
                            Some(&display),
                            Some(line),
                            format!("{at} has no keyframes"),
                            None,
                        );
                    } else if let Some(Some(first)) = times.first() {
                        if *first != 0.0 {
                            self.report.push(
                                Severity::Error,
                                Some(&display),
                                Some(line),
                                format!("{at}: the first keyframe is at {first} ms, not 0"),
                                Some("animations must start with a keyframe at time 0"),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `severityRemove` and `cosmetic` in mod.json (docs: Mod structure).
    fn check_mod_flags(&mut self, files: &[String]) {
        let Ok(text) = fs::read_to_string(self.ws.current.mod_json_path()) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
            return;
        };
        let has_models = files.iter().any(|f| f.ends_with(".mdl"));
        let has_scripts = files
            .iter()
            .any(|f| f.ends_with(".lua") && !f.to_ascii_lowercase().ends_with(".mu.lua"))
            || self.ws.current.root.join("res").is_dir();
        if has_models && v.get("severityRemove").and_then(Value::as_str) == Some("None") {
            self.report.push(
                Severity::Warning,
                Some("mod.json"),
                None,
                "severityRemove is \"None\", but this mod adds models: removing it breaks savegames that use them",
                Some("use \"Warning\" (the default when it's left out); the technical requirements ask for a correct severityRemove"),
            );
        }
        // Only textures and materials (an override repaint): can't change the simulation.
        let cosmetic = v.get("cosmetic").and_then(Value::as_bool) == Some(true);
        if !has_models && !has_scripts && !files.is_empty() && !cosmetic {
            self.report.push(
                Severity::Info,
                Some("mod.json"),
                None,
                "this mod only changes looks; with \"cosmetic\": true players keep achievements while it's on",
                None,
            );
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

/// What's wrong with an `.ani` file's keyframes, if anything.
pub(crate) fn ani_problem(src: &str) -> Option<String> {
    let f = crate::lua::LuaFile::parse(src).ok()?;
    let t = f.table();
    let times: Vec<Option<f64>> = t
        .get_table("times")?
        .array()
        .map(crate::lua::Node::as_number)
        .collect();
    let transfs = t.get_table("transfs").map_or(0, |x| x.array().count());
    if times.is_empty() {
        return Some("the animation has no keyframes (`times` is empty)".into());
    }
    if times.len() != transfs {
        return Some(format!(
            "the animation has {} times but {transfs} transfs; they must match",
            times.len()
        ));
    }
    match times[0] {
        Some(first) if first != 0.0 => Some(format!(
            "the animation's first keyframe is at {first} ms; it must be at 0"
        )),
        _ => None,
    }
}

pub(crate) fn swap_texture_ext(p: &std::path::Path) -> Option<std::path::PathBuf> {
    match p.extension()?.to_str()? {
        "dds" => Some(p.with_extension("tga")),
        "tga" => Some(p.with_extension("dds")),
        _ => None,
    }
}
