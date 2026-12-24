//! The Staging areas window: your staging area beside the one the game reads. Lists
//! the mods in either, says which copy is newer, and brings them in line one mod at
//! a time (file by file if wanted) or all at once.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, vec2, RichText};
use tpf3_formats::modio::human_size;
use tpf3_formats::sync::{self, Act, Done, How, Pair, Preset, State};

use crate::config::{self, Config};
use crate::theme;

pub enum StagingEvent {
    None,
    Close,
    /// Use this folder as your staging area, or as the game's.
    SetMine(PathBuf),
    SetGame(PathBuf),
    /// Open this mod folder.
    Open(PathBuf),
    /// Files changed in these mod folders.
    Changed(Vec<PathBuf>, String),
}

type Compared = Result<Vec<Pair>, String>;
type Applied = Result<Done, String>;

pub struct StagingWindow {
    mine: Option<PathBuf>,
    game: Option<PathBuf>,
    /// Steam's staging areas, when there are several to choose from.
    choices: Vec<PathBuf>,
    /// The comparison running in the background.
    comparing: Option<Receiver<Compared>>,
    /// Something changed while it ran: do it again.
    again: bool,
    found: Compared,
    /// The chosen mod's folder in your staging area (which may not exist).
    selected: Option<PathBuf>,
    /// The way the whole mod goes, or None once a file was set by hand.
    preset: Option<Preset>,
    remove: bool,
    /// What to do with each of the chosen mod's files.
    acts: Vec<Act>,
    /// The copying running in the background, and the mod folders it changes.
    job: Option<(Receiver<Applied>, Vec<PathBuf>)>,
    message: Option<Applied>,
    had_focus: bool,
}

impl StagingWindow {
    /// `at` is a mod folder in either staging area to show first.
    pub fn new(cfg: &Config, at: Option<&Path>) -> Self {
        let mut w = StagingWindow {
            mine: None,
            game: None,
            choices: Vec::new(),
            comparing: None,
            again: false,
            found: Ok(Vec::new()),
            selected: at.map(Path::to_path_buf),
            preset: Some(Preset::Newest),
            remove: false,
            acts: Vec::new(),
            job: None,
            message: None,
            had_focus: true,
        };
        w.refresh(cfg);
        w
    }

    /// Show this mod.
    pub fn show_mod(&mut self, root: &Path) {
        self.message = None;
        self.select(root.to_path_buf());
        // It may be newer than the last comparison.
        self.compare();
    }

    /// The folders or the mods in them may have changed.
    pub fn refresh(&mut self, cfg: &Config) {
        let folders = (cfg.staging_area(), cfg.game_staging_area());
        if folders != (self.mine.clone(), self.game.clone()) {
            (self.mine, self.game) = folders;
            self.found = Ok(Vec::new());
        }
        self.choices = cfg.game_staging_choices();
        self.compare();
    }

    fn compare(&mut self) {
        if self.comparing.is_some() || self.job.is_some() {
            self.again = true;
            return;
        }
        let (Some(mine), Some(game)) = (self.mine.clone(), self.game.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(sync::compare(&mine, &game));
        });
        self.comparing = Some(rx);
    }

    fn pairs(&self) -> &[Pair] {
        self.found.as_deref().unwrap_or_default()
    }

    fn current(&self) -> Option<&Pair> {
        let at = self.selected.as_ref()?;
        self.pairs().iter().find(|p| p.mine == *at || p.game == *at)
    }

    fn select(&mut self, root: PathBuf) {
        self.selected = Some(root);
        self.preset = Some(Preset::Newest);
        self.remove = false;
        self.replan();
    }

    fn replan(&mut self) {
        let preset = self.preset.unwrap_or(Preset::Newest);
        self.acts = self
            .current()
            .map(|p| p.plan(preset, self.remove))
            .unwrap_or_default();
    }

    fn compared(&mut self, found: Compared) {
        let before = self.current().cloned();
        self.found = found;
        if self.current().is_none() {
            // The first that needs something, else the first.
            let pairs = self.pairs();
            let pick = pairs
                .iter()
                .filter(|p| p.state() < State::OnlyMine)
                .chain(pairs)
                .next()
                .map(|p| p.mine.clone());
            self.selected = pick;
        }
        // Files set by hand stay as they were unless the files are different now.
        if self.current() != before.as_ref() {
            self.preset = Some(self.preset.unwrap_or(Preset::Newest));
            self.replan();
        }
    }

    /// Everything in both staging areas that has a newer side.
    fn all_newest(&self) -> Vec<(Pair, Vec<Act>)> {
        self.pairs()
            .iter()
            .filter(|p| p.state() < State::Unclear && !p.other_mod)
            .map(|p| (p.clone(), p.plan(Preset::Newest, false)))
            .collect()
    }

    fn start(&mut self, jobs: Vec<(Pair, Vec<Act>)>, cfg: &Config) {
        let roots = jobs
            .iter()
            .flat_map(|(p, _)| [p.mine.clone(), p.game.clone()])
            .collect();
        for (p, acts) in &jobs {
            crashlog::action(format!(
                "staging areas: {} <-> {}, {} files",
                p.mine.display(),
                p.game.display(),
                acts.iter().filter(|a| **a != Act::Leave).count()
            ));
        }
        let protected = cfg.protected_dirs();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(sync::apply(&jobs, &config::backup_dir(), &protected));
        });
        self.job = Some((rx, roots));
        self.message = None;
    }

    /// Take in what the background threads have finished.
    fn poll(&mut self, ctx: &egui::Context) -> StagingEvent {
        let soon = std::time::Duration::from_millis(60);
        if let Some(rx) = &self.comparing {
            let found = match rx.try_recv() {
                Ok(f) => Some(f),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("The comparison stopped unexpectedly.".into()))
                }
            };
            match found {
                Some(f) => {
                    self.comparing = None;
                    self.compared(f);
                }
                None => ctx.request_repaint_after(soon),
            }
        }
        let mut event = StagingEvent::None;
        if let Some((rx, roots)) = &self.job {
            let done = match rx.try_recv() {
                Ok(d) => Some(d),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("The copying stopped unexpectedly.".into()))
                }
            };
            match done {
                Some(d) => {
                    let text = match &d {
                        Ok(d) => done_text(d),
                        Err(e) => e.clone(),
                    };
                    event = StagingEvent::Changed(roots.clone(), text);
                    self.job = None;
                    self.message = Some(d);
                    self.again = true;
                }
                None => ctx.request_repaint_after(soon),
            }
        }
        // Back from the art app or the file manager: look again.
        let focus = ctx.input(|i| i.focused);
        self.again |= focus && !self.had_focus;
        self.had_focus = focus;
        if self.again && self.comparing.is_none() && self.job.is_none() {
            self.again = false;
            self.compare();
        }
        event
    }

    /// `unsaved` says what in the open mod isn't saved yet, if anything.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        cfg: &Config,
        unsaved: Option<&(PathBuf, &'static str)>,
    ) -> StagingEvent {
        let mut event = self.poll(ctx);
        let mut open = true;
        egui::Window::new("Staging areas")
            .open(&mut open)
            .default_size([900.0, 580.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .show(ctx, |ui| {
                if let Some(e) = self.folders(ui) {
                    event = e;
                }
                ui.separator();
                if self.mine.is_none() || self.game.is_none() {
                    ui.label("Both folders are needed to compare them. The game's is usually …/Steam/userdata/<account>/3493540/local/staging_area. In the game, Settings › Advanced › Open User Data Folder opens the folder it's in.");
                    return;
                }
                if let Err(e) = &self.found {
                    ui.colored_label(theme::p().err, e);
                    return;
                }
                egui::Panel::left("staging_mods")
                    .resizable(true)
                    .default_size(330.0)
                    .show(ui, |ui| self.list(ui, cfg));
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(e) = self.details(ui, cfg, unsaved) {
                        event = e;
                    }
                });
            });
        if !open && self.job.is_none() && matches!(event, StagingEvent::None) {
            return StagingEvent::Close;
        }
        event
    }

    fn folders(&mut self, ui: &mut egui::Ui) -> Option<StagingEvent> {
        let mut event = None;
        egui::Grid::new("staging_folders")
            .num_columns(3)
            .show(ui, |ui| {
                for (name, dir, mine) in [
                    ("Yours", &self.mine, true),
                    ("The game's", &self.game, false),
                ] {
                    let set = |d| match mine {
                        true => StagingEvent::SetMine(d),
                        false => StagingEvent::SetGame(d),
                    };
                    ui.label(RichText::new(name).strong());
                    ui.horizontal(|ui| {
                        if theme::small_button(ui, "Change…").clicked() {
                            let mut dlg = rfd::FileDialog::new();
                            if let Some(d) = dir {
                                dlg = dlg.set_directory(d);
                            }
                            if let Some(d) = dlg.pick_folder() {
                                event = Some(set(d));
                            }
                        }
                        if let Some(d) = dir {
                            if theme::small_button(ui, "Show")
                                .on_hover_text("Open it in the file manager")
                                .clicked()
                            {
                                platform::open(d);
                            }
                        }
                        if !mine && self.choices.len() > 1 {
                            let names: Vec<String> = self
                                .choices
                                .iter()
                                .map(|d| d.display().to_string())
                                .collect();
                            let now = self
                                .choices
                                .iter()
                                .position(|d| Some(d) == self.game.as_ref());
                            if let Some(i) = theme::pick_list(ui, "Steam accounts…", &names, now)
                            {
                                event = Some(set(self.choices[i].clone()));
                            }
                        }
                    });
                    match dir {
                        Some(d) => {
                            let text = d.display().to_string();
                            ui.add(egui::Label::new(RichText::new(&text).monospace()).truncate())
                                .on_hover_text(text)
                        }
                        None => ui.colored_label(theme::p().warn, "not set"),
                    };
                    ui.end_row();
                }
            });
        event
    }

    fn list(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        let all = self.all_newest();
        let idle = self.job.is_none();
        egui::Panel::bottom("staging_all")
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                let text = match all.len() {
                    0 => "Nothing to update".to_string(),
                    1 => "Update 1 mod".to_string(),
                    n => format!("Update all {n} mods"),
                };
                if theme::button_ex(ui, text, theme::Kind::Normal, idle && !all.is_empty())
                    .on_hover_text("For every mod that's in both: the newest version of each file goes to the other folder. Mods in only one of them are left alone. Replaced files are backed up.")
                    .clicked()
                {
                    self.start(all, cfg);
                }
            });
        if self.comparing.is_some() && self.pairs().is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Comparing…");
            });
            return;
        }
        if self.pairs().is_empty() {
            ui.weak("There are no mods in either folder.");
            return;
        }
        let at = self.current().map(|p| p.mine.clone());
        let mut order: Vec<&Pair> = self.pairs().iter().collect();
        order.sort_by_key(|p| p.state());
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::visible_rows(ui, "staging", order.len(), |ui, i| {
                    let p = order[i];
                    let here = at.as_ref() == Some(&p.mine);
                    if theme::noted_row(ui, &p.name, state_text(p.state()), here).clicked() {
                        clicked = Some(p.mine.clone());
                    }
                });
            });
        if let Some(m) = clicked {
            self.message = None;
            self.select(m);
        }
    }

    fn details(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &Config,
        unsaved: Option<&(PathBuf, &'static str)>,
    ) -> Option<StagingEvent> {
        let c = theme::p();
        let p = self.current()?.clone();
        let mut event = None;
        ui.horizontal(|ui| {
            ui.heading(&p.name);
            for (there, dir, text) in [
                (p.in_mine, &p.mine, "Open yours"),
                (p.in_game, &p.game, "Open the game's"),
            ] {
                if there && theme::small_button(ui, text).clicked() {
                    event = Some(StagingEvent::Open(dir.clone()));
                }
            }
        });
        ui.label(match p.state() {
            State::Same => format!("All {} files are the same in both.", p.same),
            State::OnlyMine => "The game doesn't have this mod yet.".into(),
            State::OnlyGame => "Only the game's staging area has this mod.".into(),
            _ if p.files.len() == 1 => format!("1 file differs, {} are the same.", p.same),
            _ => format!("{} files differ, {} are the same.", p.files.len(), p.same),
        });
        if p.other_mod {
            ui.colored_label(c.warn, "These are two different mods in folders of the same name: their mod ids differ. Rename one of the folders before copying.");
        }
        if let Some(id) = &p.modio_id {
            ui.label(RichText::new(format!("On mod.io as {id}. Raise the revision in mod.json before you upload an update.")).color(c.muted));
        }
        if let Some((root, what)) = unsaved {
            if *root == p.mine || *root == p.game {
                ui.colored_label(
                    c.warn,
                    format!(
                        "{what} has unsaved changes. Save them first, or they won't be copied."
                    ),
                );
            }
        }
        self.outcome(ui);
        if p.files.is_empty() {
            return event;
        }
        ui.add_space(6.0);

        const PRESETS: [(Preset, &str); 3] = [
            (Preset::Newest, "Newest of each file"),
            (Preset::ToGame, "Yours to the game's"),
            (Preset::ToMine, "The game's to yours"),
        ];
        if p.in_mine && p.in_game {
            let now = PRESETS.iter().position(|(x, _)| Some(*x) == self.preset);
            let names = PRESETS.map(|(_, n)| n);
            // Out of range (nothing lit) once a file was set by hand.
            if let Some(i) = theme::segments(ui, "way", &names, now.unwrap_or(names.len())) {
                self.preset = Some(PRESETS[i].0);
                self.remove = false;
                self.replan();
            }
            let extra = match self.preset {
                Some(Preset::ToGame) => {
                    Some((How::OnlyGame, "Remove files that yours doesn't have"))
                }
                Some(Preset::ToMine) => {
                    Some((How::OnlyMine, "Remove files that the game's doesn't have"))
                }
                _ => None,
            };
            if let Some((how, text)) = extra {
                if p.files
                    .iter()
                    .any(|f| f.how == how && f.rel != sync::MODIO_ID_FILE)
                {
                    ui.add_space(4.0);
                    if theme::switch(ui, &mut self.remove, text).changed() {
                        self.replan();
                    }
                }
            }
        }
        // Files going back in time.
        let older = p.files.iter().zip(&self.acts).filter(|(f, a)| {
            matches!(
                (f.how, a),
                (How::NewerGame, Act::ToGame) | (How::NewerMine, Act::ToMine)
            )
        });
        let older = older.count();
        if older > 0 {
            ui.colored_label(
                c.warn,
                format!("{older} newer file(s) will be replaced by older ones."),
            );
        }

        let count = |a: &[Act]| self.acts.iter().filter(|x| a.contains(x)).count();
        let to_game = count(&[Act::ToGame]);
        let to_mine = count(&[Act::ToMine]);
        let removed = count(&[Act::RemoveGame, Act::RemoveMine]);
        let parts = [
            (to_game, "to the game's"),
            (to_mine, "to yours"),
            (removed, "removed"),
        ];
        let parts: Vec<String> = parts
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        let ready = !parts.is_empty() && self.job.is_none() && !p.other_mod;
        egui::Panel::bottom("staging_go")
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                let text = if parts.is_empty() {
                    "Choose what to do with the files above".to_string()
                } else {
                    format!("Update: {}", parts.join(", "))
                };
                if theme::wide_primary(ui, text, ready).clicked() {
                    self.start(vec![(p.clone(), self.acts.clone())], cfg);
                }
            });
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::visible_rows(ui, "staging_files", p.files.len(), |ui, i| {
                    let (f, act) = (&p.files[i], self.acts[i]);
                    ui.horizontal(|ui| {
                        let options = f.choices();
                        let names: Vec<&str> = options.iter().map(|a| act_text(*a)).collect();
                        let now = options.iter().position(|a| *a == act);
                        if let Some(k) =
                            theme::dropdown(ui, ("act", &f.rel), 150.0, &names, now, "")
                        {
                            self.acts[i] = options[k];
                            self.preset = None;
                        }
                        // The file's name first: that's what tells them apart.
                        let (folder, name) = f.rel.rsplit_once('/').unwrap_or(("", &f.rel));
                        let left = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(vec2(100.0, 22.0), left, |ui| {
                            ui.set_min_width(100.0);
                            ui.label(RichText::new(how_text(f.how)).color(c.muted));
                        });
                        let mut text = egui::text::LayoutJob::default();
                        let font = egui::TextStyle::Monospace.resolve(ui.style());
                        for (t, gap, color) in [(name, 0.0, c.text), (folder, 10.0, c.muted)] {
                            let look = egui::TextFormat::simple(font.clone(), color);
                            text.append(t, gap, look);
                        }
                        ui.add(egui::Label::new(text).truncate())
                            .on_hover_text(format!(
                                "{}\nYours: {}\nThe game's: {}",
                                f.rel,
                                size_text(f.mine_len, f.how == How::OnlyGame),
                                size_text(f.game_len, f.how == How::OnlyMine),
                            ));
                    });
                });
            });
        event
    }

    /// The copying that's running, or how the last one went.
    fn outcome(&self, ui: &mut egui::Ui) {
        let c = theme::p();
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Copying…");
            });
        }
        match &self.message {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(c.err, e);
            }
            Some(Ok(d)) => {
                ui.horizontal(|ui| {
                    ui.colored_label(c.ok, done_text(d));
                    if let Some(b) = &d.backup {
                        if theme::small_button(ui, "Show the old files")
                            .on_hover_text("What was replaced or removed is kept here")
                            .clicked()
                        {
                            platform::open(b);
                        }
                    }
                });
            }
        }
    }
}

fn size_text(len: u64, missing: bool) -> String {
    if missing {
        "doesn't have it".into()
    } else {
        human_size(len)
    }
}

fn done_text(d: &Done) -> String {
    let parts = [
        (d.to_game, "copied to the game's staging area"),
        (d.to_mine, "copied to yours"),
        (d.removed, "removed"),
    ];
    let parts: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
    format!("Files: {}.", parts.join(", "))
}

fn state_text(s: State) -> &'static str {
    match s {
        State::BothChanged => "both changed",
        State::MineNewer => "yours is newer",
        State::GameNewer => "the game's is newer",
        State::Unclear => "different",
        State::OnlyMine => "only in yours",
        State::OnlyGame => "only in the game's",
        State::Same => "same",
    }
}

fn how_text(h: How) -> &'static str {
    match h {
        How::OnlyMine => "only in yours",
        How::OnlyGame => "only in game's",
        How::NewerMine => "yours newer",
        How::NewerGame => "game's newer",
        How::SameAge => "different",
    }
}

fn act_text(a: Act) -> &'static str {
    match a {
        Act::Leave => "Leave as is",
        Act::ToGame => "Copy to game's",
        Act::ToMine => "Copy to yours",
        Act::RemoveMine => "Remove from yours",
        Act::RemoveGame => "Remove from game's",
    }
}
