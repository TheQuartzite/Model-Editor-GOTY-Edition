//! The Livery Wizard window: pick a vehicle, name the livery, pick textures, review
//! every file, then write. The form is autosaved so a crash never loses it.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use tf3_formats::livery::{self, LiveryPlan, LiverySpec, Source, TextureChoice};
use tf3_formats::modjson::suggest_mod_id;
use tf3_formats::mtl::{friendly_map_name, Mtl, REPAINT_MAPS};
use tf3_formats::path::{ResPath, Resolved, Scope};
use tf3_formats::workspace::{ModFolder, Workspace};
use tf3_formats::write::{self, ChangeKind, CommitOptions};

use crate::config::Config;
use crate::theme;

pub const STEPS: [&str; 4] = ["Vehicle", "Name", "Textures", "Review"];

/// Everything the user has entered. Saved to disk while they work.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub step: usize,
    /// The original model, written in absolute form, e.g. `some_mod::/vehicle/x/x.mdl`.
    pub model: String,
    pub livery_name: String,
    pub file_stem: String,
    /// True once the user edits the file name themselves.
    pub stem_edited: bool,
    pub year_from: String,
    pub year_to: String,
    pub mod_root: String,
    pub mod_id: String,
    pub mod_name: String,
    pub author: String,
    /// (material in absolute form, map, new file)
    pub textures: Vec<(String, String, PathBuf)>,
}

/// Turn an absolute-form path back into where it points.
pub fn parse_resolved(s: &str) -> Option<Resolved> {
    let p = ResPath::parse(s).ok()?;
    Some(p.resolve("", &Scope::Current))
}

impl Draft {
    pub fn source(&self) -> Option<Source> {
        parse_resolved(&self.model).map(|model| Source { model })
    }

    fn year(s: &str) -> Result<Option<u32>, String> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        s.parse()
            .map(Some)
            .map_err(|_| format!("'{s}' isn't a year"))
    }

    pub fn mod_exists(&self) -> bool {
        !self.mod_root.is_empty() && ModFolder::new(&self.mod_root).mod_json_path().is_file()
    }

    /// What's still missing before moving on from `step`.
    pub fn problems(&self, step: usize) -> Vec<String> {
        let mut out = Vec::new();
        match step {
            0 => {
                if self.source().is_none() {
                    out.push("Pick the vehicle to repaint.".into());
                }
            }
            1 => {
                if self.livery_name.trim().is_empty() {
                    out.push("Give the livery a name.".into());
                }
                if !tf3_formats::names::is_valid_mod_id(&self.file_stem) {
                    out.push("The file name may only use a-z, 0-9 and _.".into());
                }
                for y in [&self.year_from, &self.year_to] {
                    if let Err(e) = Self::year(y) {
                        out.push(e);
                    }
                }
                if self.mod_root.trim().is_empty() {
                    out.push("Choose the folder for the repaint mod.".into());
                } else if !self.mod_exists() {
                    if !tf3_formats::names::is_valid_mod_id(&self.mod_id) {
                        out.push("The mod id may only use a-z, 0-9 and _.".into());
                    }
                    if self.mod_name.trim().is_empty() {
                        out.push("Give the mod a name.".into());
                    }
                }
                if self.author.trim().is_empty() {
                    out.push("Add your name so you're credited.".into());
                }
            }
            2 if self.textures.is_empty() => out.push("Pick at least one new texture.".into()),
            _ => {}
        }
        out
    }

    pub fn to_spec(&self) -> Result<LiverySpec, String> {
        let textures = self
            .textures
            .iter()
            .map(|(m, map, file)| {
                let material = parse_resolved(m).ok_or_else(|| format!("bad material path {m}"))?;
                Ok(TextureChoice {
                    material,
                    map: map.clone(),
                    file: file.clone(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(LiverySpec {
            mod_root: PathBuf::from(self.mod_root.trim()),
            mod_id: self.mod_id.clone(),
            mod_name: self.mod_name.trim().to_string(),
            author: self.author.trim().to_string(),
            livery_name: self.livery_name.trim().to_string(),
            file_stem: self.file_stem.clone(),
            year_from: Self::year(&self.year_from)?,
            year_to: Self::year(&self.year_to)?,
            textures,
        })
    }

    pub fn chosen(&self, material: &str, map: &str) -> Option<&PathBuf> {
        self.textures
            .iter()
            .find(|(m, mp, _)| m == material && mp == map)
            .map(|(_, _, f)| f)
    }

    pub fn set_texture(&mut self, material: &str, map: &str, file: Option<PathBuf>) {
        self.textures
            .retain(|(m, mp, _)| !(m == material && mp == map));
        if let Some(f) = file {
            self.textures
                .push((material.to_string(), map.to_string(), f));
        }
    }

    /// Keep the file name in step with the livery name until the user edits it.
    pub fn sync_stem(&mut self) {
        if !self.stem_edited {
            self.file_stem = suggest_mod_id(&self.livery_name);
        }
    }

    pub fn save_autosave(&self, path: &Path) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = tf3_formats::write::write_atomic(path, text.as_bytes());
        }
    }

    pub fn load_autosave(path: &Path) -> Option<Draft> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }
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

pub enum WizardEvent {
    None,
    Close,
    /// Files written; open this model (absolute path) and validate this mod.
    Written {
        mod_root: PathBuf,
        model: PathBuf,
    },
}

/// Materials of the picked model, with their files when readable.
type Materials = Result<Vec<(Resolved, Option<Mtl>)>, String>;

/// Folders a repaint mod can go in, best first: the staging area (where the mods
/// you're working on live), then your own mods folders and the folders you used
/// last. Never the game install or the Mod Hub folder, which are read only.
pub fn mod_parents(cfg: &Config) -> Vec<(&'static str, PathBuf)> {
    crate::hub::quick_picks(cfg)
}

/// The folder a mod at `mod_root` would get inside `parent`: the same folder name
/// if there is one, else `<mod_id>_1`.
fn mod_folder_in(parent: &Path, mod_root: &str, mod_id: &str) -> PathBuf {
    let name = Path::new(mod_root.trim())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}_1",
                if mod_id.is_empty() {
                    "my_livery"
                } else {
                    mod_id
                }
            )
        });
    parent.join(name)
}

pub struct Wizard {
    pub draft: Draft,
    sources: Vec<SourceList>,
    source_idx: usize,
    search: String,
    materials: Option<(String, Materials)>,
    plan: Option<Result<LiveryPlan, String>>,
    allow_overwrite: bool,
    message: Option<(bool, String)>,
    last_autosave: Option<Draft>,
    /// The mod folder last checked against the protected folders.
    checked_root: Option<String>,
}

impl Wizard {
    pub fn new(draft: Draft, ws: &Workspace) -> Self {
        let sources = list_sources(ws);
        let mut w = Wizard {
            draft,
            sources,
            source_idx: 0,
            search: String::new(),
            materials: None,
            plan: None,
            allow_overwrite: false,
            message: None,
            last_autosave: None,
            checked_root: None,
        };
        // Resuming on the review step needs the plan rebuilt.
        let step = w.draft.step;
        w.go_to(step, ws);
        // Show the list the picked vehicle came from.
        if let Some(src) = w.draft.source() {
            if let Some(i) = w.sources.iter().position(|s| s.scope == src.model.scope) {
                w.source_idx = i;
            }
        }
        w
    }

    /// Save the draft if it changed since the last save.
    pub fn autosave(&mut self, path: &Path) {
        if self.last_autosave.as_ref() != Some(&self.draft) {
            self.draft.save_autosave(path);
            self.last_autosave = Some(self.draft.clone());
        }
    }

    fn materials(&mut self, ws: &Workspace) -> Option<&Materials> {
        let key = self.draft.model.clone();
        if self.materials.as_ref().map(|(k, _)| k) != Some(&key) {
            let r = match self.draft.source() {
                Some(src) => livery::model_materials(ws, &src).map_err(|e| e.to_string()),
                None => Err("no vehicle picked".into()),
            };
            self.materials = Some((key, r));
        }
        self.materials.as_ref().map(|(_, r)| r)
    }

    /// [`Draft::problems`], plus refusing a mod folder the editor may not write to.
    fn problems(&self, step: usize, cfg: &Config) -> Vec<String> {
        let mut out = self.draft.problems(step);
        if step == 1 && self.root_protected(cfg) {
            out.insert(0, "That folder is inside the game or Mod Hub folder, which is read only. Pick your staging area instead.".into());
        }
        out
    }

    fn root_protected(&self, cfg: &Config) -> bool {
        let root = self.draft.mod_root.trim();
        !root.is_empty() && write::is_protected(Path::new(root), &cfg.protected_dirs())
    }

    /// A mod folder inside the game install or the Mod Hub folder (e.g. from an
    /// older version, which suggested the game's mods folder) can never be
    /// written, so move it to the staging area and say so.
    fn move_out_of_protected(&mut self, ws: &Workspace, cfg: &Config) {
        if self.checked_root.as_deref() == Some(self.draft.mod_root.as_str()) {
            return;
        }
        if self.root_protected(cfg) {
            if let Some((what, parent)) = mod_parents(cfg).into_iter().next() {
                let old = self.draft.mod_root.clone();
                let new = mod_folder_in(&parent, &old, &self.draft.mod_id);
                self.draft.mod_root = new.display().to_string();
                let step = self.draft.step;
                self.go_to(step, ws);
                self.message = Some((
                    true,
                    format!(
                        "The game's folder is read only, so the mod now goes in your {what}: {}",
                        new.display()
                    ),
                ));
            }
        }
        self.checked_root = Some(self.draft.mod_root.clone());
    }

    pub fn show(&mut self, ctx: &egui::Context, ws: &Workspace, cfg: &Config) -> WizardEvent {
        self.move_out_of_protected(ws, cfg);
        let mut open = true;
        let mut event = WizardEvent::None;
        egui::Window::new("Livery Wizard")
            .open(&mut open)
            .default_size([680.0, 560.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .show(ctx, |ui| {
                // Step header, TF2-style tabs across the top.
                ui.horizontal(|ui| {
                    for (i, name) in STEPS.iter().enumerate() {
                        let text = format!("{}. {name}", i + 1);
                        let reachable = (0..i).all(|s| self.problems(s, cfg).is_empty());
                        let r = ui.add_enabled(
                            reachable,
                            egui::Button::selectable(self.draft.step == i, text),
                        );
                        if r.clicked() {
                            self.go_to(i, ws);
                        }
                    }
                });
                ui.separator();
                let footer = 40.0;
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height() - footer)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.draft.step {
                        0 => self.step_vehicle(ui, ws),
                        1 => self.step_name(ui, cfg),
                        2 => self.step_textures(ui, ws),
                        _ => {
                            if let Some(e) = self.step_review(ui, ws, cfg) {
                                event = e;
                            }
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    let step = self.draft.step;
                    if theme::button_ex(ui, "Back", theme::Kind::Normal, step > 0).clicked() {
                        self.go_to(step - 1, ws);
                    }
                    let problems = self.problems(step, cfg);
                    if step + 1 < STEPS.len() {
                        let r =
                            theme::button_ex(ui, "Next", theme::Kind::Primary, problems.is_empty());
                        if r.clicked() {
                            self.go_to(step + 1, ws);
                        }
                    }
                    if let Some(p) = problems.first() {
                        ui.label(RichText::new(p).color(theme::p().warn));
                    }
                });
            });
        if !open {
            event = WizardEvent::Close;
        }
        event
    }

    fn go_to(&mut self, step: usize, ws: &Workspace) {
        self.draft.step = step;
        self.message = None;
        if step == 3 {
            self.plan = Some(self.draft.to_spec().and_then(|spec| {
                let src = self.draft.source().ok_or("no vehicle picked")?;
                livery::plan_livery(ws, &src, &spec).map_err(|e| e.to_string())
            }));
            self.allow_overwrite = false;
        }
    }

    fn step_vehicle(&mut self, ui: &mut egui::Ui, ws: &Workspace) {
        ui.label("Pick the vehicle to repaint. The original files are never changed.");
        if self.sources.is_empty() {
            ui.colored_label(
                theme::p().warn,
                "No vehicles found. Set the game folder and your mods folders in Settings, or browse for a .mdl file.",
            );
        } else {
            ui.horizontal(|ui| {
                ui.label("From:");
                egui::ComboBox::from_id_salt("source")
                    .selected_text(
                        self.sources
                            .get(self.source_idx)
                            .map_or("", |s| s.label.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        for (i, s) in self.sources.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.source_idx,
                                i,
                                format!("{} ({})", s.label, s.models.len()),
                            );
                        }
                    });
                ui.label("Search:");
                ui.text_edit_singleline(&mut self.search);
            });
            if let Some(src) = self.sources.get(self.source_idx) {
                egui::ScrollArea::vertical()
                    .id_salt("models")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        let mut shown = 0;
                        for m in &src.models {
                            if crate::commands::fuzzy_score(&self.search, m).is_none() {
                                continue;
                            }
                            let abs = Resolved {
                                scope: src.scope.clone(),
                                content_path: m.clone(),
                            }
                            .to_string();
                            if ui.selectable_label(self.draft.model == abs, m).clicked() {
                                self.draft.model = abs;
                            }
                            shown += 1;
                            if shown >= 500 {
                                ui.weak("…more; narrow the search");
                                break;
                            }
                        }
                    });
            }
        }
        ui.add_space(6.0);
        if theme::button(ui, "Browse for a .mdl file…").clicked() {
            if let Some(f) = rfd::FileDialog::new()
                .add_filter("TF3 model", &["mdl"])
                .pick_file()
            {
                match locate_picked_model(ws, &f) {
                    Some(r) => self.draft.model = r.to_string(),
                    None => self.message = Some((
                        false,
                        "That file isn't inside the game's base/content or a mod's content folder."
                            .into(),
                    )),
                }
            }
        }
        if !self.draft.model.is_empty() {
            ui.label(RichText::new(format!("Selected: {}", self.draft.model)).strong());
        }
        self.show_message(ui);
    }

    fn step_name(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        if self.draft.author.is_empty() {
            self.draft.author = cfg.author.clone();
        }
        egui::Grid::new("name")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Livery name (in game)");
                if ui
                    .text_edit_singleline(&mut self.draft.livery_name)
                    .changed()
                {
                    self.draft.sync_stem();
                }
                ui.end_row();
                ui.label("File name");
                if ui.text_edit_singleline(&mut self.draft.file_stem).changed() {
                    self.draft.stem_edited = true;
                }
                ui.end_row();
                ui.label("Available from year");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft.year_from)
                        .hint_text("keep original"),
                );
                ui.end_row();
                ui.label("Available until year");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft.year_to).hint_text("keep original"),
                );
                ui.end_row();
                ui.label("Your name");
                ui.text_edit_singleline(&mut self.draft.author);
                ui.end_row();
            });
        ui.add_space(8.0);
        ui.heading("Repaint mod");
        ui.horizontal(|ui| {
            ui.label("Folder");
            ui.add(egui::TextEdit::singleline(&mut self.draft.mod_root).desired_width(360.0));
            let parents = mod_parents(cfg);
            if theme::button(ui, "Browse…").clicked() {
                let mut d = rfd::FileDialog::new();
                if let Some((_, m)) = parents.iter().find(|(_, p)| p.is_dir()) {
                    d = d.set_directory(m);
                }
                if let Some(f) = d.pick_folder() {
                    self.draft.mod_root = f.display().to_string();
                }
            }
            if !parents.is_empty() {
                ui.menu_button("Quick picks…", |ui| {
                    for (what, parent) in &parents {
                        let target =
                            mod_folder_in(parent, &self.draft.mod_root, &self.draft.mod_id);
                        if ui
                            .selectable_label(
                                Path::new(self.draft.mod_root.trim()).parent()
                                    == Some(parent.as_path()),
                                format!("{}  ({what})", parent.display()),
                            )
                            .on_hover_text(format!("Put the mod in {}", target.display()))
                            .clicked()
                        {
                            self.draft.mod_root = target.display().to_string();
                            ui.close();
                        }
                    }
                });
            }
        });
        if self.root_protected(cfg) {
            ui.colored_label(
                theme::p().warn,
                "That's inside the game or Mod Hub folder, which the editor never writes to. Use Quick picks to put it in your staging area.",
            );
        }
        if self.draft.mod_exists() {
            let id = ModFolder::new(&self.draft.mod_root)
                .mod_id()
                .unwrap_or_default();
            ui.label(format!("Adding this livery to the existing mod '{id}'. Its mod.json gets any missing dependency; its description is left alone."));
        } else {
            egui::Grid::new("newmod")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Mod id");
                    ui.text_edit_singleline(&mut self.draft.mod_id);
                    ui.end_row();
                    ui.label("Mod name (max 32)");
                    ui.text_edit_singleline(&mut self.draft.mod_name);
                    ui.end_row();
                });
            if theme::button(ui, "Fill in from the livery name").clicked() {
                let author = suggest_mod_id(&self.draft.author);
                let stem = if self.draft.file_stem.is_empty() {
                    suggest_mod_id(&self.draft.livery_name)
                } else {
                    self.draft.file_stem.clone()
                };
                self.draft.mod_id = if author.is_empty() {
                    stem.clone()
                } else {
                    format!("{author}_{stem}")
                };
                self.draft.mod_name = self.draft.livery_name.chars().take(32).collect();
                if self.draft.mod_root.is_empty() || self.root_protected(cfg) {
                    if let Some((_, parent)) = mod_parents(cfg).into_iter().next() {
                        self.draft.mod_root = parent
                            .join(format!("{}_1", self.draft.mod_id))
                            .display()
                            .to_string();
                    }
                }
            }
        }
        self.show_message(ui);
    }

    fn step_textures(&mut self, ui: &mut egui::Ui, ws: &Workspace) {
        ui.label("Pick a new texture for each map you want to change. Everything else keeps using the original files.");
        let mats = match self.materials(ws) {
            Some(Ok(m)) => m
                .iter()
                .map(|(r, m)| (r.clone(), m.as_ref().map(Mtl::textures)))
                .collect::<Vec<_>>(),
            Some(Err(e)) => {
                ui.colored_label(theme::p().err, e.clone());
                return;
            }
            None => return,
        };
        for (material, textures) in mats {
            let key = material.to_string();
            let name = material
                .content_path
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            egui::CollapsingHeader::new(RichText::new(&name).strong())
                .id_salt(&key)
                .default_open(true)
                .show(ui, |ui| {
                    ui.weak(&key);
                    let Some(textures) = textures else {
                        ui.colored_label(theme::p().err, "couldn't read this material");
                        return;
                    };
                    if textures.is_empty() {
                        ui.weak("no textures");
                    }
                    let mut sorted = textures.clone();
                    sorted.sort_by_key(|t| !REPAINT_MAPS.contains(&t.map.as_str()));
                    egui::Grid::new(format!("{key}-grid"))
                        .num_columns(3)
                        .spacing([10.0, 4.0])
                        .show(ui, |ui| {
                            for t in sorted {
                                ui.label(friendly_map_name(&t.map));
                                match self.draft.chosen(&key, &t.map).cloned() {
                                    Some(f) => {
                                        ui.label(
                                            RichText::new(
                                                f.file_name()
                                                    .map(|n| n.to_string_lossy().into_owned())
                                                    .unwrap_or_default(),
                                            )
                                            .color(theme::p().ok),
                                        );
                                    }
                                    None => {
                                        ui.weak(format!("original: {}", t.path));
                                    }
                                }
                                ui.horizontal(|ui| {
                                    if theme::button(ui, "Browse…").clicked() {
                                        if let Some(f) = rfd::FileDialog::new()
                                            .add_filter("Texture", &["dds", "tga"])
                                            .pick_file()
                                        {
                                            self.draft.set_texture(&key, &t.map, Some(f));
                                        }
                                    }
                                    if self.draft.chosen(&key, &t.map).is_some()
                                        && ui
                                            .small_button("Clear")
                                            .on_hover_text("Keep the original")
                                            .clicked()
                                    {
                                        self.draft.set_texture(&key, &t.map, None);
                                    }
                                });
                                ui.end_row();
                            }
                        });
                });
        }
    }

    fn step_review(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        cfg: &Config,
    ) -> Option<WizardEvent> {
        let plan = match &self.plan {
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                ui.colored_label(theme::p().err, format!("Can't build the livery: {e}"));
                return None;
            }
            None => return None,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label("Saving to");
            ui.label(
                RichText::new(self.draft.mod_root.trim())
                    .monospace()
                    .strong(),
            );
        });
        ui.label("These files will be written. Nothing has been written yet.");
        let changes = plan.plan.preview();
        egui::Grid::new("changes")
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                for c in &changes {
                    let (txt, col) = match c.kind {
                        ChangeKind::New => ("new", theme::p().ok),
                        ChangeKind::Modified => ("replace", theme::p().warn),
                        ChangeKind::Unchanged => ("same", theme::p().muted),
                    };
                    ui.label(RichText::new(txt).color(col).monospace());
                    let shown = c
                        .path
                        .strip_prefix(self.draft.mod_root.trim())
                        .unwrap_or(&c.path);
                    ui.label(RichText::new(shown.display().to_string()).monospace());
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        for n in &plan.notes {
            ui.label(format!("• {n}"));
        }
        let replacing = changes
            .iter()
            .filter(|c| c.kind == ChangeKind::Modified)
            .count();
        if replacing > 0 {
            ui.checkbox(
                &mut self.allow_overwrite,
                format!(
                    "Replace {replacing} existing file(s). Copies are kept in the backups folder."
                ),
            );
        }
        ui.add_space(6.0);
        let can_write = replacing == 0 || self.allow_overwrite;
        let mut event = None;
        if theme::button_ex(ui, "Write files", theme::Kind::Primary, can_write).clicked() {
            crashlog::action(format!("livery wizard: write {}", plan.new_model));
            let opts = CommitOptions {
                allow_overwrite: self.allow_overwrite,
                backup_dir: Some(crate::config::backup_dir()),
                protected: cfg.protected_dirs(),
            };
            match plan.plan.commit(&opts) {
                Ok(r) => {
                    let root = PathBuf::from(self.draft.mod_root.trim());
                    let model = ModFolder::new(&root).content_dir().join(&plan.new_model);
                    self.message = Some((
                        true,
                        format!("Wrote {} file(s) to {}.", r.written.len(), root.display()),
                    ));
                    event = Some(WizardEvent::Written {
                        mod_root: root,
                        model,
                    });
                }
                Err(e) => self.message = Some((false, e.to_string())),
            }
        }
        let _ = ws;
        self.show_message(ui);
        event
    }

    fn show_message(&self, ui: &mut egui::Ui) {
        if let Some((ok, m)) = &self.message {
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_keeps_its_folder_name_when_moved() {
        let staging = Path::new("/home/q/staging_area");
        assert_eq!(
            mod_folder_in(staging, "/games/TF3/mods/quartz_connex_revised_1", "x"),
            staging.join("quartz_connex_revised_1")
        );
        assert_eq!(
            mod_folder_in(staging, "", "my_bus"),
            staging.join("my_bus_1")
        );
    }

    #[test]
    fn game_folder_counts_as_protected() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("Transport Fever 3");
        std::fs::create_dir_all(game.join("mods")).unwrap();
        let p = vec![game.clone()];
        assert!(write::is_protected(
            &game.join("mods/new_mod_1/mod.json"),
            &p
        ));
        assert!(!write::is_protected(
            &dir.path().join("staging_area/new_mod_1"),
            &p
        ));
    }

    #[test]
    fn draft_checks_each_step() {
        let mut d = Draft::default();
        assert!(!d.problems(0).is_empty());
        d.model = "some_mod::/vehicle/bus/bus.mdl".into();
        assert!(d.problems(0).is_empty());
        assert_eq!(
            d.source().unwrap().model.scope,
            Scope::Mod("some_mod".into())
        );
        d.livery_name = "Bus Red-White".into();
        d.sync_stem();
        assert_eq!(d.file_stem, "bus_red_white");
        d.year_from = "19x5".into();
        let p = d.problems(1);
        assert!(p.iter().any(|m| m.contains("isn't a year")), "{p:?}");
        assert!(p.iter().any(|m| m.contains("folder")));
        d.stem_edited = true;
        d.livery_name = "Other".into();
        d.sync_stem();
        assert_eq!(d.file_stem, "bus_red_white", "user edits are kept");
    }

    #[test]
    fn textures_and_autosave_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Draft {
            model: "::/vehicle/x/x.mdl".into(),
            ..Default::default()
        };
        d.set_texture(
            "::/vehicle/x/mat/a.mtl",
            "map_normal",
            Some("/t/a.dds".into()),
        );
        d.set_texture(
            "::/vehicle/x/mat/a.mtl",
            "map_normal",
            Some("/t/b.dds".into()),
        );
        assert_eq!(d.textures.len(), 1);
        assert_eq!(
            d.chosen("::/vehicle/x/mat/a.mtl", "map_normal").unwrap(),
            Path::new("/t/b.dds")
        );
        let path = dir.path().join("a/draft.json");
        d.save_autosave(&path);
        assert_eq!(Draft::load_autosave(&path).unwrap(), d);
        let spec_err = d.to_spec();
        assert!(spec_err.is_ok());
        assert_eq!(
            spec_err.unwrap().textures[0].material.scope,
            Scope::BaseGame
        );
        d.set_texture("::/vehicle/x/mat/a.mtl", "map_normal", None);
        assert!(d.textures.is_empty());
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
