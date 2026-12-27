//! The Mod Hub window: every mod installed from TPF3's in-game Mod Hub (mod.io),
//! with its vehicles. Open or repaint any of them straight from the Mod Hub folder,
//! or copy a whole mod into your own mods folder to edit it. The Mod Hub folder is
//! only ever read.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Color32, RichText};
use tpf3_formats::modio::{self, HubMod, PortOptions, PortPlan};
use tpf3_formats::publish::Audience;

use crate::commands::fuzzy_score;
use crate::config::Config;
use crate::theme;
use crate::tool_icons::{meant_for_box, MEANT_FOR};

pub enum HubEvent {
    None,
    Close,
    /// Open this `.mdl`.
    OpenModel(PathBuf),
    /// Start the Livery Wizard on this model (absolute form, `mod_id::/vehicle/...`).
    Repaint(String),
    /// Use this folder as the Mod Hub folder from now on.
    SetHubDir(PathBuf),
    /// A copy was made at the first folder, from the second: refresh and open it.
    Ported(PathBuf, PathBuf),
}

pub struct HubWindow {
    mods: Vec<HubMod>,
    search: String,
    selected: Option<usize>,
    dest: String,
    new_id: String,
    pub meant_for: Option<Audience>,
    plan: Option<Result<PortPlan, String>>,
    /// The copy running in the background.
    job: Option<Receiver<Result<(PathBuf, PathBuf), String>>>,
    message: Option<(bool, String)>,
    /// Where the last copy went, for "Show in file manager".
    last_copy: Option<PathBuf>,
    /// Folders offered in the quick-pick menu: (what it is, folder).
    picks: Vec<(&'static str, PathBuf)>,
    /// Scroll the copy section into view on the next frame.
    focus_copy: bool,
    /// The search the list was last filtered with, the mod count then, and the hits.
    shown: Option<(String, usize, Vec<usize>)>,
}

/// The staging area(s), your mods folders and the folders you used last, without
/// repeats, for the quick-pick menu.
pub(crate) fn quick_picks(cfg: &Config) -> Vec<(&'static str, PathBuf)> {
    let steam_staging = platform::home()
        .map(|h| modio::detect_staging_dirs(&h))
        .unwrap_or_default();
    let mut out: Vec<(&'static str, PathBuf)> = Vec::new();
    let all = cfg
        .staging_area()
        .map(|d| ("staging area", d))
        .into_iter()
        .chain(
            steam_staging
                .into_iter()
                .map(|d| ("Steam's staging area", d)),
        )
        .chain(cfg.mods_dirs.iter().cloned().map(|d| ("mods folder", d)))
        .chain(cfg.port_dir.iter().cloned().map(|d| ("used last", d)))
        .chain(cfg.export_dir.iter().cloned().map(|d| ("export folder", d)));
    for (what, d) in all {
        let protected = cfg.protected_dirs().iter().any(|p| d.starts_with(p));
        if !protected && !out.iter().any(|(_, o)| *o == d) {
            out.push((what, d));
        }
    }
    out
}

impl HubWindow {
    pub fn new(cfg: &Config) -> Self {
        let mut w = HubWindow {
            mods: Vec::new(),
            search: String::new(),
            selected: None,
            // Only a folder you picked yourself before; never a guess.
            dest: cfg
                .port_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            new_id: String::new(),
            meant_for: None,
            plan: None,
            job: None,
            shown: None,
            message: None,
            last_copy: None,
            picks: quick_picks(cfg),
            focus_copy: false,
        };
        w.rescan(cfg);
        if !w.mods.is_empty() {
            w.select(0);
        }
        w
    }

    /// Open on the Mod Hub mod in this folder, if it is one.
    pub fn for_mod(cfg: &Config, root: &Path) -> Self {
        let mut w = Self::new(cfg);
        if let Some(i) = w.mods.iter().position(|m| m.root == root) {
            w.select(i);
            w.focus_copy = true;
        }
        w
    }

    pub fn rescan(&mut self, cfg: &Config) {
        let picked = self.current().map(|m| m.root.clone());
        self.mods = cfg.hub_dirs.iter().flat_map(|d| modio::scan(d)).collect();
        self.shown = None;
        self.selected = picked.and_then(|r| self.mods.iter().position(|m| m.root == r));
        crashlog::action(format!("mod hub: {} mod(s) found", self.mods.len()));
    }

    fn current(&self) -> Option<&HubMod> {
        self.selected.and_then(|i| self.mods.get(i))
    }

    fn select(&mut self, i: usize) {
        self.selected = Some(i);
        self.new_id = modio::suggest_local_id(&self.mods[i].mod_id);
        self.plan = None;
        self.message = None;
    }

    fn replan(&mut self) {
        self.plan = self.current().map(|m| {
            modio::plan_port(
                m,
                &PortOptions {
                    dest_mods_dir: PathBuf::from(self.dest.trim()),
                    new_mod_id: self.new_id.clone(),
                },
            )
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, cfg: &Config) -> HubEvent {
        let mut open = true;
        let mut event = HubEvent::None;

        // A finished copy.
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(Ok((dest, source))) => {
                    self.job = None;
                    self.plan = None;
                    self.message = Some((true, format!("Copied to {}", dest.display())));
                    self.last_copy = Some(dest.clone());
                    event = HubEvent::Ported(dest, source);
                }
                Ok(Err(e)) => {
                    self.job = None;
                    self.message = Some((false, e));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.message = Some((false, "The copy stopped unexpectedly.".into()));
                }
            }
        }

        egui::Window::new("Mod Hub mods")
            .open(&mut open)
            .default_size([820.0, 540.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .show(ctx, |ui| {
                if cfg.hub_dirs.is_empty() {
                    if let Some(e) = self.no_folder(ui) {
                        event = e;
                    }
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label("Mod Hub folder:");
                    for d in &cfg.hub_dirs {
                        ui.monospace(d.display().to_string());
                    }
                    if theme::button(ui, "Rescan").clicked() {
                        self.rescan(cfg);
                    }
                });
                ui.weak("Read only: the game manages this folder. Repaints point at these mods; to change a mod itself, copy it to your mods folder.");
                ui.separator();
                egui::Panel::left("hub_list")
                    .resizable(true)
                    .default_size(300.0)
                    .show(ui, |ui| self.list(ui));
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some(e) = self.details(ui, cfg) {
                                event = e;
                            }
                        });
                });
            });
        if !open && self.job.is_none() {
            return HubEvent::Close;
        }
        event
    }

    fn no_folder(&mut self, ui: &mut egui::Ui) -> Option<HubEvent> {
        ui.label("No Mod Hub folder was found. TPF3 keeps Mod Hub downloads in one of these:");
        let home = platform::home().unwrap_or_default();
        for c in modio::candidate_dirs(&home) {
            ui.monospace(c.display().to_string());
        }
        ui.add_space(6.0);
        ui.label("Subscribe to a mod in the game's Mod Hub first, or pick the folder yourself (the one holding numbered folders, one per mod).");
        if theme::button(ui, "Choose folder…").clicked() {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                return Some(HubEvent::SetHubDir(d));
            }
        }
        None
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search mods and vehicles")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        if self.mods.is_empty() {
            ui.weak("No mods in the Mod Hub folder yet.");
            return;
        }
        let mut clicked = None;
        // Which mods match the search, worked out when the search changes.
        if self
            .shown
            .as_ref()
            .is_none_or(|(q, n, _)| *q != self.search || *n != self.mods.len())
        {
            let hits = self
                .mods
                .iter()
                .enumerate()
                .filter(|(_, m)| {
                    let hay = format!("{} {} {}", m.title(), m.mod_id, m.vehicles.join(" "));
                    fuzzy_score(&self.search, &hay).is_some()
                })
                .map(|(i, _)| i)
                .collect();
            self.shown = Some((self.search.clone(), self.mods.len(), hits));
        }
        let shown = &self.shown.as_ref().unwrap().2;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                crate::theme::visible_rows(ui, "hub", shown.len(), |ui, k| {
                    let i = shown[k];
                    let m = &self.mods[i];
                    let text = format!(
                        "{}\n{} · {} vehicle(s)",
                        m.title(),
                        m.mod_id,
                        m.vehicles.len()
                    );
                    if ui
                        .add(egui::Button::selectable(self.selected == Some(i), text))
                        .clicked()
                    {
                        clicked = Some(i);
                    }
                });
            });
        if let Some(i) = clicked {
            self.select(i);
        }
    }

    fn details(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Option<HubEvent> {
        let Some(m) = self.current().cloned() else {
            ui.weak("Pick a mod on the left.");
            return None;
        };
        let mut event = None;
        ui.heading(m.title());
        egui::Grid::new("hub_info").num_columns(2).show(ui, |ui| {
            ui.label("Mod id");
            ui.monospace(&m.mod_id);
            ui.end_row();
            ui.label("mod.io id");
            ui.monospace(&m.modio_id);
            ui.end_row();
            ui.label("Folder");
            ui.horizontal(|ui| {
                ui.monospace(m.root.display().to_string());
                if theme::small_button(ui, "Show").clicked() {
                    platform::open(&m.root);
                }
            });
            ui.end_row();
        });

        ui.add_space(8.0);
        ui.label(RichText::new("Vehicles").strong());
        if m.vehicles.is_empty() {
            ui.weak("This mod has no vehicle models.");
        }
        for v in &m.vehicles {
            ui.horizontal(|ui| {
                if theme::small_button(ui, "Open").clicked() {
                    event = Some(HubEvent::OpenModel(m.root.join("content").join(v)));
                }
                if theme::small_button(ui, "Repaint…")
                    .on_hover_text("Start the Livery Wizard on this vehicle. The repaint mod depends on this one; nothing is copied.")
                    .clicked()
                {
                    event = Some(HubEvent::Repaint(format!("{}::/{v}", m.mod_id)));
                }
                ui.monospace(v);
            });
        }

        ui.add_space(10.0);
        ui.separator();
        let heading = ui.label(RichText::new("Copy to a folder of your choice").strong());
        if std::mem::take(&mut self.focus_copy) {
            heading.scroll_to_me(Some(egui::Align::TOP));
        }
        ui.weak("Makes an editable copy of the whole mod. The Mod Hub original stays as it is.");
        let mut changed = false;
        egui::Grid::new("hub_port").num_columns(2).show(ui, |ui| {
            ui.label("Put the copy in");
            ui.horizontal(|ui| {
                if self.dest.is_empty() {
                    ui.colored_label(Color32::from_rgb(230, 170, 60), "no folder chosen yet");
                } else {
                    ui.monospace(&self.dest);
                }
                if theme::button(ui, "Choose folder…").clicked() {
                    let mut dlg = rfd::FileDialog::new().set_title("Where should the copy go?");
                    if !self.dest.is_empty() {
                        dlg = dlg.set_directory(self.dest.trim());
                    }
                    if let Some(d) = dlg.pick_folder() {
                        self.dest = d.display().to_string();
                        changed = true;
                    }
                }
                if !self.picks.is_empty() {
                    let options: Vec<String> = (self.picks.iter())
                        .map(|(what, d)| format!("{}  ({what})", d.display()))
                        .collect();
                    let here =
                        (self.picks.iter()).position(|(_, d)| self.dest == d.display().to_string());
                    if let Some(i) = theme::pick_list(ui, "Quick picks…", &options, here) {
                        self.dest = self.picks[i].1.display().to_string();
                        changed = true;
                    }
                }
            });
            ui.end_row();
            ui.label("New mod id");
            ui.horizontal(|ui| {
                changed |= ui.text_edit_singleline(&mut self.new_id).changed();
                if theme::small_button(ui, "Keep original")
                    .on_hover_text(
                        "The copy replaces the Mod Hub mod in game; turn the Mod Hub one off.",
                    )
                    .clicked()
                {
                    self.new_id = m.mod_id.clone();
                    changed = true;
                }
            });
            ui.end_row();
            ui.label("Meant for").on_hover_text(MEANT_FOR);
            let now = self.meant_for.unwrap_or(cfg.meant_for_new);
            if let Some(a) = meant_for_box(ui, 200.0, now) {
                self.meant_for = Some(a);
            }
            ui.end_row();
        });
        if self.dest.trim().is_empty() {
            self.plan = None;
            ui.label("Choose a folder to see exactly where the copy will go. TPF3 only loads mods from its mods folder, e.g. …/Steam/userdata/<account>/3493540/local/mods.");
        } else if changed || self.plan.is_none() {
            self.replan();
        }
        match &self.plan {
            Some(Ok(p)) => {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} file(s), {}. The copy will be:",
                        p.files,
                        modio::human_size(p.bytes),
                    ));
                    ui.monospace(RichText::new(p.dest.display().to_string()).strong());
                });
                for n in &p.notes {
                    ui.label(format!("• {n}"));
                }
            }
            Some(Err(e)) => {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            None => {}
        }
        let ready = matches!(self.plan, Some(Ok(_))) && self.job.is_none();
        ui.horizontal(|ui| {
            if theme::button_ex(ui, "Copy", theme::Kind::Primary, ready).clicked() {
                if let Some(Ok(plan)) = self.plan.clone() {
                    crashlog::action(format!(
                        "mod hub: copy {} -> {}",
                        plan.source.display(),
                        plan.dest.display()
                    ));
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let source = plan.source.clone();
                        let _ = tx.send(modio::port(&plan).map(|d| (d, source)));
                    });
                    self.job = Some(rx);
                    self.message = None;
                }
            }
            if self.job.is_some() {
                ui.spinner();
                ui.label("Copying…");
            }
        });
        if let Some((ok, msg)) = &self.message {
            let c = if *ok {
                Color32::LIGHT_GREEN
            } else {
                Color32::LIGHT_RED
            };
            ui.horizontal(|ui| {
                ui.colored_label(c, msg);
                if let Some(p) = self.last_copy.as_ref().filter(|_| *ok) {
                    if theme::small_button(ui, "Show in file manager").clicked() {
                        platform::open(p);
                    }
                }
            });
        }
        event
    }
}
