//! The egui side: a slim banner while an update is found, downloading or
//! ready, with what the update changes, and a small Updates window opened from the
//! Help menu.

use std::path::PathBuf;

use crate::{
    open_in_browser, relaunch_requested, request_relaunch, running_app, Release, State, Updater,
};

pub struct Updates {
    pub updater: Updater,
    app_name: &'static str,
    /// Short id used for the settings file, e.g. "model-editor".
    app_key: &'static str,
    auto: bool,
    window_open: bool,
    banner_hidden: bool,
    /// The launch check is quiet: its failures only show in the window.
    quiet: bool,
    restart_when_installed: bool,
    /// What the found version changes, and its page. Kept while it is downloaded.
    notes: Vec<changelog::Version>,
    page: Option<String>,
    /// The notes are rolled down from the banner.
    notes_open: bool,
}

impl Updates {
    /// Creates the updater and starts a quiet check in the background. When
    /// automatic updates are on (the default) and the app is a released build
    /// (an AppImage or a Windows .exe), a newer release is downloaded straight away and used from
    /// the next start. Set `TPF3_NO_UPDATE_CHECK=1` to skip the launch check.
    pub fn new(
        ctx: &egui::Context,
        app_name: &'static str,
        app_key: &'static str,
        file_prefix: &'static str,
        current: &'static str,
    ) -> Self {
        crate::clean_up();
        let tag_prefix: &'static str = Box::leak(format!("{app_key}-v").into_boxed_str());
        let mut u = Self {
            updater: Updater::new(tag_prefix, file_prefix, current),
            app_name,
            app_key,
            auto: !off_marker(app_key).is_some_and(|p| p.exists()),
            window_open: false,
            banner_hidden: false,
            quiet: true,
            restart_when_installed: false,
            notes: Vec::new(),
            page: None,
            notes_open: false,
        };
        if std::env::var_os("TPF3_NO_UPDATE_CHECK").is_none() {
            let ctx = ctx.clone();
            u.updater.check(move || ctx.request_repaint());
        }
        u
    }

    /// Help → "Check for updates…": opens the window and checks again.
    pub fn check_now(&mut self, ctx: &egui::Context) {
        self.window_open = true;
        self.quiet = false;
        if !matches!(
            self.updater.state,
            State::Downloading { .. } | State::Installed { .. }
        ) {
            let ctx = ctx.clone();
            self.updater.check(move || ctx.request_repaint());
        }
    }

    fn install(&mut self, ctx: &egui::Context, release: Release) {
        self.banner_hidden = false;
        self.quiet = false;
        let ctx = ctx.clone();
        self.updater.install(release, move || ctx.request_repaint());
    }

    fn restart(&mut self, ctx: &egui::Context) {
        request_relaunch(true);
        // Goes through the app's usual close path, so unsaved work still
        // gets its prompt. main() starts the new version once the window
        // has closed.
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn set_auto(&mut self, on: bool) {
        self.auto = on;
        if let Some(p) = off_marker(self.app_key) {
            if on {
                let _ = std::fs::remove_file(p);
            } else if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::fs::write(&p, "Automatic updates are off for this app.\n");
            }
        }
    }

    /// Moves a check or download along. Call every frame, also when something
    /// hides the banner, or updates wait until it has gone.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if self.updater.poll() {
            if let State::Available(r) = &self.updater.state {
                self.notes = r.notes.clone();
                self.page = Some(r.page.clone());
            }
            match self.updater.state.clone() {
                State::Available(r)
                    if self.auto && r.asset.is_some() && running_app().is_some() =>
                {
                    self.install(ctx, r);
                }
                State::Installed { .. } if self.restart_when_installed => {
                    self.restart_when_installed = false;
                    self.restart(ctx);
                }
                State::Failed(_) => self.restart_when_installed = false,
                _ => {}
            }
        }
    }

    /// Call once per frame, before the central panel.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.banner(ui, &ctx);
        self.window(&ctx);
    }

    fn banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let state = self.updater.state.clone();
        let show = match &state {
            State::Available(_) | State::Downloading { .. } | State::Installed { .. } => true,
            State::Failed(_) => !self.quiet,
            _ => false,
        };
        if !show || self.banner_hidden || self.window_open {
            return;
        }
        let name = self.app_name;
        let frame =
            egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(12, 6));
        egui::Panel::top("update-banner")
            .frame(frame)
            .show(ui, |ui| {
                ui.horizontal(|ui| match &state {
                    State::Available(r) => {
                        ui.label(format!(
                            "{name} {} is out (you have {}).",
                            r.version,
                            self.updater.current()
                        ));
                        if r.asset.is_some() && running_app().is_some() {
                            if blueprint::plain_button(ui, "Update and restart").clicked() {
                                self.restart_when_installed = true;
                                self.install(ctx, r.clone());
                            }
                        } else if blueprint::plain_button(ui, "Download page").clicked() {
                            open_in_browser(&r.page);
                        }
                        self.whats_new(ui);
                        if blueprint::small_button(ui, "Hide").clicked() {
                            self.banner_hidden = true;
                        }
                    }
                    State::Downloading {
                        version,
                        done,
                        total,
                    } => {
                        ui.label(format!("Downloading {name} {version}…"));
                        ui.add(
                            egui::ProgressBar::new(fraction(*done, *total))
                                .desired_width(160.0)
                                .show_percentage(),
                        );
                        self.whats_new(ui);
                    }
                    State::Installed { version } => {
                        if relaunch_requested() {
                            ui.label(format!(
                                "{name} {version} will start when this window closes."
                            ));
                            if blueprint::plain_button(ui, "Don't restart").clicked() {
                                request_relaunch(false);
                            }
                        } else {
                            ui.label(format!("Updated to {name} {version}. Restart to use it."));
                            if blueprint::plain_button(ui, "Restart now").clicked() {
                                self.restart(ctx);
                            }
                            self.whats_new(ui);
                            if blueprint::small_button(ui, "Later")
                                .on_hover_text("The new version starts next time you open the app")
                                .clicked()
                            {
                                self.banner_hidden = true;
                            }
                        }
                    }
                    State::Failed(why) => {
                        ui.label(format!("Couldn't update: {why}."));
                        if blueprint::plain_button(ui, "Details").clicked() {
                            self.window_open = true;
                        }
                        if blueprint::small_button(ui, "Hide").clicked() {
                            self.banner_hidden = true;
                        }
                    }
                    _ => {}
                });
                self.roll_down(ui);
            });
    }

    /// The button that rolls the notes down, or opens the release's page if it has
    /// none.
    fn whats_new(&mut self, ui: &mut egui::Ui) {
        if self.notes.is_empty() {
            if let Some(page) = &self.page {
                if blueprint::plain_button(ui, "What's new").clicked() {
                    open_in_browser(page);
                }
            }
            return;
        }
        let text = if self.notes_open {
            "Hide what's new"
        } else {
            "What's new"
        };
        if blueprint::plain_button(ui, text)
            .on_hover_text("What changed in each version after yours")
            .clicked()
        {
            self.notes_open ^= true;
        }
    }

    fn roll_down(&mut self, ui: &mut egui::Ui) {
        let shown = self.notes_open && !self.notes.is_empty();
        let rolls = blueprint::motion(ui.ctx()).is_some_and(|m| m.list_roll);
        let time = if rolls { 0.2 } else { 0.0 };
        let id = egui::Id::unique("update-notes");
        let t = ui.ctx().animate_bool_with_time(id, shown, time);
        if t == 0.0 {
            return;
        }
        ui.add_space(4.0);
        ui.separator();
        // Leaves the app itself in view.
        let most = (ui.ctx().content_rect().height() * 0.5).min(340.0) * blueprint::ease_out(t);
        egui::ScrollArea::vertical()
            .id_salt("update-notes")
            .max_height(most)
            // The bar is only as high as it was in the last frame; grow it.
            .min_scrolled_height(most)
            .auto_shrink([false, true])
            .show(ui, |ui| changelog::ui::notes(ui, &self.notes));
    }

    fn window(&mut self, ctx: &egui::Context) {
        if !self.window_open {
            return;
        }
        let mut open = true;
        let can_update = running_app().is_some();
        egui::Window::new("Updates")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(format!(
                    "You have {} {}.",
                    self.app_name,
                    self.updater.current()
                ));
                ui.add_space(4.0);
                match self.updater.state.clone() {
                    State::Idle | State::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking GitHub for a newer release…");
                        });
                    }
                    State::UpToDate { latest } => {
                        ui.label(format!(
                            "You're up to date. The newest release is {latest}."
                        ));
                    }
                    State::Available(r) => {
                        ui.label(
                            egui::RichText::new(format!("Version {} is available.", r.version))
                                .strong(),
                        );
                        ui.horizontal(|ui| {
                            if can_update && r.asset.is_some() {
                                if blueprint::plain_button(ui, "Update and restart").clicked() {
                                    self.restart_when_installed = true;
                                    self.install(ctx, r.clone());
                                }
                                if blueprint::plain_button(ui, "Update")
                                    .on_hover_text("Use the new version from the next start")
                                    .clicked()
                                {
                                    self.install(ctx, r.clone());
                                }
                            } else if blueprint::plain_button(ui, "Download page").clicked() {
                                open_in_browser(&r.page);
                            }
                            self.whats_new_from_window(ui);
                        });
                    }
                    State::Downloading {
                        version,
                        done,
                        total,
                    } => {
                        ui.label(format!("Downloading {version}…"));
                        ui.add(
                            egui::ProgressBar::new(fraction(done, total))
                                .desired_width(240.0)
                                .show_percentage(),
                        );
                    }
                    State::Installed { version } => {
                        ui.label(format!("{version} is installed. Restart to use it."));
                        ui.horizontal(|ui| {
                            if blueprint::plain_button(ui, "Restart now").clicked() {
                                self.restart(ctx);
                            }
                            self.whats_new_from_window(ui);
                        });
                    }
                    State::Failed(why) => {
                        ui.label(format!("Couldn't update: {why}."));
                    }
                }
                ui.add_space(6.0);
                if can_update {
                    let mut auto = self.auto;
                    if ui
                        .checkbox(&mut auto, "Download and install updates automatically")
                        .on_hover_text(
                            "New versions are fetched at launch and used from the next start",
                        )
                        .changed()
                    {
                        self.set_auto(auto);
                    }
                } else {
                    ui.label(
                        egui::RichText::new(
                            "This copy isn't a released build, so it can't update itself.",
                        )
                        .weak(),
                    );
                }
                if !self.updater.busy()
                    && !matches!(self.updater.state, State::Installed { .. })
                    && blueprint::plain_button(ui, "Check again").clicked()
                {
                    self.quiet = false;
                    let ctx = ui.ctx().clone();
                    self.updater.check(move || ctx.request_repaint());
                }
            });
        // What's new in the window closes it, for the notes in the bar.
        self.window_open &= open;
    }

    fn whats_new_from_window(&mut self, ui: &mut egui::Ui) {
        self.notes_open = false;
        self.whats_new(ui);
        if self.notes_open {
            self.window_open = false;
            self.banner_hidden = false;
        }
    }
}

fn fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

/// While this file exists the app doesn't install updates by itself.
fn off_marker(app_key: &str) -> Option<PathBuf> {
    let config = platform::config_dir()?;
    Some(
        config
            .join("model-editor-goty")
            .join(format!("{app_key}.no-auto-update")),
    )
}
