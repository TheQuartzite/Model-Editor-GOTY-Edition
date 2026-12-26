//! Settings › Embellishments: a switch for every animation. Changes apply and are
//! saved at once.

use eframe::egui::{self, RichText, Ui};

use crate::flare::Outcome;
use crate::theme::{self, Motion};

#[derive(Clone, Copy, PartialEq)]
pub struct Embellishments {
    pub motion: Motion,
    /// The wireframe phase, which is saved with the 3D preview's settings.
    pub wireframe: bool,
    /// Play the open model's arrival again.
    pub replay: bool,
    /// Play the validation effect with this ending.
    pub flare: Option<Outcome>,
}

impl Embellishments {
    pub fn show(&mut self, ui: &mut Ui) {
        let row = |ui: &mut Ui, on: &mut bool, name: &str, what: &str| {
            ui.checkbox(on, name);
            ui.label(RichText::new(what).color(theme::p().muted));
            ui.end_row();
        };
        let group = |ui: &mut Ui, title: &str, rows: &mut dyn FnMut(&mut Ui)| {
            theme::section_label(ui, title);
            egui::Grid::new(title)
                .num_columns(2)
                .min_col_width(150.0)
                .spacing([12.0, 4.0])
                .show(ui, |ui| rows(ui));
            ui.add_space(8.0);
        };
        ui.label(
            "These change how the editor looks, not what it does. They are saved as you click.",
        );
        ui.add_space(6.0);
        let m = &mut self.motion;
        group(ui, "Buttons", &mut |ui| {
            row(
                ui,
                &mut m.button_sweep,
                "Triangles",
                "Small triangles cross a button when you point at it or click it.",
            );
            row(
                ui,
                &mut m.button_slant,
                "Slanted stripes",
                "The earlier buttons: slanted fill and moving stripes. Replaces the joined buttons.",
            );
        });
        group(ui, "Drop-downs and menus", &mut |ui| {
            row(
                ui,
                &mut m.list_roll,
                "Roll down",
                "A list or menu rolls down when it opens. Off: it appears at once.",
            );
            row(
                ui,
                &mut m.list_lift,
                "Lift",
                "The highlight travels between rows. Off: it jumps.",
            );
            row(
                ui,
                &mut m.list_value,
                "Rolling choice",
                "The box rolls past the choices between the old one and the new one.",
            );
        });
        group(ui, "Lists and panels", &mut |ui| {
            row(
                ui,
                &mut m.selection,
                "Moving highlight",
                "The highlight moves to the mod, model or material you pick.",
            );
            row(
                ui,
                &mut m.panel_land,
                "Lines in order",
                "The Detail panel's title lights up and its lines fade in from the top.",
            );
            row(
                ui,
                &mut m.panel_sweep,
                "Panel sweep",
                "A slanted band crosses a panel when its content changes.",
            );
            row(
                ui,
                &mut m.status_tag,
                "Status tag",
                "The STATUS tag slides in with each new message.",
            );
            row(
                ui,
                &mut m.stamp,
                "Validate stamp",
                "The results flash when Validate finishes.",
            );
        });
        let wire = &mut self.wireframe;
        group(ui, "3D preview", &mut |ui| {
            row(
                ui,
                wire,
                "Wireframe phase",
                "A model is drawn as a wireframe first, then its surfaces.",
            );
            row(
                ui,
                &mut m.name_plate,
                "Name plate",
                "The model's name, contents and Validate result, bottom left.",
            );
            row(
                ui,
                &mut m.ring,
                "Ring",
                "A ring passes behind the model once it has loaded.",
            );
            row(
                ui,
                &mut m.flare,
                "Validation effect",
                "Validate plays rings of light in the colour of its result.",
            );
            row(
                ui,
                &mut m.splice,
                "Splicer effects",
                "Light over the piece when the Model Splicer has changed or copied it.",
            );
        });
        ui.horizontal(|ui| {
            ui.label("Play the validation effect:");
            theme::button_group(ui, |ui| {
                for (name, outcome) in [
                    ("Clean", Outcome::Clean),
                    ("Warnings", Outcome::Warnings),
                    ("Errors", Outcome::Errors),
                ] {
                    if theme::button(ui, name)
                        .on_hover_text("Play it on the open model, without validating")
                        .clicked()
                    {
                        self.flare = Some(outcome);
                    }
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if theme::button(ui, "Play model loading")
                .on_hover_text("Show the open model loading again with these settings")
                .clicked()
            {
                self.replay = true;
            }
            theme::button_group(ui, |ui| {
                if theme::button(ui, "Turn all off").clicked() {
                    self.motion = Motion::NONE;
                    self.wireframe = false;
                }
                if theme::button(ui, "Reset to default").clicked() {
                    self.motion = Motion::default();
                    self.wireframe = true;
                }
            });
        });
    }
}
