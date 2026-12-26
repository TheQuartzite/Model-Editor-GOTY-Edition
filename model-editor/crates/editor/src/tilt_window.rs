//! The Tilt panel: make a train's body lean into curves, in the 3D view first and
//! then in the model. The work itself is in [`tpf3_formats::tilt`].

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::rise::level::{self, Pantograph};
use tpf3_formats::rise::{self, script, Wire};
use tpf3_formats::scene::ModelLocation;
use tpf3_formats::tilt::{self, Candidate, Now, Settings, Upright};
use tpf3_formats::workspace::Workspace;

use crate::pantographs::wire_extra;
use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::{LeanPreview, Viewport};

pub enum TiltEvent {
    None,
    Close,
    Saved(Done),
}

pub struct TiltWindow {
    pub file: PathBuf,
    /// The model text all of this was worked out from.
    mdl_src: String,
    now: Now,
    /// The model without our tilt, which is what the parts are picked from.
    upright: Option<Upright>,
    parts: Vec<Candidate>,
    settings: Settings,
    /// The pantographs' names, and whether they lean in the model as saved.
    pantographs: Vec<String>,
    pantographs_lean: bool,
    /// The script that moves them is one an earlier version wrote.
    old_script: bool,
    /// Those of them whose heads alone can stay level.
    heads: Vec<Pantograph>,
    /// One is still partly in the body's mesh.
    pantograph_in_body: bool,
    /// It has none the editor can tell, though it runs on electricity.
    pantograph_hidden: bool,
    wire: Wire,
    /// The wire is in the 3D view for this load of the model.
    wire_drawn: Option<u64>,
    /// How far the game's own animation leans. `None` if it can't be read, and then
    /// there is no other angle to choose either.
    game_angle: Option<f64>,
    angle: f64,
    /// `None` if the model has no place for the setting.
    faster: Option<bool>,
    unsuitable: Option<String>,
    /// A script of the model's own that the tilting one would replace.
    other_script: Option<String>,
    /// The lean shown, from -1 (left) to 1 (right).
    shown: f64,
    swinging: Option<f64>,
    /// The view has been turned to the front, where a lean shows.
    turned: bool,
    error: Option<String>,
}

impl TiltWindow {
    pub fn new(ws: &Workspace, file: PathBuf, mdl: &Mdl) -> Self {
        let mut w = TiltWindow {
            file,
            mdl_src: String::new(),
            now: Now::Upright,
            upright: None,
            parts: Vec::new(),
            settings: Settings {
                choices: Default::default(),
                angle: None,
                height: 1.0,
                level_pantographs: true,
                curve_speed: None,
            },
            pantographs: Vec::new(),
            pantographs_lean: false,
            old_script: false,
            heads: Vec::new(),
            pantograph_in_body: false,
            pantograph_hidden: false,
            wire: rise::wire(ws),
            wire_drawn: None,
            game_angle: None,
            angle: tilt::GAME_ANGLE,
            faster: None,
            unsuitable: None,
            other_script: None,
            shown: 1.0,
            swinging: None,
            turned: false,
            error: None,
        };
        w.read(ws, mdl);
        w
    }

    /// Fill the panel in from what the model says.
    fn read(&mut self, ws: &Workspace, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        self.error = None;
        self.unsuitable = tilt::unsuitable(mdl);
        self.now = tilt::now(mdl);
        let loc = ModelLocation::find(ws, &self.file);
        // The pantograph tool's scripts are made anew over the tilting one.
        self.other_script = tilt::other_script(&loc, mdl)
            .filter(|s| !script::is_ours(s))
            .map(str::to_string);
        let lean = |ani: &str| tilt::read_ani(ws, &loc, ani).map(|k| tilt::furthest(&k));
        self.game_angle = lean(tilt::GAME_ANI).filter(|a| *a > 0.1);
        self.angle = self.game_angle.unwrap_or(tilt::GAME_ANGLE);
        if let Now::Ours { ani, height } = &self.now {
            self.settings.height = (height * 1000.0).round() / 1000.0;
            self.angle = lean(ani).unwrap_or(self.angle);
        }
        self.angle = (self.angle * 10.0).round() / 10.0;
        let speed = tilt::curve_speed(mdl);
        self.settings.curve_speed = speed;
        self.faster = tilt::takes_curve_speed(mdl).then(|| speed.is_some_and(|v| v > 1.0));
        self.upright = match tilt::upright(mdl) {
            Ok(u) => Some(u),
            Err(e) => {
                self.error = Some(e);
                None
            }
        };
        self.pantographs = tilt::pantographs(mdl);
        self.pantographs_lean = tilt::pantographs_lean(mdl);
        let runs = script::current(mdl);
        self.old_script = script::is_ours(&runs) && !script::is_newest(&runs);
        // Their heads are turned back by the game's own animation.
        self.heads = match &self.upright {
            Some(u) if self.game_angle.is_some() => level::find(ws, &loc, &u.mdl),
            _ => Vec::new(),
        };
        self.pantograph_in_body = tilt::pantograph_in_body(mdl);
        self.pantograph_hidden = !self.pantograph_in_body
            && self.pantographs.is_empty()
            && mdl.file.src.contains("ELECTRIC");
        self.settings.level_pantographs = true;
        self.wire_drawn = None;
        self.parts.clear();
        self.settings.choices.clear();
        if let Some(u) = &self.upright {
            self.parts = tilt::candidates(&u.mdl);
            for p in &mut self.parts {
                if matches!(self.now, Now::Ours { .. }) {
                    p.lean = u.leaned.contains(&p.name);
                }
                self.settings.choices.insert(p.name.clone(), p.lean);
            }
        }
    }

    fn chosen(&self) -> Settings {
        let own = self
            .game_angle
            .is_none_or(|g| (g - self.angle).abs() < 0.06);
        Settings {
            angle: (!own).then_some(self.angle),
            ..self.settings.clone()
        }
    }

    fn can_edit(&self) -> bool {
        self.unsuitable.is_none() && !matches!(self.now, Now::Authored(_)) && self.upright.is_some()
    }

    /// Lean the model in the 3D view the way it is set here.
    fn preview(&mut self, ctx: &egui::Context, mdl: &Mdl, view: &mut Viewport) {
        let (Some(u), Some(lod)) = (&self.upright, view.shown_lod()) else {
            return;
        };
        if !self.can_edit() {
            view.lean = None;
            return;
        }
        if let Some(from) = self.swinging {
            let t = ctx.input(|i| i.time) - from;
            self.shown = (t * std::f64::consts::TAU / 6.0).sin();
            ctx.request_repaint();
        }
        // The view shows the model as saved, which may have our nodes in it.
        let nodes = tilt::Preview {
            upright: u,
            shown: mdl,
            settings: &self.settings,
            pantographs: &self.heads,
            furthest: self.angle,
            degrees: self.angle * self.shown,
        }
        .nodes(lod);
        if !std::mem::replace(&mut self.turned, true) {
            view.look_at_front();
        }
        if !self.pantographs.is_empty() && self.wire_drawn != Some(view.loads) {
            view.set_extras(&[wire_extra(self.wire, -14.0, 14.0)]);
            self.wire_drawn = Some(view.loads);
        }
        view.lean = Some(LeanPreview {
            nodes: nodes.iter().map(|m| m.map(|v| v as f32)).collect(),
        });
    }

    fn write(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        protected: Vec<PathBuf>,
        backup: PathBuf,
        take_out: bool,
    ) -> TiltEvent {
        let loc = ModelLocation::find(ws, &self.file);
        let r = if take_out {
            tilt::remove(ws, &loc, mdl)
        } else {
            tilt::plan(ws, &loc, mdl, &self.chosen())
        };
        let r = r.and_then(|c| {
            for n in &c.notes {
                crashlog::action(format!("tilt: {n}"));
            }
            let notes = c.notes.join(" ");
            let mut done = c.commit(&self.file, &mdl.file.src, &backup, protected)?;
            if !notes.is_empty() {
                done.message += &format!(". {notes}");
            }
            Ok(done)
        });
        match r {
            Ok(done) => TiltEvent::Saved(done),
            Err(e) => {
                crashlog::action(format!("tilt failed: {e}"));
                self.error = Some(format!("Couldn't save: {e}"));
                TiltEvent::None
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        view: &mut Viewport,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> TiltEvent {
        if mdl.file.src != self.mdl_src {
            self.read(ws, mdl);
        }
        let mut open = true;
        let (mut save, mut take_out) = (false, false);
        egui::Panel::right("tilt-panel")
            .resizable(true)
            .default_size(370.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Tilt, "Tilt");
                clear_of_scroll_bar(ui);
                egui::Panel::bottom("tilt-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| (save, take_out) = self.foot(ui));
                egui::ScrollArea::vertical()
                    .id_salt("tilt-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        self.body(ui);
                    });
            });
        self.preview(ui.ctx(), mdl, view);
        if save || take_out {
            return self.write(ws, mdl, protected, backup, take_out);
        }
        if open {
            TiltEvent::None
        } else {
            TiltEvent::Close
        }
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        let dim = |t: &str| RichText::new(t).color(theme::p().text_dim);
        ui.add_space(4.0);
        if let Some(why) = &self.unsuitable {
            ui.colored_label(theme::p().warn, why);
            return;
        }
        if let Now::Authored(on) = &self.now {
            ui.label(format!(
                "This model already leans, by an animation its author made on {}. Its settings are in that animation, so they can't be changed here. You can take the tilt out, and then add one with this panel.",
                on.join(", ")
            ));
            return;
        }
        ui.label(dim("The ticked parts lean into curves, further the faster the train goes and the tighter the curve is. Each vehicle of a train needs its own tilt."));
        step(ui, "1  Set the lean");
        let game = self.game_angle;
        form_row(
            ui,
            "Furthest",
            "How far it leans at most, to either side. In gentle curves or at low speed it leans less.",
            |ui| {
                ui.add_enabled_ui(game.is_some(), |ui| {
                    numbers(ui, &mut [("", &mut self.angle, 0.1, 0.5..=20.0, "°")])
                })
            },
        );
        match game {
            Some(g) => ui.label(dim(&format!("The game's own tilting trains use {g:.1}°."))),
            None => ui.colored_label(
                theme::p().warn,
                "The game's lean animation can't be read, so this uses it as it is (about 8°). Set the game folder in Settings to choose another angle.",
            ),
        };
        form_row(
            ui,
            "Turns about",
            "Height of the line the body turns about. Higher up, the floor swings out more and the roof less.",
            |ui| {
                numbers(
                    ui,
                    &mut [("", &mut self.settings.height, 0.01, -1.0..=6.0, " m above the rail")],
                )
            },
        );
        if let Some(fast) = &mut self.faster {
            let r = ui.checkbox(fast, "Faster through curves").on_hover_text(
                "Sets curveSpeedScale to 1.25, as two of the game's tilting trains have. The modding docs don't explain this setting.",
            );
            if r.changed() {
                self.settings.curve_speed = fast.then_some(tilt::FAST_CURVES);
            }
        }
        if !self.pantographs.is_empty() {
            step(ui, "2  Pantographs");
            self.pantograph_choice(ui);
        }
        if self.pantograph_in_body {
            if self.pantographs.is_empty() {
                step(ui, "2  Pantographs");
            }
            ui.colored_label(theme::p().warn, "A pantograph is still partly in the body's mesh, so it leans with it. Set it up again with Tools › Pantographs, and then it can stay on the wire.");
        }
        if self.pantograph_hidden {
            step(ui, "2  Pantographs");
            ui.label(dim("None found as a part of its own. If this vehicle has one, it leans with the part it belongs to. Tools › Pantographs makes it a part, and then it can stay on the wire."));
        }
        let nth =
            if self.pantographs.is_empty() && !self.pantograph_hidden && !self.pantograph_in_body {
                2
            } else {
                3
            };
        step(ui, &format!("{nth}  Tick the parts that lean"));
        ui.label(dim("Wheels and bogies aren't listed. They stay level."));
        if self.parts.is_empty() {
            ui.colored_label(
                theme::p().warn,
                "Every part of this model carries wheels, so none of it can lean on its own.",
            );
        }
        for p in &self.parts {
            let on = self.settings.choices.entry(p.name.clone()).or_default();
            let name = match p.name.strip_prefix('#') {
                Some(n) => format!("Part {n}, unnamed"),
                None => p.name.clone(),
            };
            let name = if p.count > 1 {
                format!("{name} ({} parts)", p.count)
            } else {
                name
            };
            ui.checkbox(on, name);
        }
    }

    /// Whether the pantographs stay on the wire or go with the roof.
    fn pantograph_choice(&mut self, ui: &mut egui::Ui) {
        let level = &mut self.settings.level_pantographs;
        let ways = ["Stay on the wire", "Lean with the body"];
        if let Some(i) = theme::segments(ui, "tilt-pantographs", &ways, usize::from(!*level)) {
            *level = i == 0;
        }
        let (level, dim) = (*level, theme::p().text_dim);
        let aside = (self.wire.contact - self.settings.height) * self.angle.to_radians().sin();
        if !level {
            ui.colored_label(
                theme::p().warn,
                format!("At the furthest lean the head is {:.2} m to the side of the wire, drawn in yellow.", aside.abs()),
            );
        } else if self.pantographs_lean {
            ui.colored_label(
                theme::p().warn,
                "In the saved model they lean with the body. Save the changes to keep them on the wire.",
            );
        }
        if !level {
            return;
        }
        if !self.heads.is_empty() {
            let saved = self.heads.iter().all(|p| {
                self.mdl_src
                    .contains(&format!("\"pantograph{}_swing\"", p.number))
            });
            let saved = saved && !self.old_script;
            if matches!(self.now, Now::Ours { .. }) && !self.pantographs_lean && !saved {
                ui.colored_label(theme::p().warn, "The saved model has this as an earlier version made it, which goes wrong in the game. Save the changes to put it right.");
            }
            ui.colored_label(dim, "The base leans with the roof. The arms swing back on it, so the head stays level, with its middle on the wire, drawn in yellow.");
        }
        if self.heads.len() < self.pantographs.len() {
            let which = if self.heads.is_empty() {
                "They stay"
            } else {
                "The others stay"
            };
            let why = if self.game_angle.is_some() {
                "Set each one up with Tools › Pantographs, which splits it into parts, and then only its head stays level."
            } else {
                "For only the heads to stay level, set the game folder in Settings."
            };
            ui.colored_label(
                theme::p().warn,
                format!("{which} upright as a whole, so the base moves across the roof. {why}"),
            );
        }
    }

    /// The slider that leans the model in the 3D view.
    fn try_it(&mut self, ui: &mut egui::Ui) {
        let a = (self.angle * self.shown * 10.0).round() / 10.0;
        let side = match a {
            a if a > 0.0 => format!("{a:.1}° right"),
            a if a < 0.0 => format!("{:.1}° left", -a),
            _ => "Upright".into(),
        };
        ui.horizontal(|ui| {
            theme::section_label(ui, "Try it");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(side).color(theme::p().text_dim));
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 80.0).max(60.0);
            let s = egui::Slider::new(&mut self.shown, -1.0..=1.0).show_value(false);
            let r = ui.add(s).on_hover_text(
                "Lean the model in the 3D view. Left and right are as seen in the direction of travel.",
            );
            if r.changed() {
                self.swinging = None;
            }
            let on = self.swinging.is_some();
            if theme::button(ui, if on { "Stop" } else { "Swing" })
                .on_hover_text("Lean from side to side in the 3D view")
                .clicked()
            {
                self.swinging = (!on).then(|| ui.input(|i| i.time));
            }
        });
        ui.add_space(4.0);
    }

    /// The bottom of the panel. Which button was clicked: save, take out.
    fn foot(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        if self.can_edit() {
            if let Some(s) = &self.other_script {
                ui.colored_label(theme::p().warn, format!("This model is animated by a script of its own, {s}. The game's tilting script takes its place, so whatever only that script moves will stand still."));
            }
        }
        if self.can_edit() {
            self.try_it(ui);
        }
        let mut take_out = false;
        if self.now != Now::Upright {
            take_out = theme::button(ui, "Remove the tilt")
                .on_hover_text("Puts the parts back as they were and gives the model its usual script again. Undo is in the status bar.")
                .clicked();
        }
        let any = self.settings.choices.values().any(|v| *v);
        let name = if self.now == Now::Upright {
            "Add the tilt"
        } else {
            "Save the changes"
        };
        let mut save = false;
        if !matches!(self.now, Now::Authored(_)) {
            save = theme::wide_primary(ui, name, self.can_edit() && any)
                .on_hover_text("Saves the model with the ticked parts on a leaning node, animated by the game's tilting script. Undo is in the status bar.")
                .clicked();
        }
        (save, take_out)
    }
}
