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
    /// Height of its head in the preview.
    shown: f64,
    /// When the movement began playing.
    playing: Option<f64>,
    colours: bool,
    /// The view needs drawing again.
    dirty: bool,
    /// The scene that was drawn on.
    loads: u64,
    message: Option<(bool, String)>,
    notes: Vec<String>,
}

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
            colours: true,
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
        self.spec = self
            .survey
            .as_ref()
            .filter(|s| s.found[which].state != State::Done)
            .and_then(|s| s.suggest(which));
        self.shown = self.spec.as_ref().map_or(0.0, |s| s.high);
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
                    let first = s.found.iter().position(|f| f.state != State::Done);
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
            // Up in four seconds, down in four, with a second's rest at each end.
            let t = (ctx.input(|i| i.time) - start) % 10.0;
            let up = if t < 5.0 { t / 4.0 } else { (9.0 - t) / 4.0 };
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
        match s.at_spot(mdl, node, p.point.map(f64::from)) {
            Ok(i) => {
                self.message = None;
                self.notes.clear();
                if self.which != Some(i) {
                    self.take(i);
                }
            }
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
            // With joints that don't work it is drawn as it is, so they can be mended.
            let z = [self.shown, spec.linkage.contact]
                .into_iter()
                .find(|z| spec.linkage.pose(*z).is_some());
            let posed = z.and_then(|z| rise::posed(&sv.model, mdl, spec, sorted, lod, z));
            if let Some((parts, bones)) = posed {
                if self.colours {
                    for (color, which) in [
                        (LOWER, [Bone::Lower, Bone::Lower2]),
                        (UPPER, [Bone::Upper, Bone::Upper2]),
                        (HEAD, [Bone::Head; 2]),
                    ] {
                        let mut triangles = bones.get(&which[0]).cloned().unwrap_or_default();
                        if which[1] != which[0] {
                            triangles.extend(bones.get(&which[1]).into_iter().flatten());
                        }
                        extras.push(Extra {
                            triangles,
                            color,
                            alpha: 0.75,
                        });
                    }
                }
                preview = Some(WellPreview {
                    lod,
                    parts,
                    own: None,
                });
            }
            for j in joints(spec, z.unwrap_or(spec.linkage.contact)) {
                let y = view.scene().map_or(0.0, |_| 0.35);
                extras.push(Extra {
                    triangles: block(
                        [j[0] - 0.02, -y, j[1] - 0.02],
                        [j[0] + 0.02, y, j[1] + 0.02],
                    ),
                    color: theme::p().err,
                    alpha: 1.0,
                });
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
                        if self.choice(ui) {
                            ev = PantoEvent::Add;
                        }
                        self.movement(ui);
                        self.joints(ui);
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
        if !matches!(spec.state, State::Animated { .. }) {
            if let Some(id) = other_mod(mdl, spec) {
                ui.label(
                    RichText::new(format!("Its mesh is in \"{id}\". Splitting it saves a copy in your mod, so ask that mod's author before you publish yours."))
                        .small()
                        .color(theme::p().warn),
                );
            }
        }
        let label = if spec.moves {
            "Make it rise and lower"
        } else {
            "Set it to this height"
        };
        theme::wide_primary(ui, label, trouble.is_none())
            .on_hover_text("Saves the pantograph's parts as new files in this mod. The original meshes stay as they are, and Undo is in the status bar.")
            .clicked()
    }

    /// The list of pantographs. True if another is to be added.
    fn choice(&mut self, ui: &mut egui::Ui) -> bool {
        step(ui, "1  Choose the pantograph");
        let Some(s) = &self.survey else { return false };
        dim(
            ui,
            if s.found.is_empty() {
                "No part of this model is named as a pantograph. Click its arm in the 3D view."
            } else {
                "Choose one here, or click its arm in the 3D view."
            },
        );
        let mut take = None;
        for (i, f) in s.found.iter().enumerate() {
            let x = (f.lo[0] + f.hi[0]) / 2.0;
            let place = if x.abs() < 0.3 {
                "In the middle".to_string()
            } else {
                let way = if x > 0.0 { "in front of" } else { "behind" };
                format!("{:.1} m {way} the middle", x.abs())
            };
            let state = match f.state {
                State::Stiff => "stiff",
                State::Animated { .. } => "has an animation",
                State::Done => "rises and lowers",
            };
            if theme::noted_row(ui, &place, state, self.which == Some(i)).clicked() {
                take = Some(i);
            }
        }
        if let Some(i) = take {
            self.message = None;
            self.notes.clear();
            self.take(i);
        }
        let done = self
            .which
            .and_then(|i| self.survey.as_ref()?.found.get(i))
            .is_some_and(|f| f.state == State::Done);
        if done {
            dim(ui, "It rises and lowers already. To change how, undo that, or edit the numbers that begin with pantograph in Tools › Model details, All values.");
        } else if self.which.is_some() && self.spec.is_none() {
            ui.colored_label(theme::p().warn, "Its arms can't be made out in its mesh.");
        }
        ui.add_space(4.0);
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
        step(ui, "2  How it works in game");
        let animated = matches!(spec.state, State::Animated { .. });
        if animated {
            dim(ui, format!("Its parts have an animation that takes its head from {:.2} to {:.2} m. The vehicle gets a script that plays it by the height of the wire.", spec.low, spec.high));
        } else {
            let ways = ["Rises and lowers", "Stays up"];
            if let Some(i) = theme::segments(ui, "moves", &ways, usize::from(!spec.moves)) {
                spec.moves = i == 0;
            }
            dim(
                ui,
                if spec.moves {
                    "Folded where there is no wire. Under one it rises to it, over the first 20 m."
                } else {
                    "One fixed shape, with its head at the height below. Adds no script."
                },
            );
        }
        let source = if wire.from_game {
            "read from the game's own track"
        } else {
            "the usual height, as the game folder isn't set in Settings"
        };
        let off = spec
            .high
            .min(if spec.moves { wire.contact } else { f64::MAX })
            - wire.contact;
        let fit = if off.abs() < 0.005 {
            "touches the wire".to_string()
        } else if off > 0.0 {
            format!("goes {off:.2} m past the wire")
        } else {
            format!("stops {:.2} m below the wire", -off)
        };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                if off.abs() < 0.005 { theme::p().ok } else { theme::p().warn },
                format!("Raised, it {fit}."),
            )
            .on_hover_text(format!(
                "The underside of the wire is {:.3} m above the rails ({source}). It's the yellow line in the 3D view.",
                wire.contact
            ));
        });
        if !animated {
            form_row(ui, "Raised", "Top of its head above the rails", |ui| {
                numbers(ui, &mut [("", &mut spec.high, 0.005, 1.0..=12.0, " m")])
            });
            if spec.moves {
                form_row(ui, "Lowered", "Top of its head above the rails", |ui| {
                    numbers(ui, &mut [("", &mut spec.low, 0.005, 1.0..=12.0, " m")])
                });
            }
            if theme::button(ui, "Match the wire")
                .on_hover_text("Raised to the wire and lowered as far as its arms fold")
                .clicked()
            {
                spec.fit(wire);
            }
        }
        if spec.moves {
            let now = When::ALL.iter().position(|w| *w == spec.when).unwrap_or(0);
            let pick = form_row(ui, "Used", "Which way the vehicle has to run for it to be raised. Vehicles with two often raise only the rear one.", |ui| {
                theme::segments(ui, "when", &["Both ways", "Forward", "Backward"], now)
            });
            if let Some(i) = pick {
                spec.when = When::ALL[i];
            }
        }
        if !animated {
            let mut dirty = false;
            if spec.moves {
                form_row(
                    ui,
                    "Preview",
                    "Only for looking: what it does in game is set above",
                    |ui| {
                        let playing = self.playing.is_some();
                        if theme::button(ui, if playing { "Stop" } else { "Play" }).clicked() {
                            self.playing = (!playing).then(|| ui.input(|i| i.time));
                        }
                        ui.spacing_mut().slider_width = (ui.available_width() - 86.0).max(40.0);
                        let r = ui.add(
                            egui::Slider::new(
                                &mut self.shown,
                                spec.low..=spec.high.max(spec.low + 0.01),
                            )
                            .suffix(" m")
                            .fixed_decimals(2),
                        );
                        // It rounds what it shows, which counts as a change too.
                        let held = r.contains_pointer() && ui.input(|i| i.pointer.any_down());
                        if r.changed() && (held || self.playing.is_none()) {
                            self.playing = None;
                            dirty = true;
                        }
                    },
                );
            }
            dirty |= ui
                .checkbox(&mut self.colours, "Colour its parts")
                .on_hover_text("Lower arm blue, upper arm orange, head green")
                .changed();
            self.dirty |= dirty;
        }
        if *spec != was {
            self.message = None;
            if spec.high != was.high || !spec.moves {
                self.shown = spec.high;
                self.playing = None;
            } else if spec.low != was.low {
                self.shown = spec.low;
            }
            self.dirty = true;
        }
    }

    fn joints(&mut self, ui: &mut egui::Ui) {
        let Some(spec) = &mut self.spec else { return };
        if matches!(spec.state, State::Animated { .. }) {
            return;
        }
        let was = spec.linkage;
        step(ui, "3  Check its joints");
        dim(ui, "Found from its shape, and marked red in the 3D view. If a part moves the wrong way, move its joint onto the hinge it should turn on.");
        let l = &mut spec.linkage;
        let kinds = ["One arm", "Diamond"];
        let pick = form_row(
            ui,
            "Shape",
            "A diamond has two arms on each side of the head",
            |ui| theme::segments(ui, "kind", &kinds, usize::from(l.kind == Kind::Diamond)),
        );
        if let Some(i) = pick {
            l.kind = [Kind::OneArm, Kind::Diamond][i];
        }
        for (name, hint, p) in [
            (
                "Hinge",
                "Where the lower arm turns on the base",
                &mut l.hinge,
            ),
            ("Elbow", "Where the lower and upper arm meet", &mut l.elbow),
            ("Head", "Where the upper arm holds the head", &mut l.head),
        ] {
            form_row(ui, name, hint, |ui| {
                let [x, z] = p;
                numbers(
                    ui,
                    &mut [
                        ("along  ", x, 0.005, -200.0..=200.0, " m"),
                        ("height  ", z, 0.005, 0.0..=12.0, " m"),
                    ],
                )
            });
        }
        if *l != was {
            self.message = None;
            // Shown as it was modelled, where the joints are easiest to place.
            self.shown = l.contact;
            self.playing = None;
            if let Some(s) = &self.survey {
                spec.fit(s.wire);
            }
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
