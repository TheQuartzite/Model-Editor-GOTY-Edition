//! The egui side: a slim banner when an update is out, and a small
//! "Check for updates" window opened from the Help menu.

use crate::{open_in_browser, running_as_appimage, Checker, State};

pub struct Updates {
    pub checker: Checker,
    app_name: &'static str,
    window_open: bool,
    banner_dismissed: bool,
}

impl Updates {
    /// Creates the checker and starts a quiet check in the background.
    /// Set `TPF3_NO_UPDATE_CHECK=1` to skip the check at launch.
    pub fn new(
        ctx: &egui::Context,
        app_name: &'static str,
        tag_prefix: &'static str,
        current: &'static str,
    ) -> Self {
        let mut u = Self {
            checker: Checker::new(tag_prefix, current),
            app_name,
            window_open: false,
            banner_dismissed: false,
        };
        if std::env::var_os("TPF3_NO_UPDATE_CHECK").is_none() {
            let ctx = ctx.clone();
            u.checker.start(move || ctx.request_repaint());
        }
        u
    }

    /// Help → "Check for updates…": opens the window and checks again.
    pub fn check_now(&mut self, ctx: &egui::Context) {
        self.window_open = true;
        let ctx = ctx.clone();
        self.checker.start(move || ctx.request_repaint());
    }

    /// Call once per frame, before the central panel.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.checker.poll();
        let ctx = ui.ctx().clone();

        if let State::Available { version, page } = self.checker.state.clone() {
            if !self.banner_dismissed && !self.window_open {
                egui::Panel::top("update-banner").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "{} {version} is out (you have {}).",
                            self.app_name,
                            self.checker.current()
                        ));
                        if ui.button("What's new").clicked() {
                            open_in_browser(&page);
                        }
                        if ui.button("How to update").clicked() {
                            self.window_open = true;
                        }
                        if ui
                            .small_button("Hide")
                            .on_hover_text("Hide until next launch")
                            .clicked()
                        {
                            self.banner_dismissed = true;
                        }
                    });
                });
            }
        }

        if !self.window_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Updates")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(&ctx, |ui| {
                ui.label(format!(
                    "You have {} {}.",
                    self.app_name,
                    self.checker.current()
                ));
                ui.add_space(4.0);
                match &self.checker.state {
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
                    State::Available { version, page } => {
                        ui.label(
                            egui::RichText::new(format!("Version {version} is available."))
                                .strong(),
                        );
                        ui.add_space(4.0);
                        if running_as_appimage() {
                            ui.label(
                                "Open Gear Lever and press Update on this app. It will fetch the \
                                 new AppImage and swap it in for you.",
                            );
                        } else {
                            ui.label("Download the new build from the release page.");
                        }
                        if ui.button("Open the release page").clicked() {
                            open_in_browser(page);
                        }
                    }
                    State::Failed(why) => {
                        ui.label(format!("Couldn't check for updates: {why}."));
                    }
                }
                ui.add_space(4.0);
                if !matches!(self.checker.state, State::Checking)
                    && ui.button("Check again").clicked()
                {
                    let ctx = ui.ctx().clone();
                    self.checker.start(move || ctx.request_repaint());
                }
            });
        self.window_open = open;
    }
}
