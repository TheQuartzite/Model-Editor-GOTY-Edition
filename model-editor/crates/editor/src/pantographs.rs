//! The Pantographs panel: make a pantograph of the open model fold and rise to the
//! overhead wire, or set a stiff one to the wire's height.
//!
//! The 3D view shows the game's wire at its height above the rails and the
//! pantograph as it will move. The work itself is in [`tpf3_formats::rise`].

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Color32, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::parts::twin;
use tpf3_formats::path::{ResPath, Resolved, Scope};
use tpf3_formats::rise::{self, Bone, Kind, Sorted, Spec, State, Survey, When, Wire};
use tpf3_formats::workspace::Workspace;

use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::{Extra, Viewport, WellPreview};

pub enum PantoEvent {
    None,
    Close,
    /// Add one from another vehicle instead.
    Add,
    /// The model was changed on disk.
    Written(Done),
}

pub struct PantographWindow {
    pub file: PathBuf,
    at: Resolved,
    mdl_src: String,
    loading: Option<Receiver<Survey>>,
    survey: Option<Survey>,
    /// Which of the survey's is chosen, and what's to be done with it.
    which: Option<usize>,
    spec: Option<Spec>,
    /// Which triangle belongs to which part, for the LOD on screen.
    sorted: Option<(usize, Sorted)>,
    /// Names of parts to choose once the model is read: a pantograph just added.
    choose: Vec<String>,
    /// As it was chosen, to tell whether there is anything to save.
    was: Option<Spec>,
    /// Correcting the rig: shown as it stands in the model, with clicks for that.
    correct: Option<Correct>,
    /// Turn the camera to it: straight from the side, or not quite.
    look: Option<bool>,
    /// Height of its head in the preview.
    shown: f64,
    /// When the movement began playing.
    playing: Option<f64>,
    /// The view needs drawing again.
    dirty: bool,
    /// The scene that was drawn on.
    loads: u64,
    message: Option<(bool, String)>,
    notes: Vec<String>,
}

/// What a click in the 3D view does while the rig is corrected.
#[derive(Clone, Copy, PartialEq)]
enum Correct {
    /// Puts this joint there: hinge, elbow or head.
    Joint(usize),
    /// Puts the piece on this part.
    Piece(Bone),
}

/// The parts a piece can be put on, with their colours in the 3D view.
const PARTS: [(Bone, &str, Color32); 6] = [
    (Bone::Base, "Base", BASE),
    (Bone::Lower, "Lower arm", LOWER),
    (Bone::Upper, "Upper arm", UPPER),
    (Bone::Head, "Head", HEAD),
    (Bone::Rod, "Lower rod", ROD),
    (Bone::Rod2, "Upper rod", ROD),
];

/// The choices of how readily it sparks.
const SPARKS: [(&str, f64); 3] = [("None", 0.0), ("Some", 1.0), ("Many", 3.0)];

/// A bar along the vehicle at the height of the wire: its underside is where a
/// pantograph touches.
pub fn wire_extra(wire: Wire, from: f64, to: f64) -> Extra {
    let (lo, hi) = (wire.contact, wire.contact + 0.034);
    Extra {
        triangles: block([from, -0.017, lo], [to, 0.017, hi]),
        color: theme::p().warn,
        alpha: 1.0,
    }
}

fn block(lo: [f64; 3], hi: [f64; 3]) -> Vec<[f32; 3]> {
    let c = |i: usize| [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] } as f32);
    [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .iter()
    .flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]])
    .map(c)
    .collect()
}

fn dim(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::p().text_dim)).wrap());
}

const BASE: Color32 = Color32::from_rgb(150, 160, 180);
const ROD: Color32 = Color32::from_rgb(230, 90, 200);
const LOWER: Color32 = Color32::from_rgb(70, 160, 255);
const UPPER: Color32 = Color32::from_rgb(255, 150, 50);
const HEAD: Color32 = Color32::from_rgb(90, 210, 120);

impl PantographWindow {
    pub fn new(
        ws: &Workspace,
        file: PathBuf,
        at: Resolved,
        mdl: &Mdl,
        choose: Vec<String>,
    ) -> Self {
        let mut w = PantographWindow {
            file,
            at,
            mdl_src: String::new(),
            loading: None,
            survey: None,
            which: None,
            spec: None,
            sorted: None,
            choose,
            shown: 0.0,
            playing: None,
            was: None,
            correct: None,
            look: Some(false),
            dirty: true,
            loads: 0,
            message: None,
            notes: Vec::new(),
        };
        w.load(ws, mdl);
        w
    }

    /// Read every LOD's meshes, off the UI thread.
    fn load(&mut self, ws: &Workspace, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        self.survey = None;
        self.spec = None;
        self.which = None;
        self.dirty = true;
        let (tx, rx) = mpsc::channel();
        let (ws, file, at, mdl) = (ws.clone(), self.file.clone(), self.at.clone(), mdl.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Survey::new(&ws, &file, &at, &mdl));
        });
        self.loading = Some(rx);
    }

    fn take(&mut self, which: usize) {
        self.which = Some(which);
        self.spec = self.survey.as_ref().and_then(|s| s.suggest(which));
        self.shown = self.spec.as_ref().map_or(0.0, |s| s.high);
        self.was = self.spec.clone();
        self.correct = None;
        self.playing = None;
        self.changed();
    }

    fn changed(&mut self) {
        self.sorted = None;
        self.dirty = true;
    }

    fn update(&mut self, ctx: &egui::Context, mdl: &Mdl, view: &mut Viewport) {
        view.picking = true;
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(s) => {
                    self.loading = None;
                    let named = rise::find_named(&s, mdl, &std::mem::take(&mut self.choose));
                    let first = s.found.iter().position(|f| f.rig.is_none());
                    let any = named.or(first).or((!s.found.is_empty()).then_some(0));
                    self.survey = Some(s);
                    if let Some(i) = any {
                        self.take(i);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.message = Some((false, "Reading the meshes stopped unexpectedly.".into()));
                }
            }
        }
        if let Some(p) = view.picked.take() {
            self.picked(&p, mdl, view);
        }
        if self.loads != view.loads {
            self.loads = view.loads;
            self.dirty = true;
        }
        if let (Some(start), Some(s)) = (self.playing, &self.spec) {
            // Up and down as fast as in the game, with a second's rest at each end.
            let (way, now) = (s.seconds.max(0.1), ctx.input(|i| i.time));
            let t = (now - start) % (2.0 * way + 2.0);
            let up = if t < way + 1.0 {
                t / way
            } else {
                (2.0 * way + 1.0 - t) / way
            };
            self.shown = s.low + (s.high - s.low) * up.clamp(0.0, 1.0);
            self.dirty = true;
            ctx.request_repaint();
        }
        if self.dirty {
            self.draw(ctx, mdl, view);
        }
    }

    fn picked(&mut self, p: &crate::viewport::Pick, mdl: &Mdl, view: &Viewport) {
        let (Some(s), Some(sc)) = (&mut self.survey, view.scene()) else {
            return;
        };
        let Some(part) = sc.parts.get(p.part) else {
            return;
        };
        let Some(node) = twin(mdl, sc.lod, part.node, 0) else {
            self.message = Some((
                false,
                "That part is only in this LOD. Switch to LOD 0 and click it there.".into(),
            ));
            return;
        };
        let spot = p.point.map(f64::from);
        if let (Some(how), Some(spec)) = (self.correct, &mut self.spec) {
            match how {
                Correct::Joint(i) => {
                    let mut at = s.joint_at(node, spot);
                    let l = &mut spec.linkage;
                    if l.kind == Kind::Diamond && i < 2 {
                        // Its two halves mirror each other: keep to the one it has.
                        let side = (l.elbow[0] - l.head[0]).signum();
                        at[0] = l.head[0] + side * (at[0] - l.head[0]).abs();
                    }
                    *[&mut l.hinge, &mut l.elbow, &mut l.head][i] = at;
                    spec.fit(s.wire);
                    self.correct = Some(Correct::Joint((i + 1) % 3));
                    self.message = None;
                }
                Correct::Piece(bone) => match s.piece_at(node, spot) {
                    Some(area) => {
                        spec.fixed.push((area, bone));
                        self.message = None;
                    }
                    None => self.message = Some((false, "There is no piece there.".into())),
                },
            }
            self.changed();
            return;
        }
        match s.at_spot(mdl, node, spot) {
            Ok(i) => {
                self.message = None;
                self.notes.clear();
                if self.which != Some(i) {
                    self.take(i);
                }
            }
            // Clicking about on the vehicle is no mistake once there is one.
            Err(_) if self.spec.is_some() => {}
            Err(e) => self.message = Some((false, e)),
        }
    }

    /// Show the wire, and the pantograph with its head at the height chosen.
    fn draw(&mut self, ctx: &egui::Context, mdl: &Mdl, view: &mut Viewport) {
        let Some(sv) = &self.survey else {
            self.dirty = false;
            view.set_well_preview(None);
            view.set_extras(&[]);
            return;
        };
        let Some(lod) = view.scene().map(|s| s.lod) else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        };
        self.dirty = false;
        let ends = sv.model.bounds(0).unwrap_or(([-5.0; 3], [5.0; 3]));
        let mut extras = vec![wire_extra(sv.wire, ends.0[0] - 2.0, ends.1[0] + 2.0)];
        let mut preview = None;
        let stiff = self
            .spec
            .as_ref()
            .filter(|s| !matches!(s.state, State::Animated { .. }));
        if let Some(spec) = stiff {
            if self.sorted.as_ref().is_none_or(|(l, _)| *l != lod) {
                self.sorted = Some((lod, rise::sorted(&sv.model, mdl, spec, lod)));
            }
            let sorted = &self.sorted.as_ref().expect("just set").1;
            if let Some(from_side) = self.look.take() {
                let l = &spec.linkage;
                let x = (l.elbow[0] + l.head[0]) / 2.0;
                let z = (l.hinge[1] + l.contact) / 2.0;
                let size = (l.contact - l.hinge[1]).max(1.0) * 1.8;
                view.look_at([x, 0.0, z], size, from_side);
            }
            let as_it_is = spec.linkage.contact;
            let shown = if self.correct.is_some() {
                as_it_is
            } else {
                self.shown
            };
            // With joints that don't work it is drawn as it is, so they can be mended.
            let z = [shown, as_it_is]
                .into_iter()
                .find(|z| spec.linkage.pose(*z).is_some());
            let posed = z.and_then(|z| rise::posed(&sv.model, mdl, spec, sorted, lod, z));
            if let Some((parts, bones)) = posed {
                if self.correct.is_some() {
                    for (bone, triangles) in bones {
                        let twin = match bone {
                            Bone::Lower2 => Bone::Lower,
                            Bone::Upper2 => Bone::Upper,
                            b => b,
                        };
                        if let Some((_, _, color)) = PARTS.iter().find(|p| p.0 == twin) {
                            extras.push(Extra {
                                triangles,
                                color: *color,
                                alpha: 0.75,
                            });
                        }
                    }
                }
                preview = Some(WellPreview {
                    lod,
                    parts,
                    own: None,
                });
            }
            if let Some(how) = self.correct {
                for (i, j) in joints(spec, as_it_is).into_iter().enumerate() {
                    let next = how == Correct::Joint(i);
                    let (y, r) = if next { (0.5, 0.03) } else { (0.35, 0.02) };
                    extras.push(Extra {
                        triangles: block([j[0] - r, -y, j[1] - r], [j[0] + r, y, j[1] + r]),
                        color: if next {
                            theme::p().warn
                        } else {
                            theme::p().err
                        },
                        alpha: 1.0,
                    });
                }
            }
        }
        view.set_well_preview(preview);
        view.set_extras(&extras);
        ctx.request_repaint();
    }

    fn save(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> PantoEvent {
        let (Some(sv), Some(spec)) = (&self.survey, &self.spec) else {
            return PantoEvent::None;
        };
        crashlog::action(format!(
            "pantograph: {} {:?} from {} to {} m, moves {}, {:?}",
            self.file.display(),
            spec.linkage,
            spec.low,
            spec.high,
            spec.moves,
            spec.when
        ));
        let r = rise::plan(ws, &self.file, &self.at, mdl, &sv.model, spec, sv.wire).and_then(|c| {
            let notes = c.notes.clone();
            let done = c.commit(&self.file, &mdl.file.src, &backup, protected)?;
            Ok((done, notes))
        });
        match r {
            Ok((done, notes)) => {
                // Come back to it once the model is read again.
                let nodes = mdl.nodes(0);
                self.choose = spec
                    .nodes
                    .iter()
                    .map(|i| tpf3_formats::parts::leaf(&nodes[*i].node_path).to_string())
                    .collect();
                if spec.area.is_some() {
                    self.choose = (1..=9).map(|n| format!("pantograph{n}")).collect();
                }
                self.message = Some((
                    true,
                    format!("{}. Undo is in the status bar.", done.message),
                ));
                self.notes = notes;
                PantoEvent::Written(done)
            }
            Err(e) => {
                crashlog::action(format!("pantograph failed: {e}"));
                self.notes.clear();
                self.message = Some((false, format!("Nothing was changed: {e}.")));
                PantoEvent::None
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
    ) -> PantoEvent {
        if mdl.file.src != self.mdl_src {
            self.load(ws, mdl);
        }
        let ctx = ui.ctx().clone();
        self.update(&ctx, mdl, view);
        let mut open = true;
        let mut ev = PantoEvent::None;
        egui::Panel::right("pantograph-panel")
            .resizable(true)
            .default_size(370.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Pantograph, "Pantographs");
                clear_of_scroll_bar(ui);
                let mut save = false;
                egui::Panel::bottom("pantograph-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| save = self.foot(ui, mdl));
                egui::ScrollArea::vertical()
                    .id_salt("pantograph-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        if self.loading.is_some() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Reading the meshes…");
                            });
                            return;
                        }
                        if self.correct.is_some() {
                            self.correcting(ui);
                            return;
                        }
                        if self.choice(ui) {
                            ev = PantoEvent::Add;
                        }
                        self.movement(ui);
                    });
                if save {
                    ev = self.save(ws, mdl, protected, backup);
                }
            });
        if !open && matches!(ev, PantoEvent::None) {
            ev = PantoEvent::Close;
        }
        ev
    }

    /// The bottom of the panel: what's wrong, and the button. True if clicked.
    fn foot(&mut self, ui: &mut egui::Ui, mdl: &Mdl) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some((ok, m)) = &self.message {
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
        for n in &self.notes {
            ui.label(RichText::new(format!("• {n}")).small());
        }
        let Some(spec) = &self.spec else {
            return false;
        };
        let trouble = spec.trouble();
        if let Some(t) = &trouble {
            ui.colored_label(theme::p().warn, t);
        }
        if self.correct.is_none() && !matches!(spec.state, State::Animated { .. }) {
            if let Some(id) = other_mod(mdl, spec) {
                ui.label(
                    RichText::new(format!("Its mesh is in \"{id}\". Splitting it saves a copy in your mod, so ask that mod's author before you publish yours."))
                        .small()
                        .color(theme::p().warn),
                );
            }
        }
        if self.correct.is_some() {
            if theme::wide_primary(ui, "Done correcting", trouble.is_none()).clicked() {
                self.correct = None;
                self.shown = spec.high;
                self.dirty = true;
            }
            return false;
        }
        let label = match (spec.rig, spec.moves) {
            (Some(_), _) => "Save the changes",
            (None, true) => "Make it rise and lower",
            (None, false) => "Set it to this height",
        };
        let new = spec.rig.is_none_or(|r| r.is_old()) || self.was != self.spec;
        if spec.moves && !matches!(spec.state, State::Animated { .. }) {
            self.try_it(ui);
        }
        theme::wide_primary(ui, label, trouble.is_none() && new)
            .on_hover_text("Saves the pantograph's parts as new files in this mod. The original meshes stay as they are, and Undo is in the status bar.")
            .clicked()
    }

    /// Down to up by hand, or by itself.
    fn try_it(&mut self, ui: &mut egui::Ui) {
        let Some(spec) = &self.spec else { return };
        let (low, high) = (spec.low, spec.high.max(spec.low + 0.01));
        ui.horizontal(|ui| {
            theme::section_label(ui, "Try it");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                dim(ui, format!("head at {:.2} m", self.shown));
            });
        });
        ui.horizontal(|ui| {
            ui.label("Down");
            ui.spacing_mut().slider_width = (ui.available_width() - 110.0).max(40.0);
            let r = ui.add(egui::Slider::new(&mut self.shown, low..=high).show_value(false));
            if r.dragged() || (r.changed() && self.playing.is_none()) {
                self.playing = None;
                self.dirty = true;
            }
            ui.label("Up");
            let playing = self.playing.is_some();
            if theme::button(ui, if playing { "Stop" } else { "Play" }).clicked() {
                self.playing = (!playing).then(|| ui.input(|i| i.time));
            }
        });
        ui.add_space(4.0);
    }

    /// The list of pantographs. True if another is to be added.
    fn choice(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(s) = &self.survey else { return false };
        step(ui, "Pantograph");
        if s.found.is_empty() {
            dim(
                ui,
                "No part of this model is named as a pantograph. Click its arm in the 3D view.",
            );
        }
        let mut take = None;
        for (i, f) in s.found.iter().enumerate() {
            let x = (f.lo[0] + f.hi[0]) / 2.0;
            let place = if x.abs() < 0.3 {
                "In the middle".to_string()
            } else {
                let way = if x > 0.0 { "in front of" } else { "behind" };
                format!("{:.1} m {way} the middle", x.abs())
            };
            let state = match (f.rig, &f.state) {
                (Some(r), _) if r.moves => "rises and lowers",
                (Some(_), _) => "stays up",
                (_, State::Animated { .. }) => "has an animation",
                _ => "not set up",
            };
            if theme::noted_row(ui, &place, state, self.which == Some(i)).clicked() {
                take = Some(i);
            }
        }
        if let Some(i) = take {
            self.message = None;
            self.notes.clear();
            self.take(i);
            self.look = Some(false);
        }
        if self.which.is_some() && self.spec.is_none() {
            ui.colored_label(theme::p().warn, "Its arms can't be made out in its mesh.");
        }
        theme::button(ui, "Add one from another vehicle…")
            .on_hover_text("Opens the Pantograph tab of Add or remove parts")
            .clicked()
    }

    fn movement(&mut self, ui: &mut egui::Ui) {
        let (Some(spec), Some(sv)) = (&mut self.spec, &self.survey) else {
            return;
        };
        let wire = sv.wire;
        let was = spec.clone();
        step(ui, "In game");
        let animated = matches!(spec.state, State::Animated { .. });
        if animated {
            dim(ui, format!("Its own animation takes its head from {:.2} to {:.2} m. The vehicle gets a script that plays it by the height of the wire.", spec.low, spec.high));
        } else {
            let ways = ["Rises and lowers", "Stays up"];
            if let Some(i) = theme::segments(ui, "moves", &ways, usize::from(!spec.moves)) {
                spec.moves = i == 0;
            }
            dim(
                ui,
                if spec.moves {
                    "Up under a wire, folded where there is none."
                } else {
                    "Always up, with no script."
                },
            );
        }
        if spec.moves {
            let now = When::ALL.iter().position(|w| *w == spec.when).unwrap_or(0);
            let pick = form_row(ui, "Up when", "Which way the vehicle has to run for it to be raised. Vehicles with two often raise only the rear one.", |ui| {
                theme::segments(ui, "when", &["Always", "Forward", "Backward"], now)
            });
            if let Some(i) = pick {
                spec.when = When::ALL[i];
            }
            if !animated {
                form_row(ui, "Takes", "How long it is from folded to raised, and back. It moves like this when the vehicle changes direction. Where the wire begins or ends it goes by distance instead.", |ui| {
                    numbers(ui, &mut [("", &mut spec.seconds, 0.02, 0.3..=8.0, " s")])
                });
            }
            let most = SPARKS.len() - 1;
            let now = SPARKS
                .iter()
                .position(|(_, n)| spec.sparks <= *n + 0.01)
                .unwrap_or(most);
            let names = SPARKS.map(|(name, _)| name);
            let hint = "Short flashes where its head touches the wire while the vehicle runs, more of them at speed and in rain. The 3D view doesn't show them.";
            if let Some(i) = form_row(ui, "Sparks", hint, |ui| {
                theme::segments(ui, "sparks", &names, now)
            }) {
                spec.sparks = SPARKS[i].1;
            }
            if spec.rig.is_some_and(|r| r.is_old()) {
                let t = "Saved by an earlier version. Save it again for the faster movement, the better fit to the wire, and sparks that follow the weather.";
                ui.colored_label(theme::p().warn, t);
            }
        }

        step(ui, "Wire");
        let source = if wire.from_game {
            "Read from the game's own track."
        } else {
            "The usual height: the game folder isn't set in Settings."
        };
        let off = spec
            .high
            .min(if spec.moves { wire.contact } else { f64::MAX })
            - wire.contact;
        let (good, text) = if off.abs() < 0.005 {
            (
                true,
                format!(
                    "Raised, its head touches the wire, {:.2} m above the rails.",
                    wire.contact
                ),
            )
        } else if off > 0.0 {
            (
                false,
                format!("Raised, its head goes {off:.2} m past the wire."),
            )
        } else {
            (
                false,
                format!("Raised, its head stops {:.2} m below the wire.", -off),
            )
        };
        ui.colored_label(if good { theme::p().ok } else { theme::p().warn }, text)
            .on_hover_text(format!(
                "{source} The yellow line in the 3D view is the wire."
            ));
        if spec.rig.is_some_and(|r| r.moves && !r.complete) {
            ui.colored_label(theme::p().warn, format!("Editor 0.5.44 saved this one standing at {:.2} m when nothing moves it. Save it again to put it on the wire.", spec.linkage.contact));
        }
        if !animated {
            if !good && theme::button(ui, "Match the wire").clicked() {
                spec.fit(wire);
            }
            ui.collapsing("Other heights", |ui| {
                form_row(ui, "Raised", "Top of its head above the rails", |ui| {
                    numbers(ui, &mut [("", &mut spec.high, 0.005, 1.0..=12.0, " m")])
                });
                if spec.moves {
                    form_row(ui, "Lowered", "Top of its head above the rails", |ui| {
                        numbers(ui, &mut [("", &mut spec.low, 0.005, 1.0..=12.0, " m")])
                    });
                }
            });
        }
        if *spec != was {
            self.message = None;
            if spec.high != was.high || !spec.moves {
                self.shown = spec.high;
                self.playing = None;
            } else if spec.low != was.low {
                self.shown = spec.low;
                self.playing = None;
            }
            self.dirty = true;
        }

        if !animated {
            step(ui, "Arms and head");
            let kind = match spec.linkage.kind {
                Kind::OneArm => "one arm",
                Kind::Diamond => "a diamond",
            };
            dim(ui, format!("Taken for {kind}. If something comes apart or turns on the wrong spot, correct it."));
            if theme::button(ui, "Correct the arms…").clicked() {
                self.correct = Some(Correct::Joint(0));
                self.playing = None;
                self.look = Some(true);
                self.dirty = true;
                self.message = None;
            }
        }
    }

    /// Joints and pieces, set by clicking them in the 3D view.
    fn correcting(&mut self, ui: &mut egui::Ui) {
        let (Some(how), Some(spec), Some(sv)) = (self.correct, &mut self.spec, &self.survey) else {
            return;
        };
        let was = spec.clone();
        let mut now = how;
        step(ui, "Correct the arms");
        dim(
            ui,
            "Shown as it stands in the model, so its head may be off the wire here.",
        );
        let l = &mut spec.linkage;
        let pick = form_row(
            ui,
            "Shape",
            "A diamond has two arms on each side of the head",
            |ui| {
                theme::segments(
                    ui,
                    "kind",
                    &["One arm", "Diamond"],
                    usize::from(l.kind == Kind::Diamond),
                )
            },
        );
        if let Some(i) = pick {
            l.kind = [Kind::OneArm, Kind::Diamond][i];
        }
        let pieces = usize::from(matches!(how, Correct::Piece(_)));
        ui.add_space(4.0);
        if let Some(i) = theme::segments(ui, "what", &["Joints", "Pieces"], pieces) {
            now = [Correct::Joint(0), Correct::Piece(Bone::Lower)][i];
        }
        match now {
            Correct::Joint(at) => {
                dim(ui, "Choose a joint, then click the pin it turns on.");
                for (i, (name, hint)) in [
                    ("Hinge", "lower arm on the base"),
                    ("Elbow", "between the two arms"),
                    ("Head", "head on the upper arm"),
                ]
                .into_iter()
                .enumerate()
                {
                    if theme::noted_row(ui, name, hint, at == i).clicked() {
                        now = Correct::Joint(i);
                    }
                }
                let p = match at {
                    0 => &mut l.hinge,
                    1 => &mut l.elbow,
                    _ => &mut l.head,
                };
                form_row(
                    ui,
                    "Fine-tune",
                    "The place of the joint chosen above",
                    |ui| {
                        let [x, z] = p;
                        numbers(
                            ui,
                            &mut [
                                ("along  ", x, 0.002, -200.0..=200.0, " m"),
                                ("height  ", z, 0.002, 0.0..=12.0, " m"),
                            ],
                        )
                    },
                );
            }
            Correct::Piece(to) => {
                dim(
                    ui,
                    "Choose a part, then click the pieces that belong to it.",
                );
                for (bone, name, color) in PARTS {
                    let there = !matches!(bone, Bone::Rod | Bone::Rod2)
                        || l.rods[usize::from(bone == Bone::Rod2)].is_some();
                    if !there {
                        continue;
                    }
                    let r = theme::noted_row(ui, name, "", to == bone);
                    let c = r.rect.right_center() - egui::vec2(16.0, 0.0);
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(c, egui::vec2(14.0, 14.0)),
                        2.0,
                        color,
                    );
                    if r.clicked() {
                        now = Correct::Piece(bone);
                    }
                }
                if !spec.fixed.is_empty() && theme::button(ui, "Take back the last piece").clicked()
                {
                    spec.fixed.pop();
                }
            }
        }
        ui.add_space(4.0);
        if theme::button(ui, "Start over")
            .on_hover_text("Goes back to the joints and pieces the editor found")
            .clicked()
        {
            if let Some(s) = self.which.and_then(|i| sv.suggest(i)) {
                spec.linkage = s.linkage;
                spec.fixed.clear();
            }
        }
        if spec.linkage != was.linkage {
            spec.fit(sv.wire);
        }
        let redo = *spec != was;
        if redo || now != how {
            self.correct = Some(now);
            self.message = None;
            self.dirty = true;
        }
        if redo {
            self.changed();
        }
    }
}

/// Where its joints are with the head at `z`.
fn joints(spec: &Spec, z: f64) -> Vec<[f64; 2]> {
    let l = &spec.linkage;
    let pose = l.pose(z).unwrap_or_default();
    let at = |bone: Bone, p: [f64; 2]| {
        let m = pose.iter().find(|(b, _)| *b == bone).map(|(_, m)| m);
        m.map_or(p, |m| {
            let q = tpf3_formats::parts::apply(m, [p[0], 0.0, p[1]]);
            [q[0], q[2]]
        })
    };
    let mut out = vec![l.hinge, at(Bone::Lower, l.elbow), at(Bone::Head, l.head)];
    if l.kind == Kind::Diamond {
        for p in [out[0], out[1]] {
            out.push([2.0 * l.head[0] - p[0], p[1]]);
        }
    }
    out
}

/// The other mod its mesh is in, if it is in one.
fn other_mod(mdl: &Mdl, spec: &Spec) -> Option<String> {
    let nodes = mdl.nodes(0);
    let all: Vec<usize> = spec
        .nodes
        .iter()
        .flat_map(|i| tpf3_formats::parts::subtree(&nodes, *i))
        .collect();
    mdl.placed_nodes(0)
        .iter()
        .filter(|n| all.contains(&n.node))
        .find_map(|n| match ResPath::parse(&n.mesh).ok()?.scope {
            Scope::Mod(id) => Some(id),
            _ => None,
        })
}
