//! The Pantograph tab: pick one from a list of vehicles that have them, and see it
//! standing on this roof straight away.

use std::collections::HashSet;
use std::sync::mpsc;

use eframe::egui;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::panto;
use tpf3_formats::parts::{self, SourceModel};
use tpf3_formats::path::Resolved;
use tpf3_formats::workspace::Workspace;

use super::{round, wrapped, PartsWindow, Tab};
use crate::model_tree;
use crate::theme;
use crate::tool_icons::{form_row, numbers, step};

impl PartsWindow {
    /// The next pantograph goes on `floor`, the middle of the well just cut, and
    /// is attached to `parent`, the part that was cut.
    pub fn stand_on(&mut self, floor: [f64; 3], parent: String) {
        self.stand = Some((floor, parent));
    }

    /// How far below its centre the turned and scaled part reaches.
    fn below(&self) -> f64 {
        self.reach([0.0, 0.0, 1.0])
    }

    /// The pantograph just added is to be fitted to the wire.
    pub fn fits_next(&self) -> bool {
        self.tab == Tab::Pantograph && self.fit_next
    }

    /// Remember where the pantograph's foot is, for the next one tried.
    fn keep_spot(&mut self) {
        let foot = self.pos[2] - self.below();
        self.stand = Some(([self.pos[0], self.pos[1], foot], self.parent.clone()));
    }

    /// Look at the chosen model's pantographs and take the first.
    pub(super) fn find_pantographs(&mut self, ws: &Workspace) {
        let Some(s) = &self.source else { return };
        let from = SourceModel {
            file: &s.file,
            at: &s.at,
            mdl: &s.mdl,
        };
        self.found = panto::each(ws, &from);
        self.source_attached = true;
        if self.found.is_empty() {
            self.message = Some((
                false,
                "Its pantograph's meshes can't be read. Try another vehicle.".into(),
            ));
            return;
        }
        self.take_pantograph(ws, 0);
    }

    fn take_pantograph(&mut self, ws: &Workspace, which: usize) {
        self.which = which;
        self.up = self.source.as_ref().and_then(|s| {
            let from = SourceModel {
                file: &s.file,
                at: &s.at,
                mdl: &s.mdl,
            };
            panto::always_up(ws, &from, &self.found[which])
        });
        let parts = self.up.as_ref().filter(|_| self.stay_up);
        self.source_nodes = parts
            .unwrap_or(&self.found[which])
            .iter()
            .copied()
            .collect();
        self.placed = false;
        self.faces_side = false;
        self.reload_geometry(ws);
        if let Some((foot, parent)) = self.stand.clone() {
            self.pos = [foot[0], foot[1], foot[2] + self.below()].map(round);
            self.parent = parent;
            self.placed = true;
        }
    }

    /// A click on the roof put it somewhere new.
    pub(super) fn pantograph_put(&mut self, roof: f64) {
        // They sit in the middle of a roof unless put well off it.
        if self.pos[1].abs() < 0.4 {
            self.pos[1] = 0.0;
        }
        // On its foot, even where the roof slopes.
        self.pos[2] = round(roof + self.below());
        self.keep_spot();
    }

    fn poll_pantos(&mut self, ui: &egui::Ui, ws: &Workspace) {
        let Some(models) = &self.models else { return };
        if self.pantos.is_none() && self.pantos_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            let (ws, ctx) = (ws.clone(), ui.ctx().clone());
            let list: Vec<Resolved> = models.iter().map(|m| m.at.clone()).collect();
            std::thread::spawn(move || {
                let found = list
                    .iter()
                    .enumerate()
                    .filter(|(_, at)| panto::worth_a_look(at) && panto::has_one(&ws, at))
                    .map(|(i, _)| i)
                    .collect();
                let _ = tx.send(found);
                ctx.request_repaint();
            });
            self.pantos_rx = Some(rx);
        }
        if let Some(rx) = &self.pantos_rx {
            match rx.try_recv() {
                Ok(f) => {
                    self.pantos = Some(f);
                    self.pantos_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pantos = Some(HashSet::new());
                    self.pantos_rx = None;
                }
            }
        }
    }

    pub(super) fn pantograph_tab(&mut self, ui: &mut egui::Ui, ws: &Workspace, mdl: &Mdl) {
        self.poll_models(ui, ws);
        self.poll_pantos(ui, ws);
        step(ui, "1  Choose a pantograph");
        let Some((models, with)) = self.models.as_ref().zip(self.pantos.as_ref()) else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Looking for vehicles with a pantograph…");
            });
            return;
        };
        let many = with.len();
        ui.add(
            egui::TextEdit::singleline(&mut self.models_filter)
                .hint_text(format!("Search {many} vehicles with a pantograph"))
                .desired_width(f32::INFINITY),
        );
        let terms = model_tree::terms(&self.models_filter);
        let hits: Vec<usize> = (0..models.len())
            .filter(|i| with.contains(i) && model_tree::matches(&models[*i].search, &terms))
            .collect();
        let using = self.source.as_ref().map(|s| &s.at);
        let mut chosen = None;
        // The position stays in view under a long list.
        let room = if self.source_nodes.is_empty() {
            (self.room_left(ui) - 40.0).max(130.0)
        } else {
            (self.room_left(ui) - 265.0).clamp(108.0, 320.0)
        };
        egui::ScrollArea::vertical()
            .id_salt("pantographs")
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                theme::visible_rows(ui, "pantograph-rows", hits.len(), |ui, i| {
                    let m = &models[hits[i]];
                    if theme::noted_row(ui, &m.name, &m.owner, using == Some(&m.at))
                        .on_hover_text(m.at.to_string())
                        .clicked()
                    {
                        chosen = Some(m.at.clone());
                    }
                });
            });
        if hits.is_empty() {
            wrapped(ui, "No vehicle matches.");
        }
        if ws.base_content.is_none() {
            wrapped(ui, "The game's own vehicles aren't listed, because the game folder isn't set in Settings.");
        }
        if let Some(at) = chosen {
            self.open_source(ws, at);
        }
        if self.found.len() > 1 {
            let names: Vec<String> = (1..=self.found.len())
                .map(|i| match i {
                    1 => "Front one".to_string(),
                    i if i == self.found.len() => "Rear one".to_string(),
                    i => format!("No. {i}"),
                })
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let hint = "This vehicle has more than one pantograph";
            let pick = form_row(ui, "Take the", hint, |ui| {
                theme::segments(ui, "which", &names, self.which)
            });
            if let Some(i) = pick {
                self.message = None;
                self.take_pantograph(ws, i);
            }
        }
        if self.source_nodes.is_empty() {
            return;
        }
        if self.up.is_some() {
            wrapped(ui, "This one isn't raised by the overhead line. It is one shape up and one down, and its vehicle swaps them by direction and place in the train.");
            let hint = "Always up: one raised pantograph, whichever way it runs";
            let pick = form_row(ui, "Show it", hint, |ui| {
                theme::segments(
                    ui,
                    "stay-up",
                    &["Always up", "As on its vehicle"],
                    usize::from(!self.stay_up),
                )
            });
            if let Some(i) = pick {
                self.stay_up = i == 0;
                self.take_pantograph(ws, self.which);
            }
        }

        step(ui, "2  Place it");
        wrapped(ui, "Click the roof in the 3D view, or type the position.");
        let mut moved = false;
        let mut foot = round(self.pos[2] - self.below());
        let was = foot;
        moved |= form_row(
            ui,
            "Position",
            "Its middle. Along: + is towards the front of the vehicle. Across: 0 is the middle.",
            |ui| {
                let [x, y, _] = &mut self.pos;
                numbers(
                    ui,
                    &mut [
                        ("along  ", x, 0.005, -200.0..=200.0, " m"),
                        ("across  ", y, 0.005, -20.0..=20.0, " m"),
                    ],
                )
            },
        );
        form_row(
            ui,
            "Stands at",
            "Height of its lowest point above the rails",
            |ui| {
                numbers(ui, &mut [("height  ", &mut foot, 0.005, -5.0..=20.0, " m")]);
            },
        );
        if foot != was {
            self.pos[2] = round(foot + self.below());
            moved = true;
        }
        let over = self.pos[2] + self.below() - self.wire.contact;
        if over.abs() > 0.005 {
            let way = if over > 0.0 { "above" } else { "below" };
            wrapped(ui, &format!("As it was modelled, its head is {:.2} m {way} the overhead wire (the yellow line). The Pantographs tool sets that right once it's added.", over.abs()));
        }
        let turned = self.rot[2].abs() > 90.0;
        let turn = form_row(ui, "Direction", "Which way its arm points", |ui| {
            theme::segments(
                ui,
                "direction",
                &["As on its vehicle", "Turned round"],
                usize::from(turned),
            )
        });
        if let Some(t) = turn {
            self.rot[2] = if t == 1 { 180.0 } else { 0.0 };
            moved = true;
        }
        if ui
            .checkbox(&mut self.other_end, "Add a second one at the other end")
            .on_hover_text("The same distance from the middle of the vehicle, turned round")
            .changed()
        {
            self.dirty = true;
        }
        egui::CollapsingHeader::new("More options")
            .id_salt("pantograph-more")
            .show(ui, |ui| {
                moved |= self.size_and_turn(ui);
                self.attach_ui(ui, mdl);
                self.lods_ui(ui);
            });
        if moved {
            self.placed = true;
            self.dirty = true;
            self.keep_spot();
        }
    }

    pub(super) fn switch_to(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        // A pantograph picked here isn't what someone adding other parts wants.
        if (self.tab == Tab::Pantograph) != (tab == Tab::Pantograph) {
            self.source = None;
            self.source_nodes.clear();
            self.found.clear();
            self.up = None;
            self.geometry = parts::PartGeometry::default();
            self.rot = [0.0; 3];
            self.scale = 1.0;
            self.placed = false;
            self.other_side = false;
            self.other_end = false;
            self.models_filter.clear();
            self.models_open = true;
        }
        self.tab = tab;
        self.message = None;
        self.notes.clear();
        self.dirty = true;
    }
}
