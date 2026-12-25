//! The Discord part of both apps' settings.

use blueprint as theme;
use egui::{RichText, Ui};

use crate::{lines, Doing, Options, Presence, Status};

impl Presence {
    /// The options, with what they show now. Returns whether one changed.
    pub fn settings(&self, ui: &mut Ui, app: &str, o: &mut Options, doing: &Doing) -> bool {
        let before = *o;
        ui.label("Shows this app on your Discord profile while Discord is running on this computer. Changes apply as you click.");
        ui.add_space(6.0);
        ui.checkbox(&mut o.on, "Show on my Discord profile");
        ui.add_space(4.0);
        ui.add_enabled_ui(o.on, |ui| {
            let row = |ui: &mut Ui, on: &mut bool, name: &str, what: &str| {
                ui.checkbox(on, name);
                ui.label(RichText::new(what).color(theme::p().muted));
                ui.end_row();
            };
            egui::Grid::new("discord")
                .num_columns(2)
                .min_col_width(150.0)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    row(
                        ui,
                        &mut o.doing,
                        "Activity",
                        "What you're doing, without names.",
                    );
                    let doing = o.doing;
                    ui.add_enabled_ui(doing, |ui| ui.checkbox(&mut o.names, "File and mod names"));
                    ui.label(
                        RichText::new("Anyone who sees your profile can read them.")
                            .color(theme::p().muted),
                    );
                    ui.end_row();
                    row(ui, &mut o.time, "Time", "How long the app has been open.");
                    row(
                        ui,
                        &mut o.button,
                        "GitHub button",
                        "Opens the apps' page. Discord may show it only to other people.",
                    );
                });
            ui.add_space(8.0);
            theme::section_label(ui, "On your profile");
            ui.label(RichText::new(app).strong());
            let (a, b) = lines(o, doing);
            for l in [a, b].into_iter().flatten() {
                ui.label(l);
            }
        });
        ui.add_space(8.0);
        let (text, color) = match self.status() {
            _ if !o.on => ("Switched off.".into(), theme::p().muted),
            Status::Off => ("Looking for Discord…".into(), theme::p().muted),
            Status::NotFound => (
                "Discord isn't running. The app looks for it every 15 seconds.".into(),
                theme::p().muted,
            ),
            Status::Shown => ("Discord is showing it.".into(), theme::p().ok),
            Status::Refused(why) => (format!("Discord refused: {why}"), theme::p().err),
        };
        ui.label(RichText::new(text).color(color));
        if o.on {
            // The status changes on its own.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        *o != before
    }
}
