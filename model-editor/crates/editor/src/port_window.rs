//! The Port a mod window: turns the vehicles of a TPF1 or TPF2 mod into a TPF3
//! mod in the staging area. The conversion itself is in [`tpf3_formats::port`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, RichText};
use tpf3_formats::modio::human_size;
use tpf3_formats::modjson::MAX_NAME_LEN;
use tpf3_formats::names::is_valid_mod_id;
use tpf3_formats::port::look::{key, OldMod, SoundPlan};
use tpf3_formats::port::sounds::{Installed, OLD_SETS};
use tpf3_formats::port::{self, Fix, Options, Report};
use tpf3_formats::publish::Audience;

use crate::commands::Cmd;
use crate::config::Config;
use crate::theme;
use crate::tool_icons::{form_row, meant_for_row};

pub enum PortEvent {
    None,
    Close,
    /// A mod was written: open this file of it.
    Ported(PathBuf),
    /// Open this file, then this tool on it.
    Fix(PathBuf, Cmd),
}

/// Work in the background, how far it is, and a way to stop it.
struct Job<T> {
    result: Receiver<Result<T, String>>,
    /// The bits of an `f32` from 0 to 1.
    done: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    fn start(
        ctx: &egui::Context,
        work: impl FnOnce(&(dyn Fn(f32) + Sync), &AtomicBool) -> Result<T, String> + Send + 'static,
    ) -> Job<T> {
        let (tx, result) = mpsc::channel();
        let done = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (d, s, ctx) = (done.clone(), stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let made = work(&|f| d.store(f.to_bits(), Ordering::Relaxed), &s);
            let _ = tx.send(made);
            ctx.request_repaint();
        });
        Job { result, done, stop }
    }

    fn poll(&self, ctx: &egui::Context) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
                None
            }
            Err(TryRecvError::Disconnected) => Some(Err(
                "It stopped unexpectedly. The crash log says why.".into(),
            )),
        }
    }

    fn bar(&self, ui: &mut egui::Ui, text: &str) {
        let done = f32::from_bits(self.done.load(Ordering::Relaxed));
        ui.add(egui::ProgressBar::new(done).text(text));
    }
}

#[derive(Default)]
pub struct PortWindow {
    reading: Option<Job<(OldMod, Installed)>>,
    old: Option<Arc<OldMod>>,
    /// Keys of the ticked vehicles.
    picked: BTreeSet<String>,
    options: Option<Options>,
    porting: Option<Job<Report>>,
    report: Option<Report>,
    error: Option<String>,
    pub meant_for: Option<Audience>,
}

impl PortWindow {
    /// Read the old mod in this folder or ZIP.
    pub fn read(&mut self, ctx: &egui::Context, from: &Path, cfg: &Config) {
        if self.porting.is_some() {
            return;
        }
        crashlog::action(format!("port a mod: read {}", from.display()));
        *self = PortWindow::default();
        let from = from.to_path_buf();
        let game = cfg.game_dir.clone();
        self.reading = Some(Job::start(ctx, move |progress, _| {
            let sounds = game.map(|g| Installed::find(&g)).unwrap_or_default();
            Ok((OldMod::read(&from, progress)?, sounds))
        }));
    }

    fn poll(&mut self, ctx: &egui::Context, cfg: &Config) -> PortEvent {
        if let Some(r) = self.reading.as_ref().and_then(|j| j.poll(ctx)) {
            self.reading = None;
            match r {
                Ok((m, sounds)) => self.take(m, sounds, cfg),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(r) = self.porting.as_ref().and_then(|j| j.poll(ctx)) {
            self.porting = None;
            match r {
                Ok(r) => {
                    let first = r.first.clone();
                    self.report = Some(r);
                    if let Some(f) = first {
                        return PortEvent::Ported(f);
                    }
                }
                Err(e) => self.error = Some(e),
            }
        }
        PortEvent::None
    }

    fn take(&mut self, m: OldMod, sounds: Installed, cfg: &Config) {
        let mut o = Options::for_mod(&m);
        o.installed = sounds;
        // An id whose folder is still free.
        if let Some(dir) = cfg.staging_area() {
            let first = o.mod_id.clone();
            for n in 2..100 {
                if !dir.join(o.folder()).exists() {
                    break;
                }
                o.mod_id = format!("{first}_{n}");
            }
        }
        self.picked = m
            .vehicles
            .iter()
            .filter(|v| !v.heading)
            .map(|v| key(&v.file))
            .collect();
        self.options = Some(o);
        self.old = Some(Arc::new(m));
    }

    pub fn show(&mut self, ctx: &egui::Context, cfg: &Config) -> PortEvent {
        let mut event = self.poll(ctx, cfg);
        let mut open = true;
        let screen = ctx.content_rect();
        let w = egui::Window::new("Port a mod")
            .open(&mut open)
            .collapsible(false);
        // The report leaves the 3D view free, to look at what came out.
        let w = if self.report.is_some() {
            w.id(egui::Id::unique("port_report"))
                .default_size([460.0, 480.0])
                .pivot(egui::Align2::LEFT_BOTTOM)
                .default_pos(screen.left_bottom() + egui::vec2(12.0, -40.0))
        } else {
            w.default_size([900.0, 580.0])
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(screen.center())
        };
        w.show(ctx, |ui| {
            let e = if self.report.is_some() {
                self.report(ui)
            } else {
                self.choices(ui, cfg)
            };
            if let Some(e) = e {
                event = e;
            }
        });
        if !open && self.porting.is_none() && matches!(event, PortEvent::None) {
            return PortEvent::Close;
        }
        event
    }

    fn choices(&mut self, ui: &mut egui::Ui, cfg: &Config) -> Option<PortEvent> {
        let c = theme::p();
        ui.horizontal(|ui| {
            let ready = self.porting.is_none();
            if theme::button_ex(ui, "Folder…", theme::Kind::Normal, ready)
                .on_hover_text("The folder of the old mod: the one with res in it")
                .clicked()
            {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.read(ui.ctx(), &d, cfg);
                }
            }
            if theme::button_ex(ui, "ZIP…", theme::Kind::Normal, ready).clicked() {
                let dialog = rfd::FileDialog::new().add_filter("ZIP archive", &["zip", "ZIP"]);
                if let Some(f) = dialog.pick_file() {
                    self.read(ui.ctx(), &f, cfg);
                }
            }
            match &self.old {
                Some(m) => {
                    let from = m.source.picked.display().to_string();
                    let text = format!("{} mod: {}", m.game.name(), m.name);
                    ui.add(egui::Label::new(RichText::new(text).strong()).truncate())
                        .on_hover_text(from);
                }
                None => {
                    ui.label("Choose a mod for TPF1 or TPF2. It is only read, never changed.");
                }
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(c.err, e);
        }
        if let Some(j) = &self.reading {
            j.bar(ui, "Reading the mod");
        }
        let Some(m) = self.old.clone() else {
            if self.reading.is_none() {
                ui.add_space(6.0);
                ui.label("Trains, trams, buses, trucks, planes and ships become a new TPF3 mod in your staging area. Buildings, private cars and scripts stay behind.");
                ui.weak("Steam keeps the TPF2 mods you subscribed to in steamapps/workshop/content/1066780.");
            }
            return None;
        };
        ui.separator();
        egui::Panel::left("port_vehicles")
            .resizable(true)
            .default_size(430.0)
            .show(ui, |ui| self.vehicles(ui, &m));
        egui::CentralPanel::default().show(ui, |ui| self.settings(ui, &m, cfg));
        None
    }

    fn vehicles(&mut self, ui: &mut egui::Ui, m: &OldMod) {
        let list: Vec<_> = m.vehicles.iter().filter(|v| !v.heading).collect();
        let on = list
            .iter()
            .filter(|v| self.picked.contains(&key(&v.file)))
            .count();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{on} of {} vehicles", list.len())).strong());
            if theme::small_button(ui, "All").clicked() {
                self.picked = list.iter().map(|v| key(&v.file)).collect();
            }
            if theme::small_button(ui, "None").clicked() {
                self.picked.clear();
            }
        });
        egui::Panel::bottom("port_left_out")
            .show_separator_line(false)
            .show(ui, |ui| {
                let sets = m
                    .sets
                    .iter()
                    .filter(|s| s.parts.iter().all(|p| self.picked.contains(p)))
                    .count();
                if !m.sets.is_empty() {
                    ui.label(format!("Train sets: {sets} of {}", m.sets.len()))
                        .on_hover_text("A train set comes along when all its vehicles do");
                }
                if !m.others.is_empty() {
                    let others: Vec<String> =
                        m.others.iter().map(|(w, n)| format!("{w} ({n})")).collect();
                    ui.weak(format!("Not ported: {}", others.join(", ")));
                }
                if !m.problems.is_empty() {
                    let all: Vec<String> = m
                        .problems
                        .iter()
                        .map(|(f, e)| format!("{f}: {e}"))
                        .collect();
                    ui.colored_label(
                        theme::p().warn,
                        format!("Files that couldn't be read: {}", all.len()),
                    )
                    .on_hover_text(all.join("\n"));
                }
            });
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::visible_rows(ui, "port", list.len(), |ui, i| {
                    let v = list[i];
                    let k = key(&v.file);
                    let mut on = self.picked.contains(&k);
                    let years = match v.years {
                        (0, 0) => String::new(),
                        (a, 0) => format!(", from {a}"),
                        (a, b) => format!(", {a} to {b}"),
                    };
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut on, &v.name)
                            .on_hover_text(&v.file)
                            .changed()
                        {
                            if on {
                                self.picked.insert(k);
                            } else {
                                self.picked.remove(&k);
                            }
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{}{years}", v.kind()))
                                    .color(theme::p().muted),
                            )
                            .truncate(),
                        );
                    });
                });
            });
    }

    fn settings(&mut self, ui: &mut egui::Ui, m: &Arc<OldMod>, cfg: &Config) {
        let c = theme::p();
        let Some(o) = self.options.as_mut() else {
            return;
        };
        let staging = cfg.staging_area();
        let to = staging.as_ref().map(|d| d.join(o.folder()));
        let mut wrong = None;
        if o.name.trim().is_empty() {
            wrong = Some("The new mod needs a name.".to_string());
        } else if !is_valid_mod_id(&o.mod_id) {
            wrong = Some("The mod id may only have a-z, 0-9 and _ in it.".to_string());
        } else if o.mod_id.len() > 40 {
            wrong = Some("The mod id is too long: it's part of every path.".to_string());
        } else if to.as_ref().is_some_and(|t| t.exists()) {
            wrong = Some("There's a mod with this id in your staging area already.".to_string());
        } else if to.is_none() {
            wrong = Some("Set your staging area in Settings first.".to_string());
        }
        let mut go = false;
        egui::Panel::bottom("port_go")
            .show_separator_line(false)
            .show(ui, |ui| {
                if let Some(j) = &self.porting {
                    let text = if j.stop.load(Ordering::Relaxed) {
                        "Stopping"
                    } else {
                        "Converting"
                    };
                    j.bar(ui, text);
                    if theme::small_button(ui, "Stop").clicked() {
                        j.stop.store(true, Ordering::Relaxed);
                    }
                    return;
                }
                if let Some(w) = &wrong {
                    ui.colored_label(c.warn, w);
                }
                let n = self.picked.len();
                let text = match n {
                    0 => "Tick a vehicle".to_string(),
                    1 => "Port 1 vehicle".to_string(),
                    n => format!("Port {n} vehicles"),
                };
                go = theme::wide_primary(ui, text, n > 0 && wrong.is_none()).clicked();
            });
        ui.add_enabled_ui(self.porting.is_none(), |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    form_row(ui, "Name", "What the game calls the new mod", |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut o.name)
                                .char_limit(MAX_NAME_LEN)
                                .desired_width(f32::INFINITY),
                        );
                    });
                    form_row(
                        ui,
                        "Mod id",
                        "The name of its folder, and part of every path in it",
                        |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut o.mod_id)
                                    .desired_width(f32::INFINITY),
                            );
                        },
                    );
                    meant_for_row(ui, &mut self.meant_for, cfg.meant_for_new);
                    if let Some(t) = &to {
                        let text = t.display().to_string();
                        ui.add(
                            egui::Label::new(RichText::new(&text).color(c.muted)).truncate(),
                        )
                        .on_hover_text(text);
                    }

                    ui.add_space(8.0);
                    ui.label(RichText::new("Clean up").strong());
                    ui.weak("Files that nothing ticked needs are always left out.");
                    ui.checkbox(&mut o.merge_same, "Keep one copy of identical files");
                    ui.checkbox(&mut o.game_dirt, "Use the game's own dirt and rust textures")
                        .on_hover_text("Many mods carry copies of them");
                    ui.checkbox(&mut o.flip_gloss, "Invert the gloss of surfaces")
                        .on_hover_text("Try this if metal and paint come out dull where they were shiny in the old game, or the other way round");

                    let used: Vec<_> = m
                        .sounds
                        .iter()
                        .filter(|u| u.vehicles.iter().any(|v| self.picked.contains(v)))
                        .collect();
                    if !used.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Sounds").strong());
                    }
                    let sets = o.installed.choices();
                    for u in used {
                        let k = u.name.to_lowercase();
                        let called = |n: &str| {
                            let label = OLD_SETS
                                .iter()
                                .find(|s| s.name == n)
                                .map_or(n.replace('_', " "), |s| s.label.to_string());
                            format!("Game: {label}")
                        };
                        let stand_in = o.installed.stand_in(u);
                        let other = stand_in.as_deref().map_or("None".to_string(), called);
                        let (usual, why) = match &u.plan {
                            SoundPlan::Own => ("Its own, converted".to_string(), None),
                            _ if stand_in.is_none() => (
                                other,
                                Some(if o.installed.is_empty() {
                                    "It isn't known what TPF3 calls this sound set. Set the game folder in Settings to choose from all of the game's sounds".to_string()
                                } else {
                                    "The game doesn't have this sound set. Choose another".to_string()
                                }),
                            ),
                            SoundPlan::Game => (other, None),
                            SoundPlan::Unreadable(e) => {
                                (other, Some(format!("Its own can't be converted: {e}")))
                            }
                            SoundPlan::Missing => {
                                (other, Some("The mod doesn't have this sound set".to_string()))
                            }
                        };
                        ui.label(&u.name).on_hover_text(format!(
                            "The old name of the sound set. Vehicles with it: {}",
                            u.vehicles.len()
                        ));
                        let own = matches!(u.plan, SoundPlan::Own);
                        let mut names: Vec<String> = Vec::new();
                        if own {
                            names.push(usual.clone());
                        }
                        names.extend(sets.iter().map(|(n, _)| called(n)));
                        let now = o.sounds.get(&k).map_or(usual, |s| called(s));
                        let at = names.iter().position(|n| *n == now);
                        let width = ui.available_width().min(260.0);
                        if let Some(i) = theme::dropdown(ui, ("sound", &k), width, &names, at, "None")
                        {
                            match i.checked_sub(usize::from(own)) {
                                Some(g) => o.sounds.insert(k, sets[g].0.clone()),
                                None => o.sounds.remove(&k),
                            };
                        }
                        if let Some(w) = why.filter(|_| !o.sounds.contains_key(&u.name.to_lowercase())) {
                            ui.colored_label(c.warn, w);
                        }
                    }

                    ui.add_space(8.0);
                    let by: Vec<&str> = m.authors.iter().map(|a| a.0.as_str()).collect();
                    if by.is_empty() {
                        ui.label("The mod doesn't say who made it.");
                    } else {
                        ui.label(format!(
                            "Made by {}. The new mod credits the same creators.",
                            by.join(", ")
                        ));
                    }
                    ui.label("Ask them before you share a port of someone else's mod.");
                });
        });
        if let (true, Some(dir), Some(o)) = (go, staging, self.options.clone()) {
            crashlog::action(format!(
                "port a mod: {} vehicles into {}",
                self.picked.len(),
                dir.join(o.folder()).display()
            ));
            self.error = None;
            let (m, picked) = (m.clone(), self.picked.clone());
            self.porting = Some(Job::start(ui.ctx(), move |progress, stop| {
                port::port(&m, &picked, &o, &dir, progress, stop)
            }));
        }
    }

    fn report(&mut self, ui: &mut egui::Ui) -> Option<PortEvent> {
        let c = theme::p();
        let r = self.report.as_ref()?;
        let mut event = None;
        let mut again = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(plural(r.vehicles, "vehicle") + " ported").strong());
            if theme::small_button(ui, "Show")
                .on_hover_text("Open the new mod in the file manager")
                .clicked()
            {
                platform::open(&r.root);
            }
            again = theme::small_button(ui, "Port another…").clicked();
        });
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for t in done_lines(r, self.old.as_deref()) {
                    ui.label(t);
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Still to do").strong());
                ui.label("Try it in the game. What came out has only been checked by this editor.");
                for t in &r.todo {
                    ui.separator();
                    ui.colored_label(c.warn, format!("{}.", t.what));
                    let few: Vec<&str> = t.about.iter().take(4).map(String::as_str).collect();
                    let more = t.about.len().saturating_sub(few.len());
                    let mut text = few.join("\n");
                    if more > 0 {
                        text += &format!("\nand {more} more");
                    }
                    ui.label(RichText::new(text).color(c.muted))
                        .on_hover_text(t.about.join("\n"));
                    let tool = tool_for(t.fix);
                    if let Some(first) = &r.first {
                        let name = tool.label().trim_end_matches('…');
                        if theme::small_button(ui, name)
                            .on_hover_text(tool.about())
                            .clicked()
                        {
                            event = Some(PortEvent::Fix(first.clone(), tool));
                        }
                    }
                }
            });
        if again {
            *self = PortWindow::default();
        }
        event
    }
}

impl Drop for PortWindow {
    fn drop(&mut self) {
        if let Some(j) = &self.porting {
            j.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn plural(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

/// What was done, a line each.
fn done_lines(r: &Report, old: Option<&OldMod>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(s) = old.map(|m| &m.source) {
        out.push(format!(
            "{} ({}) from {} ({}).",
            plural(r.files, "file"),
            human_size(r.bytes),
            s.len(),
            human_size(s.bytes())
        ));
    }
    for (n, one, many) in [
        (r.sets, "train set came along", "train sets came along"),
        (
            r.sound_sets,
            "sound set was converted",
            "sound sets were converted",
        ),
        (
            r.lamps,
            "lamp switches with the direction",
            "lamps switch with the direction",
        ),
        (r.smoke, "vehicle has smoke", "vehicles have smoke"),
        (
            r.merged,
            "copy of an identical file was left out",
            "copies of identical files were left out",
        ),
        (
            r.unused,
            "file that nothing needed was left out",
            "files that nothing needed were left out",
        ),
        (
            r.pictures[0],
            "TGA texture became DDS",
            "TGA textures became DDS",
        ),
        (
            r.pictures[1],
            "texture was compressed anew, in a format TPF3 takes",
            "textures were compressed anew, in a format TPF3 takes",
        ),
        (
            r.pictures[2],
            "texture was resized to a power of two",
            "textures were resized to powers of two",
        ),
        (
            r.pictures[3],
            "texture got the smaller sizes it lacked",
            "textures got the smaller sizes they lacked",
        ),
        (
            r.made_solid,
            "see-through material had nothing to see through, and is solid now",
            "see-through materials had nothing to see through, and are solid now",
        ),
    ] {
        if n > 0 {
            out.push(format!("{n} {}.", if n == 1 { one } else { many }));
        }
    }
    if r.game_dirt {
        out.push("The game's own dirt and rust textures are used.".into());
    }
    out
}

fn tool_for(fix: Fix) -> Cmd {
    match fix {
        Fix::Parts | Fix::Lights => Cmd::Parts,
        Fix::Sounds => Cmd::SoundSets,
        Fix::Materials => Cmd::Materials,
        Fix::Loads | Fix::Details => Cmd::ModelDetails,
        Fix::Icons => Cmd::MakeIcons,
    }
}
