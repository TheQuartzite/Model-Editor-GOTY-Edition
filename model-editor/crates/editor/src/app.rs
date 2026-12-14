//! The main window, laid out like TF2's model editor: menu and big action buttons
//! along the top, the model tree on the left, details in the middle, problems at
//! the bottom.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, RichText};
use tf3_formats::mdl::Mdl;
use tf3_formats::mtl::{friendly_map_name, Mtl};
use tf3_formats::path::{ResPath, Resolved, Scope};
use tf3_formats::validate::{validate, Report, Severity};
use tf3_formats::workspace::{Location, Workspace};

use crate::commands::{fuzzy_score, Cmd};
use crate::config::{self, Config};
use crate::hub::{HubEvent, HubWindow};
use crate::viewport::{Highlight, Viewport};
use crate::wizard::{Draft, Wizard, WizardEvent};

struct OpenModel {
    file: PathBuf,
    /// Where it sits: which mod (or base game) and its content path.
    at: Option<Resolved>,
    mdl: Result<Mdl, String>,
}

#[derive(Clone, PartialEq)]
enum Selection {
    None,
    Mesh(String),
    Material(String),
}

struct Palette {
    query: String,
    selected: usize,
}

pub struct App {
    cfg: Config,
    ws: Workspace,
    mod_root: Option<PathBuf>,
    model: Option<OpenModel>,
    selection: Selection,
    /// Texture chosen in the details panel, for "open in art app".
    selected_texture: Option<PathBuf>,
    report: Option<Report>,
    show_problems: bool,
    palette: Option<Palette>,
    settings_open: bool,
    settings_text: Option<SettingsForm>,
    wizard: Option<Wizard>,
    hub: Option<HubWindow>,
    status: String,
    crash_banner: Option<PathBuf>,
    resume_banner: Option<Draft>,
    last_autosave_check: f64,
    viewport: Viewport,
}

#[derive(Clone)]
struct SettingsForm {
    game_dir: String,
    mods_dirs: String,
    hub_dirs: String,
    author: String,
    art_app: String,
    keys: Vec<(Cmd, String)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let cfg = Config::load();
        let crash =
            crashlog::latest_crash_log(None).filter(|p| cfg.last_seen_crash.as_ref() != Some(p));
        let resume =
            Draft::load_autosave(&config::autosave_path()).filter(|d| *d != Draft::default());
        let ws = Self::workspace_for(&cfg, None);
        let mut app = App {
            cfg,
            ws,
            mod_root: None,
            model: None,
            selection: Selection::None,
            selected_texture: None,
            report: None,
            show_problems: true,
            palette: None,
            settings_open: false,
            settings_text: None,
            wizard: None,
            hub: None,
            status: "Open a model (Ctrl+O) or start the Livery Wizard (Ctrl+L). Ctrl+K finds any command.".into(),
            crash_banner: crash,
            resume_banner: resume,
            last_autosave_check: 0.0,
            viewport: Viewport::new(cc.gl.clone()),
        };
        for arg in std::env::args().skip(1) {
            if arg == "--wizard" {
                // Open the Livery Wizard straight away, resuming any autosave.
                let d = app.resume_banner.take().unwrap_or_else(|| Draft {
                    author: app.cfg.author.clone(),
                    ..Default::default()
                });
                app.wizard = Some(Wizard::new(d, &app.ws));
            } else if arg == "--hub" {
                app.hub = Some(HubWindow::new(&app.cfg));
            } else {
                app.open_path(Path::new(&arg));
            }
        }
        app
    }

    fn workspace_for(cfg: &Config, mod_root: Option<&Path>) -> Workspace {
        let mut ws = Workspace::new(mod_root.map(Path::to_path_buf).unwrap_or_default());
        if let Some(g) = &cfg.game_dir {
            ws.set_game_dir(g);
        }
        for m in &cfg.mods_dirs {
            ws.add_mods_dir(m);
        }
        // After your own mods, so an edited copy wins over the Mod Hub original.
        for h in &cfg.hub_dirs {
            ws.add_hub_dir(h);
        }
        ws
    }

    fn refresh_workspace(&mut self) {
        self.ws = Self::workspace_for(&self.cfg, self.mod_root.as_deref());
    }

    fn save_config(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.status = format!("Couldn't save settings: {e}");
        }
    }

    // ----- Commands -----

    fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        crashlog::action(format!("command: {}", cmd.id()));
        match cmd {
            Cmd::CommandMenu => {
                self.palette = Some(Palette {
                    query: String::new(),
                    selected: 0,
                })
            }
            Cmd::OpenModel => {
                if let Some(f) = rfd::FileDialog::new()
                    .add_filter("TF3 model", &["mdl"])
                    .pick_file()
                {
                    self.open_path(&f);
                }
            }
            Cmd::OpenMod => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.open_path(&d);
                }
            }
            Cmd::ModHub => {
                if self.hub.is_none() {
                    self.hub = Some(HubWindow::new(&self.cfg));
                }
            }
            Cmd::LiveryWizard => {
                if self.wizard.is_none() {
                    let mut d = Draft {
                        author: self.cfg.author.clone(),
                        ..Default::default()
                    };
                    if let Some(m) = self.model.as_ref().and_then(|m| m.at.clone()) {
                        if !matches!(m.scope, Scope::Current) {
                            d.model = m.to_string();
                        }
                    }
                    self.wizard = Some(Wizard::new(d, &self.ws));
                }
            }
            Cmd::Validate => self.validate(),
            Cmd::ToggleProblems => self.show_problems = !self.show_problems,
            Cmd::OpenInArtApp => self.open_in_art_app(),
            Cmd::Settings => {
                self.settings_open = true;
                self.settings_text = None;
            }
            Cmd::OpenCrashLogs => {
                let dir = crashlog::default_dir();
                let _ = std::fs::create_dir_all(&dir);
                open_with_system(&dir);
            }
            Cmd::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// Open a `.mdl` (and its mod), or a mod folder.
    fn open_path(&mut self, path: &Path) {
        crashlog::action(format!("open {}", path.display()));
        if path.is_dir() {
            self.mod_root = Some(path.to_path_buf());
            self.model = None;
            self.viewport.clear();
            self.refresh_workspace();
            self.validate();
            self.status = format!("Opened mod {}", path.display());
            crashlog::set_open_files(vec![path.to_path_buf()]);
            return;
        }
        let mod_root = path
            .ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == "content"))
            .and_then(Path::parent)
            .filter(|r| r.join("mod.json").is_file())
            .map(Path::to_path_buf);
        self.mod_root = mod_root.clone();
        self.refresh_workspace();
        let at = mod_root
            .as_ref()
            .and_then(|r| path.strip_prefix(r.join("content")).ok())
            .map(|p| Resolved {
                scope: Scope::Current,
                content_path: p.to_string_lossy().replace('\\', "/"),
            })
            .map(|r| match &self.ws.current_id {
                Some(id) => Resolved {
                    scope: Scope::Mod(id.clone()),
                    ..r
                },
                None => r,
            })
            .or_else(|| crate::wizard::locate_picked_model(&self.ws, path));
        let mdl = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()));
        self.viewport.set_model(
            self.ws.clone(),
            path.to_path_buf(),
            mdl.as_ref().ok().cloned(),
        );
        self.model = Some(OpenModel {
            file: path.to_path_buf(),
            at,
            mdl,
        });
        self.selection = Selection::None;
        self.cfg.add_recent(path);
        self.save_config();
        crashlog::set_open_files(vec![path.to_path_buf()]);
        if self.mod_root.is_some() {
            self.validate();
        } else {
            self.report = None;
        }
        self.status = format!("Opened {}", path.display());
    }

    fn validate(&mut self) {
        let Some(root) = &self.mod_root else {
            self.status =
                "Validate needs a mod: open a model inside a mod, or a mod folder.".into();
            return;
        };
        crashlog::action(format!("validate {}", root.display()));
        let r = validate(&self.ws);
        self.status = format!(
            "Validated: {} error(s), {} warning(s), {} note(s)",
            r.count(Severity::Error),
            r.count(Severity::Warning),
            r.count(Severity::Info)
        );
        self.report = Some(r);
        self.show_problems = true;
    }

    fn open_in_art_app(&mut self) {
        let Some(tex) = self.selected_texture.clone() else {
            self.status = "Select a texture in a material first.".into();
            return;
        };
        let cmd = self.cfg.art_app.trim().to_string();
        if cmd.is_empty() {
            self.status = "Set the art app command in Settings first.".into();
            return;
        }
        let mut parts: Vec<&str> = cmd.split_whitespace().collect();
        // Inside the Flatpak sandbox, start the art app on the host.
        if std::env::var_os("FLATPAK_ID").is_some() {
            parts.splice(0..0, ["flatpak-spawn", "--host"]);
        }
        let prog = parts[0];
        match std::process::Command::new(prog)
            .args(&parts[1..])
            .arg(&tex)
            .spawn()
        {
            Ok(_) => self.status = format!("Opened {} in the art app", tex.display()),
            Err(e) => self.status = format!("Couldn't start '{prog}': {e}"),
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() && self.palette.is_none() {
            // Still allow the command menu while typing elsewhere.
            if let Some(sc) = Cmd::CommandMenu.shortcut(&self.cfg.keybindings) {
                if ctx.input_mut(|i| i.consume_shortcut(&sc)) {
                    self.run(Cmd::CommandMenu, ctx);
                }
            }
            return;
        }
        for &cmd in Cmd::ALL {
            if let Some(sc) = cmd.shortcut(&self.cfg.keybindings) {
                if ctx.input_mut(|i| i.consume_shortcut(&sc)) {
                    self.run(cmd, ctx);
                }
            }
        }
    }

    // ----- Panels -----

    fn top_bar(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        let b = self.cfg.keybindings.clone();
        let b = &b;
        let recent = self.cfg.recent.clone();
        let mut open_recent = None;
        let item = |ui: &mut egui::Ui, c: Cmd, out: &mut Option<Cmd>| {
            let sc = c.shortcut_text(b);
            if ui
                .add(egui::Button::new(c.label()).shortcut_text(sc))
                .clicked()
            {
                *out = Some(c);
                ui.close();
            }
        };
        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    item(ui, Cmd::OpenModel, &mut cmd);
                    item(ui, Cmd::OpenMod, &mut cmd);
                    item(ui, Cmd::ModHub, &mut cmd);
                    ui.menu_button("Recent", |ui| {
                        if recent.is_empty() {
                            ui.weak("nothing yet");
                        }
                        for r in &recent {
                            if ui.button(r.display().to_string()).clicked() {
                                open_recent = Some(r.clone());
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    item(ui, Cmd::Quit, &mut cmd);
                });
                ui.menu_button("Tools", |ui| {
                    item(ui, Cmd::LiveryWizard, &mut cmd);
                    item(ui, Cmd::Validate, &mut cmd);
                    item(ui, Cmd::OpenInArtApp, &mut cmd);
                    ui.separator();
                    item(ui, Cmd::Settings, &mut cmd);
                });
                ui.menu_button("View", |ui| {
                    item(ui, Cmd::ToggleProblems, &mut cmd);
                    item(ui, Cmd::CommandMenu, &mut cmd);
                });
                ui.menu_button("Help", |ui| {
                    item(ui, Cmd::OpenCrashLogs, &mut cmd);
                    ui.label(format!("TF3 model editor {}", env!("CARGO_PKG_VERSION")));
                });
                // TF2's big action buttons, top right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled(false, egui::Button::new("SCREENSHOT"))
                        .on_disabled_hover_text("Automatic icons come in a later phase. For now, use the official editor's SCREENSHOT button.");
                    if ui.button(RichText::new("VALIDATE").strong()).clicked() {
                        cmd = Some(Cmd::Validate);
                    }
                    if ui.button(RichText::new("LIVERY WIZARD").strong()).clicked() {
                        cmd = Some(Cmd::LiveryWizard);
                    }
                });
            });
        });
        if let Some(r) = open_recent {
            self.open_path(&r);
        }
        cmd
    }

    fn banners(&mut self, ui: &mut egui::Ui) {
        if self.crash_banner.is_none() && self.resume_banner.is_none() {
            return;
        }
        egui::Panel::top("banners").show(ui, |ui| {
            if let Some(log) = self.crash_banner.clone() {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        Color32::from_rgb(230, 170, 60),
                        "⚠ The editor crashed last time. A detailed log was saved:",
                    );
                    ui.monospace(log.display().to_string());
                    if ui.button("Open log").clicked() {
                        open_with_system(&log);
                    }
                    if ui.button("Dismiss").clicked() {
                        self.cfg.last_seen_crash = Some(log.clone());
                        self.crash_banner = None;
                        self.save_config();
                    }
                });
            }
            if let Some(d) = self.resume_banner.clone() {
                ui.horizontal(|ui| {
                    let what = if d.livery_name.is_empty() {
                        "an unfinished livery".to_string()
                    } else {
                        format!("the unfinished livery \"{}\"", d.livery_name)
                    };
                    ui.label(format!("Autosave found {what}."));
                    if ui.button("Resume").clicked() {
                        self.wizard = Some(Wizard::new(d, &self.ws));
                        self.resume_banner = None;
                    }
                    if ui.button("Discard").clicked() {
                        let _ = std::fs::remove_file(config::autosave_path());
                        self.resume_banner = None;
                    }
                });
            }
        });
    }

    fn problems_panel(&mut self, ui: &mut egui::Ui) {
        if !self.show_problems {
            return;
        }
        let mut open_file = None;
        egui::Panel::bottom("problems")
            .resizable(true)
            .default_size(160.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong("Problems");
                    if let Some(r) = &self.report {
                        ui.weak(format!(
                            "{} error(s), {} warning(s), {} note(s)",
                            r.count(Severity::Error),
                            r.count(Severity::Warning),
                            r.count(Severity::Info)
                        ));
                    }
                });
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let Some(r) = &self.report else {
                            ui.weak("Nothing validated yet.");
                            return;
                        };
                        if r.issues.is_empty() {
                            ui.colored_label(
                                Color32::from_rgb(120, 200, 120),
                                "No problems found.",
                            );
                        }
                        for i in &r.issues {
                            let (label, col) = match i.severity {
                                Severity::Error => ("error", Color32::from_rgb(235, 90, 90)),
                                Severity::Warning => ("warning", Color32::from_rgb(230, 170, 60)),
                                Severity::Info => ("note", Color32::from_rgb(110, 170, 220)),
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(label).color(col).monospace());
                                if let Some(f) = &i.file {
                                    let place = match i.line {
                                        Some(l) => format!("{f}:{l}"),
                                        None => f.clone(),
                                    };
                                    let link = ui.link(RichText::new(place).monospace());
                                    if link.clicked() && f.ends_with(".mdl") {
                                        open_file = Some(f.clone());
                                    }
                                }
                                ui.label(&i.message);
                                if let Some(h) = &i.hint {
                                    ui.weak(format!("Fix: {h}"));
                                }
                            });
                        }
                    });
            });
        if let (Some(f), Some(root)) = (open_file, self.mod_root.clone()) {
            self.open_path(&root.join(f));
        }
    }

    fn tree_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("tree")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| {
                ui.strong("Model");
                ui.separator();
                let Some(m) = &self.model else {
                    ui.weak("No model open.");
                    if let Some(root) = &self.mod_root {
                        ui.weak(format!("Mod: {}", root.display()));
                    }
                    return;
                };
                ui.label(
                    m.file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
                if let Some(at) = &m.at {
                    ui.weak(at.to_string());
                }
                let mdl = match &m.mdl {
                    Ok(mdl) => mdl,
                    Err(e) => {
                        ui.colored_label(Color32::LIGHT_RED, format!("Can't read this model: {e}"));
                        return;
                    }
                };
                if let Some(n) = mdl.name() {
                    ui.label(format!("Name: {n}"));
                }
                let (from, to) = mdl.availability();
                if from.is_some() || to.is_some() {
                    let y = |v: Option<f64>| {
                        v.filter(|v| *v > 0.0)
                            .map_or("–".to_string(), |v| v.to_string())
                    };
                    ui.label(format!("Available: {} to {}", y(from), y(to)));
                }
                if !mdl.is_tf3() {
                    ui.colored_label(
                        Color32::from_rgb(230, 170, 60),
                        "TF2 format (no version = 2)",
                    );
                }
                ui.separator();
                let meshes = mdl.mesh_refs();
                let mats = mdl.material_refs();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for lod in mdl.lods() {
                            let range = |v: Option<f64>| v.map_or("?".into(), |v| v.to_string());
                            egui::CollapsingHeader::new(format!(
                                "LOD {}  ({}–{} m)",
                                lod.index,
                                range(lod.visible_from),
                                range(lod.visible_to)
                            ))
                            .default_open(lod.index == 0)
                            .show(ui, |ui| {
                                for mesh in meshes.iter().filter(|r| r.lod == lod.index) {
                                    egui::CollapsingHeader::new(&mesh.node_path)
                                        .id_salt((lod.index, &mesh.node_path))
                                        .default_open(true)
                                        .show(ui, |ui| {
                                            let sel = Selection::Mesh(mesh.path.clone());
                                            if ui
                                                .selectable_label(
                                                    self.selection == sel,
                                                    format!("Mesh  {}", mesh.path),
                                                )
                                                .clicked()
                                            {
                                                self.selection = sel;
                                            }
                                            for mat in mats.iter().filter(|r| {
                                                r.lod == lod.index && r.node_path == mesh.node_path
                                            }) {
                                                let sel = Selection::Material(mat.path.clone());
                                                if ui
                                                    .selectable_label(
                                                        self.selection == sel,
                                                        format!(
                                                            "Material {}  {}",
                                                            mat.slot + 1,
                                                            mat.path
                                                        ),
                                                    )
                                                    .clicked()
                                                {
                                                    self.selection = sel;
                                                    self.selected_texture = None;
                                                }
                                            }
                                        });
                                }
                            });
                        }
                    });
            });
    }

    /// The 3D preview fills the middle of the window.
    fn preview_panel(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            if self.model.is_none() {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.heading("TF3 model editor");
                    ui.label("Open a model with Ctrl+O, or repaint a vehicle with the Livery Wizard (Ctrl+L).");
                    ui.label("Press Ctrl+K to search every command.");
                });
                return;
            }
            let highlight = match &self.selection {
                Selection::None => Highlight::None,
                Selection::Mesh(p) => Highlight::Mesh(p.clone()),
                Selection::Material(p) => Highlight::Material(p.clone()),
            };
            self.viewport.show(ui, &highlight);
        });
    }

    /// Details of the mesh or material picked in the tree, on the right.
    fn details_panel(&mut self, ui: &mut egui::Ui) {
        if self.selection == Selection::None || self.model.is_none() {
            return;
        }
        egui::Panel::right("details")
            .resizable(true)
            .default_size(340.0)
            .show(ui, |ui| {
            let Some(m) = &self.model else { return };
            let from = m.at.clone();
            match self.selection.clone() {
                Selection::None => {}
                Selection::Mesh(p) => {
                    ui.heading("Mesh");
                    ui.monospace(&p);
                    ui.label(describe_path(&p));
                    ui.weak("Meshes are kept as they are; repaints only change materials and textures.");
                }
                Selection::Material(p) => {
                    ui.heading("Material");
                    ui.monospace(&p);
                    ui.label(describe_path(&p));
                    let Some(from) = from else {
                        ui.weak("This model isn't in a mod or the base game, so its material can't be found.");
                        return;
                    };
                    let Ok(rp) = ResPath::parse(&p) else { return };
                    let target = rp.resolve(&from.content_path, &from.scope);
                    match self.ws.locate(&target) {
                        Location::Found(file) => match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Mtl::parse(t).map_err(|e| e.to_string())) {
                            Ok(mtl) => {
                                ui.label(format!("Type: {}", mtl.material_type().unwrap_or("(none)")));
                                ui.add_space(4.0);
                                egui::Grid::new("tex").num_columns(2).striped(true).show(ui, |ui| {
                                    for t in mtl.textures() {
                                        let tex_target = ResPath::parse(&t.path).map(|r| r.resolve(&target.content_path, &target.scope));
                                        let tex_file = tex_target.ok().and_then(|r| match self.ws.locate(&r) {
                                            Location::Found(f) => Some(f),
                                            _ => None,
                                        });
                                        let sel = tex_file.is_some() && self.selected_texture == tex_file;
                                        if ui.selectable_label(sel, friendly_map_name(&t.map)).clicked() {
                                            self.selected_texture = tex_file.clone();
                                        }
                                        let col = if tex_file.is_some() { Color32::GRAY } else { Color32::LIGHT_RED };
                                        ui.label(RichText::new(&t.path).monospace().color(col));
                                        ui.end_row();
                                    }
                                });
                                if self.selected_texture.is_some() {
                                    ui.weak("Ctrl+E opens the selected texture in the art app.");
                                }
                            }
                            Err(e) => {
                                ui.colored_label(Color32::LIGHT_RED, format!("Can't read: {e}"));
                            }
                        },
                        Location::Missing(f) => {
                            ui.colored_label(Color32::LIGHT_RED, format!("Not found: {}", f.display()));
                        }
                        Location::Unknown(why) => {
                            ui.weak(format!("Can't look this up: {why}"));
                        }
                    }
                }
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.weak(&self.status);
            });
        });
    }

    fn palette_window(&mut self, ctx: &egui::Context) -> Option<Cmd> {
        let pal = self.palette.as_mut()?;
        let mut chosen = None;
        let mut close = false;
        let mut matches: Vec<(usize, Cmd)> = Cmd::ALL
            .iter()
            .filter(|c| **c != Cmd::CommandMenu)
            .filter_map(|c| fuzzy_score(&pal.query, c.label()).map(|s| (s, *c)))
            .collect();
        matches.sort_by_key(|(s, _)| *s);
        egui::Window::new("Command menu")
            .title_bar(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
            .fixed_size([420.0, 0.0])
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut pal.query)
                        .hint_text("Type a command…")
                        .desired_width(f32::INFINITY),
                );
                r.request_focus();
                ui.input(|i| {
                    if i.key_pressed(egui::Key::ArrowDown) {
                        pal.selected += 1;
                    }
                    if i.key_pressed(egui::Key::ArrowUp) {
                        pal.selected = pal.selected.saturating_sub(1);
                    }
                    if i.key_pressed(egui::Key::Escape) {
                        close = true;
                    }
                });
                pal.selected = pal.selected.min(matches.len().saturating_sub(1));
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                for (i, (_, c)) in matches.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(i == pal.selected, c.label()).clicked() {
                            chosen = Some(*c);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.weak(c.shortcut_text(&self.cfg.keybindings));
                        });
                    });
                }
                if enter {
                    chosen = matches.get(pal.selected).map(|(_, c)| *c);
                }
            });
        if close || chosen.is_some() {
            self.palette = None;
        }
        chosen
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let form = self.settings_text.get_or_insert_with(|| SettingsForm {
            game_dir: self
                .cfg
                .game_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            mods_dirs: self
                .cfg
                .mods_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            hub_dirs: self
                .cfg
                .hub_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            author: self.cfg.author.clone(),
            art_app: self.cfg.art_app.clone(),
            keys: Cmd::ALL
                .iter()
                .map(|c| (*c, c.shortcut_text(&self.cfg.keybindings)))
                .collect(),
        });
        let mut open = true;
        let mut save = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                egui::Grid::new("settings")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Game folder");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut form.game_dir)
                                    .desired_width(300.0)
                                    .hint_text("…/steamapps/common/Transport Fever 3"),
                            );
                            if ui.button("Browse…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    form.game_dir = d.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Mods folders\n(one per line)");
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut form.mods_dirs)
                                    .desired_rows(3)
                                    .desired_width(300.0),
                            );
                            if ui.button("Add folder…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    if !form.mods_dirs.is_empty() {
                                        form.mods_dirs.push('\n');
                                    }
                                    form.mods_dirs.push_str(&d.display().to_string());
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Mod Hub (mod.io)\nfolders, read only");
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut form.hub_dirs)
                                    .desired_rows(2)
                                    .desired_width(300.0)
                                    .hint_text("~/mod.io/common/10640/mods"),
                            );
                            if ui.button("Add folder…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    if !form.hub_dirs.is_empty() {
                                        form.hub_dirs.push('\n');
                                    }
                                    form.hub_dirs.push_str(&d.display().to_string());
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Your name");
                        ui.text_edit_singleline(&mut form.author);
                        ui.end_row();
                        ui.label("Art app command");
                        ui.add(
                            egui::TextEdit::singleline(&mut form.art_app)
                                .hint_text("e.g. flatpak run org.example.ArtApp"),
                        );
                        ui.end_row();
                    });
                ui.add_space(6.0);
                egui::CollapsingHeader::new("Keyboard shortcuts").show(ui, |ui| {
                    egui::Grid::new("keys").num_columns(2).show(ui, |ui| {
                        for (c, text) in form.keys.iter_mut() {
                            ui.label(c.label());
                            let ok =
                                text.is_empty() || crate::commands::parse_shortcut(text).is_some();
                            let mut te = egui::TextEdit::singleline(text).desired_width(140.0);
                            if !ok {
                                te = te.text_color(Color32::LIGHT_RED);
                            }
                            ui.add(te);
                            ui.end_row();
                        }
                    });
                    ui.weak(
                        "Write shortcuts like Ctrl+K, Ctrl+Shift+O or F5. Leave empty for none.",
                    );
                });
                ui.add_space(6.0);
                if ui.button("Save").clicked() {
                    save = true;
                }
            });
        if save {
            let f = self.settings_text.clone().unwrap();
            self.cfg.game_dir = Some(f.game_dir.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            self.cfg.mods_dirs = f
                .mods_dirs
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect();
            self.cfg.hub_dirs = f
                .hub_dirs
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect();
            self.cfg.author = f.author.trim().to_string();
            self.cfg.art_app = f.art_app.trim().to_string();
            self.cfg.keybindings = f
                .keys
                .iter()
                .filter(|(c, t)| {
                    *t != c.default_shortcut()
                        && (t.is_empty() || crate::commands::parse_shortcut(t).is_some())
                })
                .map(|(c, t)| (c.id().to_string(), t.clone()))
                .collect();
            self.save_config();
            self.refresh_workspace();
            self.status = "Settings saved.".into();
            open = false;
        }
        if !open {
            self.settings_open = false;
            self.settings_text = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_shortcuts(&ctx);
        if let Some(c) = self.top_bar(ui) {
            self.run(c, &ctx);
        }
        self.banners(ui);
        self.status_bar(ui);
        self.problems_panel(ui);
        self.tree_panel(ui);
        self.details_panel(ui);
        self.preview_panel(ui);

        if let Some(c) = self.palette_window(&ctx) {
            self.run(c, &ctx);
        }
        self.settings_window(&ctx);
        self.hub_window(&ctx);

        if let Some(w) = self.wizard.as_mut() {
            match w.show(&ctx, &self.ws, &self.cfg) {
                WizardEvent::None => {}
                WizardEvent::Close => {
                    // Closing keeps the autosave so it can be resumed; finishing deletes it.
                    self.wizard = None;
                }
                WizardEvent::Written { mod_root, model } => {
                    let author = w.draft.author.clone();
                    let _ = std::fs::remove_file(config::autosave_path());
                    if self.cfg.author.is_empty() && !author.is_empty() {
                        self.cfg.author = author;
                        self.save_config();
                    }
                    self.wizard = None;
                    self.mod_root = Some(mod_root);
                    self.open_path(&model);
                    self.status = format!("Livery written. {}", self.status);
                }
            }
            // Autosave the form every couple of seconds.
            let now = ctx.input(|i| i.time);
            if now - self.last_autosave_check > 2.0 {
                self.last_autosave_check = now;
                if let Some(w) = self.wizard.as_mut() {
                    w.autosave(&config::autosave_path());
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.viewport.destroy();
        if let Some(w) = self.wizard.as_mut() {
            w.autosave(&config::autosave_path());
        }
    }
}

impl App {
    fn hub_window(&mut self, ctx: &egui::Context) {
        let Some(h) = self.hub.as_mut() else {
            return;
        };
        let event = h.show(ctx, &self.cfg);
        match event {
            HubEvent::None => {}
            HubEvent::Close => self.hub = None,
            HubEvent::OpenModel(p) => self.open_path(&p),
            HubEvent::Repaint(model) => {
                if self.wizard.is_some() {
                    self.status = "Finish or close the Livery Wizard that's open first.".into();
                    return;
                }
                let d = Draft {
                    author: self.cfg.author.clone(),
                    model,
                    ..Default::default()
                };
                self.wizard = Some(Wizard::new(d, &self.ws));
            }
            HubEvent::SetHubDir(d) => {
                self.cfg.hub_dirs = vec![d];
                self.save_config();
                self.refresh_workspace();
                if let Some(h) = self.hub.as_mut() {
                    h.rescan(&self.cfg);
                }
            }
            HubEvent::Ported(dest) => {
                // Remember the folder for next time, and make sure the editor
                // looks for mods there.
                if let Some(parent) = dest.parent() {
                    self.cfg.port_dir = Some(parent.to_path_buf());
                    if !self.cfg.mods_dirs.iter().any(|d| d == parent) {
                        self.cfg.mods_dirs.push(parent.to_path_buf());
                    }
                    self.save_config();
                }
                self.open_path(&dest);
                self.status = format!("Copied the Mod Hub mod to {}", dest.display());
            }
        }
    }
}

fn describe_path(p: &str) -> String {
    match ResPath::parse(p) {
        Ok(r) => format!(
            "In {}{}.",
            r.scope,
            if r.absolute {
                ""
            } else {
                ", relative to the model"
            }
        ),
        Err(e) => format!("Problem with this path: {e}"),
    }
}

/// Open a file or folder with the desktop's default app (works inside Flatpak).
fn open_with_system(p: &Path) {
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}
