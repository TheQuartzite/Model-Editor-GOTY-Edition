//! The "Dependencies & export" window.
//!
//! - **Dependencies**: every mod the open mod needs (from mod.json, modinfo.json and
//!   the `other_mod::` paths in its files), where each one was found, and what they
//!   need in turn. Found mods are read straight from where they are, so models that
//!   use them load in the preview. A missing one can be pointed at by hand.
//! - **Export**: writes a clean copy of the mod to another folder (such as the
//!   staging area) without the files it shares with its dependencies, the mod it
//!   was copied from, or the base game, with references pointed back at those.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Color32, RichText};
use tpf3_formats::deps::{self, Dependency};
use tpf3_formats::export::{self, Action, ExportPlan, Source};
use tpf3_formats::modio::human_size;
use tpf3_formats::modjson::{with_modio_ids, ModJson};
use tpf3_formats::workspace::{ModFolder, Workspace};

use crate::config::{self, Config};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dependencies,
    Export,
}

pub enum DepsEvent {
    None,
    Close,
    /// Use this mod folder for a dependency from now on.
    Locate(PathBuf),
    /// Exports go to this folder from now on.
    SetExportDir(PathBuf),
    /// mod.json of the open mod changed: re-read and re-check it.
    ModJsonChanged,
}

pub struct DepsWindow {
    pub tab: Tab,
    mod_root: PathBuf,
    deps: Option<Vec<Dependency>>,
    deps_job: Option<Receiver<Vec<Dependency>>>,
    sources: Vec<(Source, bool)>,
    dest: String,
    plan: Option<Result<ExportPlan, String>>,
    plan_job: Option<Receiver<Result<ExportPlan, String>>>,
    write_job: Option<Receiver<Result<PathBuf, String>>>,
    replace: bool,
    show_all_files: bool,
    message: Option<(bool, String)>,
    last_export: Option<PathBuf>,
    /// Notes for Mod.io and the consoles that Validate had about the open mod.
    pub upload_notes: usize,
}

impl DepsWindow {
    pub fn new(tab: Tab, ws: &Workspace, cfg: &Config) -> Self {
        let mut w = DepsWindow {
            tab,
            mod_root: ws.current.root.clone(),
            deps: None,
            deps_job: None,
            sources: Vec::new(),
            dest: cfg
                .export_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            plan: None,
            plan_job: None,
            write_job: None,
            replace: false,
            show_all_files: false,
            message: None,
            last_export: None,
            upload_notes: 0,
        };
        w.rescan(ws, cfg);
        w
    }

    pub fn mod_root(&self) -> &Path {
        &self.mod_root
    }

    /// Look for the dependencies again (in the background).
    pub fn rescan(&mut self, ws: &Workspace, cfg: &Config) {
        self.mod_root = ws.current.root.clone();
        self.plan = None;
        if !ws.current.mod_json_path().is_file() {
            self.deps = Some(Vec::new());
            return;
        }
        let ws = ws.clone();
        let hub_dirs = cfg.hub_dirs.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let hub = deps::hub_index(&hub_dirs);
            let _ = tx.send(deps::find(&ws, &hub));
        });
        self.deps_job = Some(rx);
    }

    pub fn show(&mut self, ctx: &egui::Context, ws: &Workspace, cfg: &Config) -> DepsEvent {
        let mut event = DepsEvent::None;
        let mut open = true;
        self.poll(ctx, ws, cfg, &mut event);

        egui::Window::new("Dependencies & export")
            .open(&mut open)
            .default_size([780.0, 600.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .show(ctx, |ui| {
                if !ws.current.mod_json_path().is_file() {
                    ui.label(
                        "Open a mod first (File → Open mod folder…, or a model inside a mod).",
                    );
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label("Mod:");
                    ui.monospace(ws.current_id.as_deref().unwrap_or("?"));
                    ui.weak(self.mod_root.display().to_string());
                });
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Dependencies, "Dependencies");
                    ui.selectable_value(&mut self.tab, Tab::Export, "Export");
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let e = match self.tab {
                            Tab::Dependencies => self.deps_tab(ui, ws, cfg),
                            Tab::Export => self.export_tab(ui, ws, cfg),
                        };
                        if let Some(e) = e {
                            event = e;
                        }
                    });
            });
        if !open && self.write_job.is_none() {
            return DepsEvent::Close;
        }
        event
    }

    fn poll(&mut self, ctx: &egui::Context, ws: &Workspace, cfg: &Config, event: &mut DepsEvent) {
        let wait = || ctx.request_repaint_after(std::time::Duration::from_millis(150));
        if let Some(rx) = &self.deps_job {
            match rx.try_recv() {
                Ok(d) => {
                    crashlog::action(format!(
                        "dependencies: {} found, {} missing",
                        d.iter().filter(|x| x.found()).count(),
                        d.iter().filter(|x| !x.found()).count()
                    ));
                    let copied = cfg.copied_from.get(&self.mod_root).map(PathBuf::as_path);
                    let old: Vec<(Source, bool)> = std::mem::take(&mut self.sources);
                    self.sources = export::default_sources(ws, &d, copied)
                        .into_iter()
                        .map(|s| {
                            let on = old
                                .iter()
                                .find(|(o, _)| o.scope == s.scope)
                                .is_none_or(|(_, on)| *on);
                            (s, on)
                        })
                        .collect();
                    self.deps = Some(d);
                    self.deps_job = None;
                }
                Err(mpsc::TryRecvError::Empty) => wait(),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.deps_job = None;
                    self.deps = Some(Vec::new());
                }
            }
        }
        if let Some(rx) = &self.plan_job {
            match rx.try_recv() {
                Ok(p) => {
                    self.plan = Some(p);
                    self.plan_job = None;
                }
                Err(mpsc::TryRecvError::Empty) => wait(),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.plan_job = None;
                    self.plan = Some(Err("Checking the files stopped unexpectedly.".into()));
                }
            }
        }
        if let Some(rx) = &self.write_job {
            match rx.try_recv() {
                Ok(Ok(dest)) => {
                    crashlog::action(format!("exported to {}", dest.display()));
                    self.message = Some((true, format!("Exported to {}", dest.display())));
                    self.last_export = Some(dest);
                    self.write_job = None;
                    self.replace = false;
                }
                Ok(Err(e)) => {
                    self.message = Some((false, e));
                    self.write_job = None;
                }
                Err(mpsc::TryRecvError::Empty) => wait(),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.write_job = None;
                    self.message = Some((false, "The export stopped unexpectedly.".into()));
                }
            }
        }
        let _ = event;
    }

    // ----- Dependencies -----

    fn deps_tab(&mut self, ui: &mut egui::Ui, ws: &Workspace, cfg: &Config) -> Option<DepsEvent> {
        let mut event = None;
        ui.weak("Mods this one needs. Found ones are read from where they are (nothing is copied), so models that use their files load properly while you edit.");
        ui.add_space(4.0);
        let Some(deps) = self.deps.clone() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Looking for dependencies…");
            });
            return None;
        };
        if theme::button(ui, "Look again").clicked() {
            self.rescan(ws, cfg);
        }
        if deps.is_empty() {
            ui.add_space(6.0);
            ui.label("This mod doesn't need any other mod: nothing in mod.json, modinfo.json or its files points at one.");
            return None;
        }
        let missing = deps
            .iter()
            .filter(|d| !d.found() && !d.optional && !d.only_in_scripts())
            .count();
        ui.add_space(4.0);
        if missing == 0 {
            let text = if deps.iter().all(Dependency::found) {
                format!("All {} found.", deps.len())
            } else {
                "Every mod it needs was found. Some that it can do without were not.".into()
            };
            ui.colored_label(theme::p().ok, text);
        } else {
            ui.colored_label(
                theme::p().warn,
                format!("{missing} of {} not found on this machine.", deps.len()),
            );
        }
        ui.add_space(6.0);
        for d in &deps {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (txt, col) = if d.found() {
                        ("found", theme::p().ok)
                    } else if d.optional || d.only_in_scripts() {
                        ("missing (optional)", theme::p().text_dim)
                    } else {
                        ("missing", theme::p().warn)
                    };
                    theme::pill(ui, txt, col, col.gamma_multiply(0.18));
                    ui.label(RichText::new(d.title()).strong());
                    if !d.mod_id.is_empty() && d.name.is_some() {
                        ui.monospace(&d.mod_id);
                    }
                    if let Some(m) = &d.modio_id {
                        ui.weak(format!("mod.io {m}"));
                    }
                });
                let mut why = Vec::new();
                if let Some(v) = &d.via {
                    why.push(format!("needed by {v}"));
                }
                if d.declared {
                    why.push("in mod.json".into());
                }
                if d.declared_modio {
                    why.push("in modinfo.json".into());
                }
                if !d.used_by.is_empty() {
                    why.push(format!("used by {} file(s)", d.used_by.len()));
                }
                if d.only_in_scripts() {
                    why.push("only in scripts, which may do without it".into());
                }
                ui.weak(why.join(" · ")).on_hover_text(d.used_by.join("\n"));
                if let Some(r) = &d.root {
                    ui.horizontal(|ui| {
                        ui.weak(where_from(r, cfg));
                        if theme::small_button(ui, "Show").clicked() {
                            platform::open(r);
                        }
                    });
                }
                ui.horizontal(|ui| {
                    if let Some(u) = &d.url {
                        ui.hyperlink_to("Download page", u);
                    }
                    if !d.found() || d.via.is_none() {
                        let label = if d.found() { "Use another copy…" } else { "Locate…" };
                        if theme::small_button(ui, label)
                            .on_hover_text("Pick the dependency's mod folder (the one with mod.json). The editor reads it from there; it isn't copied or changed.")
                            .clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new()
                                .set_title("Pick the dependency's mod folder (with mod.json)")
                                .pick_folder()
                            {
                                event = Some(DepsEvent::Locate(p));
                            }
                        }
                    }
                    if d.via.is_none()
                        && !d.declared
                        && !d.mod_id.is_empty()
                        && !d.used_by.is_empty()
                        && theme::small_button(ui, "Add to mod.json")
                            .on_hover_text("Files of this mod use it, but mod.json doesn't list it, so the game may not load it first.")
                            .clicked()
                    {
                        match declare(&self.mod_root, d, cfg) {
                            Ok(()) => {
                                self.message = Some((true, format!("Added {} to mod.json", d.mod_id)));
                                event = Some(DepsEvent::ModJsonChanged);
                            }
                            Err(e) => self.message = Some((false, e)),
                        }
                    }
                });
            });
        }
        self.show_message(ui);
        event
    }

    // ----- Export -----

    fn export_tab(&mut self, ui: &mut egui::Ui, ws: &Workspace, cfg: &Config) -> Option<DepsEvent> {
        let mut event = None;
        ui.weak("Writes a copy of this mod to another folder, without the files it shares with the mods below. References to those files are pointed at the originals and mod.json gets the dependency. Your working folder isn't changed.");
        ui.add_space(6.0);
        let mut changed = false;

        egui::Grid::new("export_dest")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Export to");
                ui.horizontal(|ui| {
                    if self.dest.is_empty() {
                        ui.colored_label(theme::p().warn, "no folder chosen yet");
                    } else {
                        ui.monospace(&self.dest);
                    }
                    if theme::button(ui, "Choose folder…").clicked() {
                        let mut dlg =
                            rfd::FileDialog::new().set_title("Export the mod into which folder?");
                        if !self.dest.is_empty() {
                            dlg = dlg.set_directory(self.dest.trim());
                        }
                        if let Some(d) = dlg.pick_folder() {
                            self.dest = d.display().to_string();
                            event = Some(DepsEvent::SetExportDir(d));
                            changed = true;
                        }
                    }
                });
                ui.end_row();
            });
        if let Some(name) = self.mod_root.file_name() {
            if !self.dest.is_empty() {
                ui.weak(format!(
                    "The export is the folder {}",
                    Path::new(self.dest.trim()).join(name).display()
                ));
            }
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Leave out files that are already in").strong());
        if self.deps.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Looking for dependencies…");
            });
            return event;
        }
        if self.sources.is_empty() {
            ui.weak("Nothing to compare with: this mod has no dependencies that are on this machine, and the game folder isn't set.");
        }
        for (s, on) in &mut self.sources {
            let mut label = s.label();
            if matches!(s.scope, tpf3_formats::path::Scope::Mod(ref id) if cfg.copied_from.get(&self.mod_root).and_then(|o| tpf3_formats::workspace::ModFolder::new(o).mod_id()).as_deref() == Some(id.as_str()))
            {
                label.push_str(" — the mod this one was copied from");
            }
            changed |= ui.checkbox(on, label).changed();
        }
        if theme::small_button(ui, "Also compare with another mod…")
            .on_hover_text(
                "Pick a mod folder (with mod.json), e.g. the mod you started this repaint from.",
            )
            .clicked()
        {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                match tpf3_formats::workspace::ModFolder::new(&p).mod_id() {
                    Some(id) if Some(&id) == ws.current_id.as_ref() => {
                        self.message = Some((false, "That mod has the same mod id as this one, so it can't be a dependency.".into()));
                    }
                    Some(id) => {
                        let scope = tpf3_formats::path::Scope::Mod(id);
                        self.sources.retain(|(s, _)| s.scope != scope);
                        self.sources.insert(
                            0,
                            (
                                Source {
                                    scope,
                                    content: p.join("content"),
                                    display_name: None,
                                    modio_id: None,
                                },
                                true,
                            ),
                        );
                        changed = true;
                    }
                    None => self.message = Some((false, "That folder has no mod.json.".into())),
                }
            }
        }
        if changed {
            self.plan = None;
        }

        ui.add_space(8.0);
        let dest_parent = PathBuf::from(self.dest.trim());
        let protected = cfg
            .protected_dirs()
            .iter()
            .any(|p| dest_parent.starts_with(p));
        let busy = self.plan_job.is_some() || self.write_job.is_some();
        ui.horizontal(|ui| {
            let can_check = !self.dest.trim().is_empty() && !busy && !protected;
            if theme::button_ex(ui, "Check files", theme::Kind::Normal, can_check)
                .on_hover_text("See what will be left out before anything is written")
                .clicked()
            {
                let ws = ws.clone();
                let sources: Vec<Source> = self
                    .sources
                    .iter()
                    .filter(|(_, on)| *on)
                    .map(|(s, _)| s.clone())
                    .collect();
                let dp = dest_parent.clone();
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(export::plan(&ws, &sources, &dp));
                });
                self.plan_job = Some(rx);
                self.plan = None;
                self.message = None;
            }
            if self.plan_job.is_some() {
                ui.spinner();
                ui.label("Comparing files…");
            }
        });
        if protected {
            ui.colored_label(theme::p().warn, "That's inside the game or Mod Hub folder, which the editor never writes to. Pick another folder, such as your staging area.");
        }

        match &self.plan {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(theme::p().err, e);
            }
            Some(Ok(plan)) => {
                let plan = plan.clone();
                self.plan_summary(ui, &plan);
                ui.add_space(6.0);
                if self.upload_notes > 0 {
                    ui.weak(format!(
                        "Mod.io will probably complain about {} thing(s) if you upload it. They are listed under Problems. You can export it all the same.",
                        self.upload_notes
                    ));
                }
                let exists = plan.dest.exists();
                if exists {
                    ui.checkbox(&mut self.replace, format!("Replace the existing {} (the old one is moved to the editor's backups)", plan.dest.display()));
                }
                let can = !busy && (!exists || self.replace);
                ui.horizontal(|ui| {
                    if theme::button_ex(ui, "Export", theme::Kind::Primary, can).clicked() {
                        let replace = self.replace;
                        let p = plan.clone();
                        let (tx, rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let _ = tx.send(export::write(&p, replace, &config::backup_dir()));
                        });
                        self.write_job = Some(rx);
                        self.message = None;
                    }
                    if self.write_job.is_some() {
                        ui.spinner();
                        ui.label("Writing…");
                    }
                });
            }
        }
        if let Some(d) = &self.last_export {
            if theme::small_button(ui, "Show export in file manager").clicked() {
                platform::open(d);
            }
        }
        self.show_message(ui);
        event
    }

    fn plan_summary(&mut self, ui: &mut egui::Ui, plan: &ExportPlan) {
        let (kn, kb) = plan.kept();
        let (ln, lb) = plan.left_out();
        let rewritten = plan
            .files
            .iter()
            .filter(|f| matches!(f.action, Action::Rewritten(_)))
            .count();
        let junk = plan
            .files
            .iter()
            .filter(|f| f.action == Action::Junk)
            .count();
        ui.add_space(6.0);
        ui.label(format!(
            "{kn} file(s) exported ({}), {ln} left out ({}).",
            human_size(kb),
            human_size(lb)
        ));
        if rewritten > 0 {
            ui.label(format!(
                "{rewritten} file(s) get their paths pointed at the originals."
            ));
        }
        if junk > 0 {
            ui.weak(format!("{junk} backup or hidden file(s) skipped."));
        }
        if !plan.added_deps.is_empty() {
            ui.label(format!(
                "mod.json gets the dependency: {}",
                plan.added_deps.join(", ")
            ));
        }
        for n in &plan.notes {
            ui.weak(n);
        }
        ui.checkbox(&mut self.show_all_files, "Show every file");
        let rows: Vec<_> = plan
            .files
            .iter()
            .filter(|f| self.show_all_files || !matches!(f.action, Action::Keep))
            .collect();
        egui::Grid::new("export_files")
            .striped(true)
            .num_columns(2)
            .show(ui, |ui| {
                for f in rows {
                    let (txt, col) = match &f.action {
                        Action::Keep => ("kept".to_string(), theme::p().text_dim),
                        Action::Rewritten(n) => {
                            (format!("kept, {n} path(s) changed"), theme::p().accent)
                        }
                        Action::LeftOut(to) => (format!("left out → {to}"), theme::p().ok),
                        Action::Junk => ("skipped".to_string(), theme::p().text_dim),
                    };
                    ui.monospace(&f.rel);
                    ui.colored_label(col, txt);
                    ui.end_row();
                }
            });
    }

    fn show_message(&self, ui: &mut egui::Ui) {
        if let Some((ok, m)) = &self.message {
            ui.add_space(6.0);
            let col: Color32 = if *ok { theme::p().ok } else { theme::p().err };
            ui.colored_label(col, m);
        }
    }
}

/// "In your mods folder", "In the Mod Hub", … for a found dependency.
fn where_from(root: &Path, cfg: &Config) -> String {
    let place = if cfg.extra_mods.iter().any(|r| r == root) {
        "located by you"
    } else if cfg.hub_dirs.iter().any(|h| root.starts_with(h)) {
        "Mod Hub"
    } else if cfg.game_dir.as_ref().is_some_and(|g| root.starts_with(g)) {
        "game folder (DLC)"
    } else {
        "mods folder"
    };
    format!("{place}: {}", root.display())
}

/// Add a dependency to the open mod's mod.json, and its Mod.io number to modinfo.json.
fn declare(mod_root: &Path, d: &Dependency, cfg: &Config) -> Result<(), String> {
    if cfg.protected_dirs().iter().any(|p| mod_root.starts_with(p)) {
        return Err("This mod is in the game or Mod Hub folder, which the editor never changes. Copy it to your mods folder first.".into());
    }
    let path = mod_root.join("mod.json");
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("couldn't read mod.json: {e}"))?;
    let mut mj: ModJson =
        serde_json::from_str(&text).map_err(|e| format!("couldn't read mod.json: {e}"))?;
    mj.add_dependency(&d.mod_id, d.name.as_deref());
    let bak = config::backup_dir().join("mod.json.before-dependency");
    let _ = std::fs::create_dir_all(config::backup_dir());
    let _ = std::fs::write(&bak, &text);
    tpf3_formats::write::write_atomic(&path, mj.to_json().as_bytes())
        .map_err(|e| format!("couldn't write mod.json: {e}"))?;
    let path = ModFolder::new(mod_root).mod_info_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    if let Some(new) = with_modio_ids(&text, &d.modio_id) {
        let _ = std::fs::write(
            config::backup_dir().join("modinfo.json.before-dependency"),
            &text,
        );
        tpf3_formats::write::write_atomic(&path, new.as_bytes())
            .map_err(|e| format!("couldn't write modinfo.json: {e}"))?;
    }
    Ok(())
}
