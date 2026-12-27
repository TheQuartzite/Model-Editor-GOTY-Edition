//! The Livery Wizard panel: name the open vehicle's new livery, tick what to repaint,
//! and get a copy with its textures ready to paint. The files are planned by
//! [`tpf3_formats::livery`].

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use tpf3_formats::livery::{self, LiveryPlan, LiverySpec, Source, TextureChoice};
use tpf3_formats::modjson::{suggest_mod_id, MAX_NAME_LEN};
use tpf3_formats::mtl::{friendly_map_name, REPAINT_MAPS};
use tpf3_formats::names::is_valid_mod_id;
use tpf3_formats::path::{ResPath, Resolved, Scope};
use tpf3_formats::publish::Audience;
use tpf3_formats::workspace::{Location, ModFolder, Workspace};
use tpf3_formats::write::{self, ChangeKind, CommitOptions};

use crate::config::Config;
use crate::theme;
use crate::tool_icons::{
    clear_of_scroll_bar, form_row, meant_for_row, panel_title, step, ToolIcon,
};

/// Turn an absolute-form path back into where it points.
pub fn parse_resolved(s: &str) -> Option<Resolved> {
    let p = ResPath::parse(s).ok()?;
    Some(p.resolve("", &Scope::Current))
}

/// A place to pick vehicles from: the base game or one installed mod.
pub struct SourceList {
    pub label: String,
    pub scope: Scope,
    pub models: Vec<String>,
}

pub fn list_sources(ws: &Workspace) -> Vec<SourceList> {
    let mut out = Vec::new();
    if let Some(base) = &ws.base_content {
        out.push(SourceList {
            label: "Base game".into(),
            scope: Scope::BaseGame,
            models: livery::list_vehicle_models(base),
        });
    }
    for (id, content) in &ws.other_mods {
        let models = livery::list_vehicle_models(content);
        if !models.is_empty() {
            out.push(SourceList {
                label: format!("Mod: {id}"),
                scope: Scope::Mod(id.clone()),
                models,
            });
        }
    }
    out
}

/// Where a `.mdl` picked from disk lives: base game, a mod, or unknown.
pub fn locate_picked_model(ws: &Workspace, file: &Path) -> Option<Resolved> {
    // Also covers models unpacked from the game's archives.
    if let Some(r) = ws.resolve_file(file).filter(|r| r.scope != Scope::Current) {
        return Some(r);
    }
    let rel = |root: &Path| {
        file.strip_prefix(root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
    };
    if let Some(base) = &ws.base_content {
        if let Some(r) = rel(base) {
            return Some(Resolved {
                scope: Scope::BaseGame,
                content_path: r,
            });
        }
    }
    for anc in file.ancestors() {
        if anc.file_name().is_some_and(|n| n == "content") {
            let root = anc.parent()?;
            let id = ModFolder::new(root).mod_id()?;
            return Some(Resolved {
                scope: Scope::Mod(id),
                content_path: rel(anc)?,
            });
        }
    }
    None
}

/// Folders a repaint mod can go in, best first: the staging area (where the mods
/// you're working on live), then your own mods folders and the folders you used
/// last. Never the game install or the Mod Hub folder, which are read only.
pub fn mod_parents(cfg: &Config) -> Vec<(&'static str, PathBuf)> {
    crate::hub::quick_picks(cfg)
}

/// Your own mods in `parents`: name and folder, by name.
fn own_mods(parents: &[(&'static str, PathBuf)], protected: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for (_, parent) in parents {
        for e in std::fs::read_dir(parent).into_iter().flatten().flatten() {
            let root = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if !hidden
                && root.join("mod.json").is_file()
                && !write::is_protected(&root, protected)
                && !out.iter().any(|(_, r)| *r == root)
            {
                out.push((tpf3_formats::modio::display_name(&root), root));
            }
        }
    }
    out.sort_by_key(|(n, _)| n.to_lowercase());
    out
}

pub enum WizardEvent {
    None,
    Close,
    /// Show this vehicle, which the panel then follows.
    Open(PathBuf),
    Written(Box<Written>),
}

/// A new livery, just written.
pub struct Written {
    pub mod_root: PathBuf,
    pub model: PathBuf,
    /// The copies of the original's textures, to be painted.
    pub to_paint: Vec<PathBuf>,
    pub open_art_app: bool,
    pub author: String,
    /// Who the new mod is meant for; `None` when it went into one there was.
    pub meant_for: Option<Audience>,
    /// What to know about it.
    pub notes: Vec<String>,
}

/// What a livery does with one texture of a material.
#[derive(Debug, Clone, Default, PartialEq)]
enum Use {
    #[default]
    Original,
    /// Copy the original into the mod, to be painted over.
    Copy,
    File(PathBuf),
}

struct Slot {
    map: String,
    /// The original texture, if it can be found.
    original: Option<PathBuf>,
    choice: Use,
}

struct Material {
    at: Resolved,
    name: String,
    /// It sits outside the vehicle's folder, so other vehicles use it too.
    shared: bool,
    slots: Vec<Slot>,
}

impl Material {
    fn is_ticked(&self) -> bool {
        self.slots.iter().any(|s| s.choice != Use::Original)
    }

    /// Ticking it readies its first texture (the base colour) for painting.
    fn tick(&mut self, on: bool) {
        for s in &mut self.slots {
            s.choice = Use::Original;
        }
        if let (true, Some(s)) = (on, self.slots.first_mut()) {
            s.choice = Use::Copy;
        }
    }
}

/// The folder a content path is in.
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn read_materials(ws: &Workspace, model: &Resolved) -> Result<Vec<Material>, String> {
    let src = Source {
        model: model.clone(),
    };
    let own = format!("{}/", folder(&model.content_path));
    let found = livery::model_materials(ws, &src).map_err(|e| e.to_string())?;
    let mut out: Vec<Material> = (found.into_iter())
        .filter_map(|(at, mtl)| {
            let mut textures = mtl?.textures();
            // The base colour first, and maps few people touch last.
            textures.sort_by_key(|t| {
                let i = REPAINT_MAPS.iter().position(|m| *m == t.map);
                i.unwrap_or(REPAINT_MAPS.len())
            });
            let slots: Vec<Slot> = (textures.into_iter())
                .map(|t| Slot {
                    original: find_texture(ws, &t.path, &at),
                    map: t.map,
                    choice: Use::Original,
                })
                .collect();
            (!slots.is_empty()).then(|| Material {
                name: stem(&at.content_path).to_string(),
                shared: !at.content_path.starts_with(&own),
                at,
                slots,
            })
        })
        .collect();
    out.sort_by_key(|m| m.shared);
    Ok(out)
}

fn find_texture(ws: &Workspace, path: &str, material: &Resolved) -> Option<PathBuf> {
    let p = ResPath::parse(path).ok()?;
    let at = p.resolve(&material.content_path, &material.scope);
    match ws.locate(&at) {
        Location::Found(f) => Some(f),
        _ => ws
            .locate_loosely(&at, (!p.absolute).then_some(p.path.as_str()))
            .map(|(f, _)| f),
    }
}

/// What has been typed.
#[derive(Debug, Clone, Default, PartialEq)]
struct Form {
    livery_name: String,
    /// `None` while these follow the livery's name.
    file_stem: Option<String>,
    mod_name: Option<String>,
    mod_id: Option<String>,
    year_from: String,
    year_to: String,
    author: String,
    /// The mod it goes in; `None` for a new one, in `parent`.
    add_to: Option<PathBuf>,
    parent: Option<PathBuf>,
    /// Of a new mod, once chosen.
    meant_for: Option<Audience>,
}

impl Form {
    fn stem(&self) -> String {
        self.file_stem
            .clone()
            .unwrap_or_else(|| suggest_mod_id(&self.livery_name))
    }

    fn mod_name(&self) -> String {
        self.mod_name
            .clone()
            .unwrap_or_else(|| self.livery_name.trim().chars().take(MAX_NAME_LEN).collect())
    }

    fn mod_id(&self) -> String {
        self.mod_id.clone().unwrap_or_else(|| {
            let by = suggest_mod_id(&self.author);
            if self.author.trim().is_empty() {
                self.stem()
            } else {
                format!("{by}_{}", self.stem())
            }
        })
    }

    fn mod_root(&self) -> Option<PathBuf> {
        self.add_to.clone().or_else(|| {
            let parent = self.parent.as_ref()?;
            Some(parent.join(format!("{}_1", self.mod_id())))
        })
    }

    fn year(s: &str) -> Result<Option<u32>, String> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        s.parse()
            .map(Some)
            .map_err(|_| format!("'{s}' isn't a year."))
    }

    /// What has to be filled in or changed first.
    fn problem(&self, protected: &[PathBuf]) -> Option<String> {
        if self.livery_name.trim().is_empty() {
            return Some("Give the livery a name.".into());
        }
        if !is_valid_mod_id(&self.stem()) {
            return Some("The file name may only use a-z, 0-9 and _.".into());
        }
        for y in [&self.year_from, &self.year_to] {
            if let Err(e) = Self::year(y) {
                return Some(e);
            }
        }
        let Some(root) = self.mod_root() else {
            return Some("Choose a folder for the new mod.".into());
        };
        if write::is_protected(&root, protected) {
            return Some(
                "That folder is inside the game or Mod Hub folder, which the editor never writes to."
                    .into(),
            );
        }
        if self.add_to.is_none() {
            if self.author.trim().is_empty() {
                return Some("Add your name, so the mod credits you.".into());
            }
            if !is_valid_mod_id(&self.mod_id()) {
                return Some("The mod id may only use a-z, 0-9 and _.".into());
            }
            if self.mod_name().trim().is_empty() {
                return Some("Give the mod a name.".into());
            }
            if root.exists() {
                return Some(format!(
                    "There is a {} already. Choose it at Add to, or change the mod id.",
                    root.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
        None
    }

    fn spec(&self, textures: Vec<TextureChoice>) -> Result<LiverySpec, String> {
        Ok(LiverySpec {
            mod_root: self.mod_root().ok_or("no folder chosen")?,
            mod_id: self.mod_id(),
            mod_name: self.mod_name().trim().to_string(),
            author: self.author.trim().to_string(),
            livery_name: self.livery_name.trim().to_string(),
            file_stem: self.stem(),
            year_from: Self::year(&self.year_from)?,
            year_to: Self::year(&self.year_to)?,
            textures,
        })
    }
}

fn choices(materials: &[Material]) -> Result<Vec<TextureChoice>, String> {
    let mut out = Vec::new();
    for m in materials {
        for s in &m.slots {
            let file = match &s.choice {
                Use::Original => continue,
                Use::File(f) => f.clone(),
                Use::Copy => s.original.clone().ok_or_else(|| {
                    format!(
                        "{}'s {} texture can't be found, so it can't be copied. Use a file instead.",
                        m.name,
                        friendly_map_name(&s.map)
                    )
                })?,
            };
            out.push(TextureChoice {
                material: m.at.clone(),
                map: s.map.clone(),
                file,
            });
        }
    }
    Ok(out)
}

/// The search for another vehicle.
struct Picker {
    sources: Vec<SourceList>,
    source: usize,
    search: String,
}

pub struct Wizard {
    /// The open vehicle, which is the one repainted, and what was read from it.
    vehicle: Option<(Resolved, Result<Vec<Material>, String>)>,
    picker: Option<Picker>,
    form: Form,
    parents: Vec<(&'static str, PathBuf)>,
    mods: Vec<(String, PathBuf)>,
    /// Settings has no name to credit yet.
    ask_author: bool,
    open_art_app: bool,
    /// The files that would be replaced, once Create has found some.
    replacing: Vec<PathBuf>,
    allow_replace: bool,
    error: Option<String>,
}

impl Wizard {
    /// `own_root` is the open mod, if it's one of yours: the livery goes there
    /// unless told otherwise.
    pub fn new(cfg: &Config, own_root: Option<&Path>) -> Self {
        let parents = mod_parents(cfg);
        let mods = own_mods(&parents, &cfg.protected_dirs());
        let add_to = own_root
            .filter(|r| mods.iter().any(|(_, m)| m == r))
            .map(Path::to_path_buf);
        Wizard {
            vehicle: None,
            picker: None,
            form: Form {
                author: cfg.author.clone(),
                add_to,
                parent: parents.first().map(|(_, p)| p.clone()),
                ..Default::default()
            },
            parents,
            mods,
            ask_author: cfg.author.trim().is_empty(),
            open_art_app: !cfg.art_app.trim().is_empty(),
            replacing: Vec::new(),
            allow_replace: false,
            error: None,
        }
    }

    /// `model` is the open vehicle.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        cfg: &Config,
        model: Option<&Resolved>,
    ) -> WizardEvent {
        if self.vehicle.as_ref().map(|(at, _)| at) != model {
            self.vehicle = model.map(|at| (at.clone(), read_materials(ws, at)));
            self.picker = None;
            self.replacing.clear();
            self.error = None;
        }
        let mut open = true;
        let mut event = WizardEvent::None;
        egui::Panel::right("livery-panel")
            .resizable(true)
            .default_size(370.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Roller, "Livery Wizard");
                clear_of_scroll_bar(ui);
                egui::Panel::bottom("livery-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        if self.foot(ui, cfg) {
                            if let Some(w) = self.create(ws, cfg) {
                                event = WizardEvent::Written(Box::new(w));
                            }
                        }
                    });
                egui::ScrollArea::vertical()
                    .id_salt("livery-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        let before = self.form.clone();
                        if let Some(f) = self.body(ui, ws, cfg) {
                            event = WizardEvent::Open(f);
                        }
                        if self.form != before {
                            self.replacing.clear();
                            self.allow_replace = false;
                            self.error = None;
                        }
                    });
            });
        if open {
            event
        } else {
            WizardEvent::Close
        }
    }

    /// Returns a vehicle to open instead.
    fn body(&mut self, ui: &mut egui::Ui, ws: &Workspace, cfg: &Config) -> Option<PathBuf> {
        ui.add_space(4.0);
        theme::section_label(ui, "1  Vehicle");
        ui.add_space(2.0);
        let pick = self.vehicle_step(ui, ws);
        if let Some((_, materials)) = &mut self.vehicle {
            step(ui, "2  Tick what to repaint");
            match materials {
                Ok(m) => materials_step(ui, m),
                Err(e) => {
                    ui.colored_label(theme::p().err, e.as_str());
                }
            }
            step(ui, "3  Name it");
            self.name_step(ui, cfg);
        }
        pick
    }

    fn vehicle_step(&mut self, ui: &mut egui::Ui, ws: &Workspace) -> Option<PathBuf> {
        if let Some((at, _)) = &self.vehicle {
            let change = if self.picker.is_some() {
                "Keep this one"
            } else {
                "Change…"
            };
            let mut toggle = false;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    toggle = theme::button(ui, change).clicked();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(stem(&at.content_path)).strong())
                                .truncate(),
                        )
                        .on_hover_text(at.to_string());
                    });
                });
            });
            ui.colored_label(theme::p().text_dim, format!("From {}", from(&at.scope)));
            if toggle && self.picker.take().is_none() {
                self.picker = Some(Picker::new(ws));
            }
        }
        if self.vehicle.is_none() && self.picker.is_none() {
            self.picker = Some(Picker::new(ws));
        }
        let picked = self.picker.as_mut()?.show(ui)?;
        match picked {
            Picked::Listed(at) => match ws.locate(&at) {
                Location::Found(f) => Some(f),
                _ => {
                    self.error = Some(format!("{at} can't be found."));
                    None
                }
            },
            Picked::File(f) if locate_picked_model(ws, &f).is_some() => Some(f),
            Picked::File(_) => {
                self.error = Some(
                    "That file isn't in the game's base/content or in a mod's content folder."
                        .into(),
                );
                None
            }
        }
    }

    fn name_step(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        let f = &mut self.form;
        form_row(ui, "Livery", "The vehicle's name in the game.", |ui| {
            line(ui, &mut f.livery_name, "e.g. BR 218 Orient Red")
        });
        let mut options = vec!["A new mod".to_string()];
        options.extend(self.mods.iter().map(|(n, _)| n.clone()));
        let now = f.add_to.as_ref().map_or(Some(0), |r| {
            self.mods.iter().position(|(_, m)| m == r).map(|i| i + 1)
        });
        let picked = form_row(ui, "Add to", "The mod the livery goes in.", |ui| {
            let w = ui.available_width();
            theme::dropdown(ui, "livery-mod", w, &options, now, "")
        });
        if let Some(i) = picked {
            f.add_to = i.checked_sub(1).map(|i| self.mods[i].1.clone());
        }
        if f.add_to.is_none() {
            let now = f.clone();
            followed(
                ui,
                "Mod name",
                "What the mod is called, 32 characters at most.",
                &mut f.mod_name,
                &|f| f.mod_name(),
                &now,
            );
            if self.ask_author {
                form_row(ui, "Your name", "", |ui| line(ui, &mut f.author, ""));
            }
            let mut folders: Vec<String> = (self.parents.iter())
                .map(|(what, p)| format!("{what}: {}", p.display()))
                .collect();
            folders.push("Another folder…".into());
            let now = (self.parents.iter()).position(|(_, p)| Some(p) == f.parent.as_ref());
            let shown = f.parent.as_ref().map(|p| p.display().to_string());
            let picked = form_row(
                ui,
                "In",
                "The folder the new mod's own folder goes in.",
                |ui| {
                    let w = ui.available_width();
                    let other = shown.as_deref().unwrap_or("Choose a folder…");
                    theme::dropdown(ui, "livery-parent", w, &folders, now, other)
                },
            );
            match picked {
                Some(i) if i < self.parents.len() => f.parent = Some(self.parents[i].1.clone()),
                Some(_) => {
                    let mut d = rfd::FileDialog::new();
                    if let Some(p) = &f.parent {
                        d = d.set_directory(p);
                    }
                    f.parent = d.pick_folder().or(f.parent.take());
                }
                None => {}
            }
            meant_for_row(ui, &mut f.meant_for, cfg.meant_for_new);
        }
        egui::CollapsingHeader::new("More")
            .id_salt("livery-more")
            .show(ui, |ui| {
                let now = self.form.clone();
                let f = &mut self.form;
                let hint = "The new files start with this: a-z, 0-9 and _.";
                followed(ui, "File name", hint, &mut f.file_stem, &|f| f.stem(), &now);
                if f.add_to.is_none() {
                    let hint = "Tells mods apart: a-z, 0-9 and _.";
                    followed(ui, "Mod id", hint, &mut f.mod_id, &|f| f.mod_id(), &now);
                    if !self.ask_author {
                        form_row(ui, "Your name", "Credited in the new mod.", |ui| {
                            line(ui, &mut f.author, "")
                        });
                    }
                }
                form_row(ui, "From year", "", |ui| {
                    line(ui, &mut f.year_from, "as the original")
                });
                form_row(ui, "Until year", "", |ui| {
                    line(ui, &mut f.year_to, "as the original")
                });
            });
    }

    /// True once Create is clicked.
    fn foot(&mut self, ui: &mut egui::Ui, cfg: &Config) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let Some((_, Ok(materials))) = &self.vehicle else {
            if let Some(e) = &self.error {
                ui.colored_label(theme::p().err, e);
            }
            return false;
        };
        let copies = (materials.iter().flat_map(|m| &m.slots))
            .filter(|s| s.choice == Use::Copy)
            .count();
        let problem = self
            .form
            .problem(&cfg.protected_dirs())
            .or_else(|| choices(materials).err());
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        } else if let Some(p) = &problem {
            ui.colored_label(theme::p().warn, p);
        } else if !materials.iter().any(Material::is_ticked) {
            let t = "Nothing is ticked, so only the model is copied. That is enough for new decals or parts.";
            ui.colored_label(theme::p().text_dim, t);
        } else if let Some(root) = self.form.mod_root() {
            let name = root.file_name().unwrap_or_default().to_string_lossy();
            ui.colored_label(theme::p().text_dim, format!("Goes in {name}"))
                .on_hover_text(root.display().to_string());
        }
        if !self.replacing.is_empty() {
            let names: Vec<_> = (self.replacing.iter())
                .filter_map(|p| p.file_name())
                .map(|n| n.to_string_lossy())
                .collect();
            ui.checkbox(
                &mut self.allow_replace,
                format!(
                    "Replace {}. The old files go to the backups folder.",
                    names.join(", ")
                ),
            );
        }
        if copies > 0 && !cfg.art_app.trim().is_empty() {
            let what = if copies == 1 {
                "the texture"
            } else {
                "the textures"
            };
            ui.checkbox(
                &mut self.open_art_app,
                format!("Open {what} in the art app"),
            );
        }
        ui.add_space(2.0);
        let ready = problem.is_none() && (self.replacing.is_empty() || self.allow_replace);
        theme::wide_primary(ui, "Create livery", ready).clicked()
    }

    /// Write the files. `None` if that failed or needs a yes first.
    fn create(&mut self, ws: &Workspace, cfg: &Config) -> Option<Written> {
        match self.try_create(ws, cfg) {
            Ok(w) => w,
            Err(e) => {
                crashlog::action(format!("livery wizard failed: {e}"));
                self.error = Some(format!("Couldn't make the livery: {e}"));
                None
            }
        }
    }

    fn try_create(&mut self, ws: &Workspace, cfg: &Config) -> Result<Option<Written>, String> {
        let Some((model, Ok(materials))) = &self.vehicle else {
            return Ok(None);
        };
        let spec = self.form.spec(choices(materials)?)?;
        let src = Source {
            model: model.clone(),
        };
        let LiveryPlan {
            plan,
            new_model,
            textures,
            notes,
        } = livery::plan_livery(ws, &src, &spec).map_err(|e| e.to_string())?;
        let mod_json = ModFolder::new(&spec.mod_root).mod_json_path();
        // The mod's own list of dependencies is only added to.
        self.replacing = (plan.preview().into_iter())
            .filter(|c| c.kind == ChangeKind::Modified && c.path != mod_json)
            .map(|c| c.path)
            .collect();
        if !self.replacing.is_empty() && !self.allow_replace {
            return Ok(None);
        }
        crashlog::action(format!("livery wizard: write {new_model}"));
        for n in &notes {
            crashlog::action(format!("livery wizard: {n}"));
        }
        plan.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(crate::config::backup_dir()),
            protected: cfg.protected_dirs(),
        })
        .map_err(|e| e.to_string())?;
        let copied = |t: &TextureChoice| {
            (materials.iter().filter(|m| m.at == t.material))
                .flat_map(|m| &m.slots)
                .any(|s| s.map == t.map && s.choice == Use::Copy)
        };
        Ok(Some(Written {
            model: ModFolder::new(&spec.mod_root).content_dir().join(new_model),
            to_paint: (textures.iter())
                .filter(|(t, _)| copied(t))
                .map(|(_, f)| f.clone())
                .collect(),
            open_art_app: self.open_art_app,
            notes,
            author: spec.author,
            meant_for: (self.form.add_to.is_none())
                .then(|| self.form.meant_for.unwrap_or(cfg.meant_for_new)),
            mod_root: spec.mod_root,
        }))
    }
}

fn from(scope: &Scope) -> String {
    match scope {
        Scope::BaseGame => "the base game".into(),
        Scope::Mod(id) => format!("the mod {id}"),
        Scope::Current => "the open mod".into(),
    }
}

fn line(ui: &mut egui::Ui, text: &mut String, hint: &str) {
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(f32::INFINITY)
            .hint_text(hint),
    );
}

/// A line that follows the livery's name until it is edited, and again once it is
/// emptied.
fn followed(
    ui: &mut egui::Ui,
    name: &str,
    hint: &str,
    own: &mut Option<String>,
    value: &dyn Fn(&Form) -> String,
    form: &Form,
) {
    let mut text = value(form);
    form_row(ui, name, hint, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
        if r.changed() {
            *own = (!text.is_empty()).then_some(text);
        }
    });
}

fn materials_step(ui: &mut egui::Ui, materials: &mut [Material]) {
    if materials.is_empty() {
        ui.colored_label(theme::p().text_dim, "None of its materials has a texture.");
        return;
    }
    let own = materials.iter().filter(|m| !m.shared).count();
    let (own, shared) = materials.split_at_mut(own);
    for m in &mut *own {
        material_rows(ui, m);
    }
    if !shared.is_empty() {
        egui::CollapsingHeader::new(format!("Shared with other vehicles ({})", shared.len()))
            .id_salt("livery-shared")
            .default_open(own.is_empty())
            .show(ui, |ui| {
                for m in shared {
                    material_rows(ui, m);
                }
            });
    }
}

/// A material's tick box, and its textures while it is ticked.
fn material_rows(ui: &mut egui::Ui, m: &mut Material) {
    let mut on = m.is_ticked();
    let r = ui
        .checkbox(&mut on, &m.name)
        .on_hover_text(m.at.to_string());
    if r.changed() {
        m.tick(on);
    }
    if !on {
        return;
    }
    ui.indent(("livery-material", m.at.to_string()), |ui| {
        let Some((first, others)) = m.slots.split_first_mut() else {
            return;
        };
        slot_row(ui, first);
        if !others.is_empty() {
            let changed = others.iter().any(|s| s.choice != Use::Original);
            egui::CollapsingHeader::new(format!("Other textures ({})", others.len()))
                .id_salt("livery-others")
                .default_open(changed)
                .show(ui, |ui| {
                    for s in others {
                        slot_row(ui, s);
                    }
                });
        }
    });
}

/// One texture, and what the livery does with it.
fn slot_row(ui: &mut egui::Ui, s: &mut Slot) {
    let options = ["Keep the original", "Copy to paint over", "Use a file…"];
    let file = match &s.choice {
        Use::File(f) => f.file_name().unwrap_or_default().to_string_lossy(),
        _ => Default::default(),
    };
    let now = match &s.choice {
        Use::Original => Some(0),
        Use::Copy => Some(1),
        Use::File(_) => None,
    };
    let full = friendly_map_name(&s.map);
    let picked = ui
        .horizontal(|ui| {
            // Wider than a form_row's name, as these are longer.
            let size = egui::vec2(116.0, ui.spacing().interact_size.y);
            let left = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(size, left, |ui| {
                ui.set_min_width(size.x);
                let name = full.split(" + ").next().unwrap_or(full);
                let text = RichText::new(name).color(theme::p().text_dim);
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(format!("{full}, {}", s.map));
            });
            let w = ui.available_width();
            theme::dropdown(ui, &s.map, w, &options, now, &file)
        })
        .inner;
    match picked {
        Some(0) => s.choice = Use::Original,
        Some(1) => s.choice = Use::Copy,
        Some(_) => {
            let f = rfd::FileDialog::new()
                .add_filter("Texture", &["dds", "tga"])
                .pick_file();
            if let Some(f) = f {
                s.choice = Use::File(f);
            }
        }
        None => {}
    }
}

enum Picked {
    Listed(Resolved),
    File(PathBuf),
}

impl Picker {
    fn new(ws: &Workspace) -> Self {
        Picker {
            sources: list_sources(ws),
            source: 0,
            search: String::new(),
        }
    }

    fn show(&mut self, ui: &mut egui::Ui) -> Option<Picked> {
        let mut picked = None;
        if self.sources.is_empty() {
            ui.colored_label(
                theme::p().warn,
                "No vehicles found. Set the game folder and your mods folders in Settings.",
            );
        } else {
            let names: Vec<String> = (self.sources.iter())
                .map(|s| format!("{} ({})", s.label, s.models.len()))
                .collect();
            form_row(ui, "From", "", |ui| {
                let w = ui.available_width();
                if let Some(i) =
                    theme::dropdown(ui, "livery-source", w, &names, Some(self.source), "")
                {
                    self.source = i;
                }
            });
            form_row(ui, "Search", "", |ui| line(ui, &mut self.search, ""));
            let src = &self.sources[self.source.min(self.sources.len() - 1)];
            let found: Vec<&String> = (src.models.iter())
                .filter(|m| crate::commands::fuzzy_score(&self.search, m).is_some())
                .collect();
            egui::ScrollArea::vertical()
                .id_salt("livery-vehicles")
                .max_height(260.0)
                .show(ui, |ui| {
                    theme::visible_rows(ui, "livery-vehicles", found.len(), |ui, i| {
                        let m = found[i];
                        let side = folder(folder(m)).trim_start_matches("vehicle/");
                        let r = theme::noted_row(ui, stem(m), side, false);
                        if r.on_hover_text(m.as_str()).clicked() {
                            picked = Some(Picked::Listed(Resolved {
                                scope: src.scope.clone(),
                                content_path: m.clone(),
                            }));
                        }
                    });
                });
        }
        if theme::button(ui, "Browse for an .mdl file…").clicked() {
            let f = rfd::FileDialog::new()
                .add_filter("TPF3 model", &["mdl"])
                .pick_file();
            picked = f.map(Picked::File).or(picked);
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_livery_until_edited() {
        let mut f = Form {
            livery_name: "Bus Red-White".into(),
            author: "Quarter".into(),
            parent: Some("/staging".into()),
            ..Default::default()
        };
        assert_eq!(f.stem(), "bus_red_white");
        assert_eq!(f.mod_name(), "Bus Red-White");
        assert_eq!(
            f.mod_root(),
            Some("/staging/quarter_bus_red_white_1".into())
        );
        assert_eq!(f.problem(&[]), None);
        f.file_stem = Some("bus_rw".into());
        f.livery_name = "Other".into();
        assert_eq!(f.stem(), "bus_rw");
        assert_eq!(f.mod_name(), "Other");
    }

    #[test]
    fn says_what_is_missing() {
        let mut f = Form::default();
        assert!(f.problem(&[]).unwrap().contains("name"));
        f.livery_name = "Red".into();
        assert!(f.problem(&[]).unwrap().contains("folder"));
        f.parent = Some("/game/mods".into());
        assert!(f
            .problem(&["/game".into()])
            .unwrap()
            .contains("never writes"));
        assert!(f.problem(&[]).unwrap().contains("your name"));
        // An existing mod has its credits already.
        f.add_to = Some("/staging/mine_1".into());
        assert_eq!(f.problem(&[]), None);
        f.year_from = "19x5".into();
        assert!(f.problem(&[]).unwrap().contains("isn't a year"));
    }

    #[test]
    fn a_new_mod_never_lands_in_one_that_exists() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("me_red_1")).unwrap();
        let f = Form {
            livery_name: "Red".into(),
            author: "me".into(),
            parent: Some(dir.path().into()),
            ..Default::default()
        };
        assert!(f.problem(&[]).unwrap().contains("me_red_1 already"));
    }

    #[test]
    fn ticking_readies_the_base_colour() {
        let slot = |map: &str| Slot {
            map: map.into(),
            original: Some(format!("/o/{map}.dds").into()),
            choice: Use::Original,
        };
        let mut m = [Material {
            at: parse_resolved("::/vehicle/x/mat/body.mtl").unwrap(),
            name: "body".into(),
            shared: false,
            slots: vec![slot("map_albedo_opacity"), slot("map_normal")],
        }];
        assert!(choices(&m).unwrap().is_empty());
        m[0].tick(true);
        let c = choices(&m).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].file, Path::new("/o/map_albedo_opacity.dds"));
        m[0].slots[1].choice = Use::File("/mine/n.dds".into());
        assert_eq!(choices(&m).unwrap()[1].file, Path::new("/mine/n.dds"));
        m[0].slots[0].original = None;
        assert!(choices(&m).unwrap_err().contains("can't be found"));
        m[0].tick(false);
        assert!(!m[0].is_ticked());
    }

    #[test]
    fn picked_files_are_placed() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("mods/x_1");
        std::fs::create_dir_all(m.join("content/vehicle/a")).unwrap();
        std::fs::write(m.join("mod.json"), r#"{"modId":"x","revision":1}"#).unwrap();
        let ws = Workspace::new(dir.path().join("out"));
        let r = locate_picked_model(&ws, &m.join("content/vehicle/a/a.mdl")).unwrap();
        assert_eq!(r.to_string(), "x::/vehicle/a/a.mdl");
        assert!(locate_picked_model(&ws, Path::new("/elsewhere/a.mdl")).is_none());
    }
}
