//! The Lights panel: add a light on its own, change the ones the model has, and light
//! the inside.
//!
//! The 3D view shows them as they will be, lamp, colour and what they shine on. The work
//! itself is in [`tpf3_formats::lights`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, Color32, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::lights::{
    self, Aim, Beam, BeamKind, Face, Item, Light, Pictures, Preset, Shape, Style, Surface, Takes,
    When, ALL_DAY, COOL, RED, WARM, WHEN_DARK,
};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::parts::{apply, leaf};
use tpf3_formats::path::Resolved;
use tpf3_formats::scene::LightKind;
use tpf3_formats::workspace::Workspace;

use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::{Extra, Handle, LitPreview, Pick, SpliceBox, Viewport};

pub enum LightEvent {
    None,
    Close,
    Saved(Done),
}

pub struct LightsWindow {
    pub file: PathBuf,
    at: Resolved,
    mdl_src: String,
    loading: Option<Receiver<(Vec<Item>, Vec<Surface>)>>,
    items: Vec<Item>,
    /// Lights of the model that go when it's saved.
    removed: Vec<Item>,
    surfaces: Vec<Surface>,
    train: bool,
    chosen: Option<usize>,
    /// The next click on the model puts the chosen light there.
    placing: bool,
    pictures: Pictures,
    /// Scroll the list to the chosen light, as it wasn't chosen there.
    reveal: bool,
    /// The 3D view has to be told again.
    dirty: bool,
    loads: u64,
    message: Option<(bool, String)>,
    notes: Vec<String>,
}

fn dim(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::p().text_dim)).wrap());
}

/// Row of a choice whose `now` may be none of them.
fn choose<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    salt: &str,
    name: &str,
    hint: &str,
    options: &[(T, &str)],
    now: &mut T,
) {
    let names: Vec<&str> = options.iter().map(|o| o.1).collect();
    let here = options.iter().position(|o| o.0 == *now);
    let pick = form_row(ui, name, hint, |ui| {
        theme::segments(ui, salt, &names, here.unwrap_or(usize::MAX))
    });
    if let Some(i) = pick {
        *now = options[i].0.clone();
    }
}

fn aim_row(ui: &mut egui::Ui, name: &str, hint: &str, a: &mut Aim) {
    form_row(ui, name, hint, |ui| {
        numbers(
            ui,
            &mut [
                ("turn  ", &mut a.turn, 0.5, -180.0..=180.0, "°"),
                ("tilt  ", &mut a.tilt, 0.5, -90.0..=90.0, "°"),
            ],
        )
    });
}

/// Where a light is, for the list.
fn place_of(l: &Light) -> String {
    if l.beam.is_some_and(|b| b.inside) {
        return "inside".into();
    }
    match &l.when {
        When::Leading if l.aim.way()[0] < -0.3 => "back, leading".into(),
        When::Leading => "front, leading".into(),
        When::Trailing if l.aim.way()[0] < -0.3 => "back, last".into(),
        When::Trailing => "front, last".into(),
        When::Always => {
            let what = match l.kind() {
                LightKind::Head if l.beam.is_some() => "beam",
                LightKind::Tail => "red",
                LightKind::Interior => "inside",
                _ => "always lit",
            };
            format!("{what}, x {:.1}", l.at[0])
        }
        w => w.label().to_string(),
    }
}

impl LightsWindow {
    pub fn new(ws: &Workspace, file: PathBuf, at: Resolved, mdl: &Mdl) -> Self {
        let mut w = LightsWindow {
            file,
            at,
            mdl_src: String::new(),
            loading: None,
            items: Vec::new(),
            removed: Vec::new(),
            surfaces: Vec::new(),
            train: lights::is_train(mdl),
            chosen: None,
            placing: false,
            reveal: false,
            pictures: Pictures::default(),
            dirty: true,
            loads: 0,
            message: None,
            notes: Vec::new(),
        };
        w.load(ws, mdl);
        w
    }

    /// Read the lights' meshes and materials, off the UI thread.
    fn load(&mut self, ws: &Workspace, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        self.train = lights::is_train(mdl);
        self.items.clear();
        self.removed.clear();
        self.surfaces.clear();
        self.chosen = None;
        self.placing = false;
        self.dirty = true;
        let (tx, rx) = mpsc::channel();
        let (ws, file, at, mdl) = (ws.clone(), self.file.clone(), self.at.clone(), mdl.clone());
        std::thread::spawn(move || {
            let items = lights::survey(&ws, &file, &at, &mdl);
            let _ = tx.send((items, lights::surfaces(&ws, &file, &at, &mdl)));
        });
        self.loading = Some(rx);
    }

    fn changed(&self) -> bool {
        !self.removed.is_empty()
            || self.items.iter().any(Item::changed)
            || self.surfaces.iter().any(Surface::changed)
    }

    // ----- The 3D view -----

    fn update(&mut self, ctx: &egui::Context, view: &mut Viewport) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok((items, surfaces)) => {
                    (self.items, self.surfaces, self.loading) = (items, surfaces, None);
                    self.dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.message = Some((false, "Reading the lights stopped unexpectedly.".into()));
                }
            }
        }
        view.picking = true;
        if let Some(p) = view.picked.take() {
            self.picked(&p, view);
        }
        if let Some((axis, by)) = view.splice_input.take() {
            if let Some(i) = self.chosen.and_then(|i| self.items.get_mut(i)) {
                let k = axis.min(2);
                let mm = |v: f64| (v * 1000.0).round() / 1000.0;
                let was = i.light.at;
                i.light.at[k] = mm(was[k] + by);
                // A lamp slides over the surface it's on, or a rounded nose would swallow it.
                if i.light.face.is_some() && i.light.aim.way()[k].abs() < 0.7 {
                    let way = i.light.aim.way();
                    let back = way.map(|v| -v);
                    let node = i.node().map(str::to_string);
                    let deep = |at: [f64; 3]| {
                        let from = [0, 1, 2].map(|k| at[k] + way[k] * 0.5);
                        view.depth_along(from, back, node.as_deref())
                            .filter(|d| *d < 0.8)
                    };
                    if let (Some(a), Some(b)) = (deep(was), deep(i.light.at)) {
                        // A bigger step is an edge, not a curve.
                        if (a - b).abs() < 0.08 {
                            i.light.at = [0, 1, 2].map(|k| mm(i.light.at[k] + way[k] * (a - b)));
                        }
                    }
                }
                self.dirty = true;
            }
        }
        if self.loads != view.loads {
            self.loads = view.loads;
            self.dirty = true;
        }
        if view.scene().is_none() {
            // Still loading: its own clean-up would take the lights away again.
            self.dirty = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        if std::mem::take(&mut self.dirty) {
            self.draw(view);
            ctx.request_repaint();
        }
    }

    fn picked(&mut self, p: &Pick, view: &Viewport) {
        let Some(sc) = view.scene() else { return };
        let node = sc
            .parts
            .get(p.part)
            .and_then(|q| sc.nodes.get(q.node))
            .map(|n| leaf(&n.path).to_string());
        if self.placing {
            if let Some(i) = self.chosen.and_then(|i| self.items.get_mut(i)) {
                put(&mut i.light, p, i.hang.is_none());
                if i.is_new() && !node.as_ref().is_some_and(|n| n.starts_with('#')) {
                    i.hang = node;
                }
                self.placing = false;
                self.dirty = true;
            }
            return;
        }
        let spot = p.point.map(f64::from);
        let by_node = node
            .as_ref()
            .and_then(|n| self.items.iter().position(|i| i.node() == Some(n.as_str())));
        // Its housing, or a lens that isn't saved yet, by where it is.
        let near = |i: &Item| {
            let l = &i.light;
            let r = l
                .face
                .map_or(0.1, |f| f.across()[0].max(f.across()[1]) / 2.0);
            let d = (0..3).map(|k| (l.at[k] - spot[k]).powi(2)).sum::<f64>();
            d.sqrt() < r + 0.05
        };
        if let Some(i) = by_node.or_else(|| self.items.iter().position(near)) {
            self.chosen = Some(i);
            self.reveal = true;
            self.dirty = true;
        }
    }

    fn draw(&mut self, view: &mut Viewport) {
        view.set_lights(Some(LitPreview {
            shown: lights::shown(&self.items, &self.removed, &mut self.pictures),
            inside: self
                .surfaces
                .iter()
                .map(|s| (s.path.clone(), s.takes != Takes::Outside))
                .collect::<HashMap<_, _>>(),
        }));
        let Some(l) = self
            .chosen
            .and_then(|i| self.items.get(i))
            .map(|i| &i.light)
        else {
            view.splice = None;
            view.set_extras(&[]);
            return;
        };
        view.splice = Some(marks(l));
        let extras: Vec<Extra> = l
            .beam
            .iter()
            .map(|b| Extra {
                triangles: reach_of(l, b),
                color: Color32::from_rgb(255, 214, 110),
                // A tube or ball is round the whole view, and would dim it.
                alpha: if b.kind == BeamKind::Cone { 0.10 } else { 0.04 },
            })
            .collect();
        view.set_extras(&extras);
    }

    // ----- The panel -----

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        view: &mut Viewport,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> LightEvent {
        if mdl.file.src != self.mdl_src {
            self.load(ws, mdl);
        }
        let ctx = ui.ctx().clone();
        self.update(&ctx, view);
        let mut open = true;
        let mut ev = LightEvent::None;
        egui::Panel::right("lights-panel")
            .resizable(true)
            .default_size(440.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Lamp, "Lights");
                clear_of_scroll_bar(ui);
                let mut save = false;
                egui::Panel::bottom("lights-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| save = self.foot(ui));
                egui::ScrollArea::vertical()
                    .id_salt("lights-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        if self.loading.is_some() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Reading the lights…");
                            });
                            return;
                        }
                        self.list(ui, view);
                        self.one(ui, view);
                        self.inside(ui);
                    });
                if save {
                    ev = self.save(ws, mdl, protected, backup);
                }
            });
        if !open && matches!(ev, LightEvent::None) {
            ev = LightEvent::Close;
        }
        ev
    }

    fn add(&mut self, preset: Preset, view: &Viewport) {
        let (lo, hi) = view
            .bounds()
            .unwrap_or(([-5.0, -1.4, 0.0], [5.0, 1.4, 3.8]));
        let l = preset.light(lo, hi, self.train);
        // One with a face goes where it's clicked. The others have their place.
        self.placing = l.face.is_some();
        self.items.push(Item::new(l));
        self.chosen = Some(self.items.len() - 1);
        self.reveal = true;
        self.dirty = true;
        self.message = None;
    }

    fn list(&mut self, ui: &mut egui::Ui, view: &mut Viewport) {
        step(ui, "1  Add a light, or choose one");
        let mut add = None;
        for row in [
            &[Preset::Headlight, Preset::Marker, Preset::Taillight][..],
            &[Preset::Saloon, Preset::Cab][..],
        ] {
            ui.horizontal(|ui| {
                theme::button_group(ui, |ui| {
                    for p in row {
                        let about = match p {
                            Preset::Headlight => "A lamp with a beam",
                            Preset::Marker => "A small white lamp without a beam",
                            Preset::Taillight => "A red lamp without a beam",
                            Preset::Saloon => "Lights the inside along the length of the vehicle",
                            Preset::Cab => "Lights the inside around one spot",
                        };
                        if theme::button(ui, format!("+ {}", p.label()))
                            .on_hover_text(about)
                            .clicked()
                        {
                            add = Some(*p);
                        }
                    }
                });
            });
        }
        if let Some(p) = add {
            self.add(p, view);
        }
        ui.add_space(4.0);
        if self.items.is_empty() {
            dim(ui, "This model has no lights yet.");
        }
        let was = self.chosen;
        // Only as high as a few rows, so that what's below stays in reach.
        egui::ScrollArea::vertical()
            .id_salt("lights-list")
            .max_height(230.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                clear_of_scroll_bar(ui);
                for (i, item) in self.items.iter().enumerate() {
                    let side = if item.is_new() {
                        "new".to_string()
                    } else if item.changed() {
                        "changed".into()
                    } else {
                        place_of(&item.light)
                    };
                    let here = self.chosen == Some(i);
                    let row = theme::noted_row(ui, &item.light.name, &side, here);
                    if here && std::mem::take(&mut self.reveal) {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        self.chosen = (!here).then_some(i);
                    }
                }
            });
        if self.chosen != was {
            self.placing = false;
            self.dirty = true;
        }
        if !self.removed.is_empty() {
            ui.horizontal(|ui| {
                let n = self.removed.len();
                let s = if n == 1 { "" } else { "s" };
                dim(ui, format!("{n} light{s} will be removed."));
                if theme::small_button(ui, "Keep").clicked() {
                    self.items.append(&mut self.removed);
                    self.dirty = true;
                }
            });
        }
        let night = view.night();
        ui.checkbox(night, "Show it at night")
            .on_hover_text("Only darkens the 3D view. It isn't saved.");
    }

    /// The light that's chosen.
    fn one(&mut self, ui: &mut egui::Ui, view: &mut Viewport) {
        let Some(at) = self.chosen.filter(|i| *i < self.items.len()) else {
            ui.add_space(6.0);
            dim(
                ui,
                "Click a light in the list or in the 3D view to change it.",
            );
            return;
        };
        let item = &mut self.items[at];
        let was = (item.light.clone(), item.hang.clone());
        let mut placing = self.placing;
        place(ui, item, &mut placing);
        looks(ui, item);
        shines(ui, item);
        when(ui, item, self.train);
        let changed = was != (item.light.clone(), item.hang.clone());
        self.placing = placing;
        if changed {
            self.dirty = true;
            self.message = None;
        }

        ui.add_space(8.0);
        let (mut copy, mut back, mut remove, mut look) = (false, false, false, false);
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                look = theme::button(ui, "Look at it")
                    .on_hover_text("Turns the 3D view to it")
                    .clicked();
                copy = theme::button(ui, "Duplicate")
                    .on_hover_text("Adds a new light beside it with the same settings")
                    .clicked();
                if !item.is_new() && item.changed() {
                    back = theme::button(ui, "Put back")
                        .on_hover_text("As it is in the model")
                        .clicked();
                }
                remove = theme::button(ui, "Remove").clicked();
            });
        });
        if look {
            let l = &self.items[at].light;
            let size = l.face.map_or(1.5, |f| f.across()[0] * 4.0).max(0.8);
            view.look_along(l.at, l.aim, size);
        }
        if copy {
            let new = self.items[at].duplicate();
            self.items.push(new);
            self.chosen = Some(self.items.len() - 1);
            self.reveal = true;
            self.dirty = true;
        }
        if back {
            self.items[at].put_back();
            self.dirty = true;
        }
        if remove {
            let mut gone = self.items.remove(at);
            gone.put_back();
            if !gone.is_new() {
                self.removed.push(gone);
            }
            self.chosen = None;
            self.placing = false;
            self.dirty = true;
        }
    }

    /// Which materials the interior lights reach.
    fn inside(&mut self, ui: &mut egui::Ui) {
        let any = self
            .items
            .iter()
            .any(|i| i.light.beam.is_some_and(|b| b.inside));
        if !any && !self.surfaces.iter().any(|s| s.takes != Takes::Outside) {
            return;
        }
        step(ui, "What interior lights reach");
        dim(ui, "Interior lights only light materials that are set to the inside. Choose Both for one that is also on the outside.");
        if self.surfaces.is_empty() {
            ui.colored_label(
                theme::p().warn,
                "This model has no materials of its own mod that could be set.",
            );
            return;
        }
        if any && self.surfaces.iter().all(|s| s.takes == Takes::Outside) {
            ui.colored_label(
                theme::p().warn,
                "No material is set to the inside yet, so interior lights show nothing.",
            );
        }
        let guess = |s: &Surface| s.looks_inside && s.takes == Takes::Outside;
        let n = self.surfaces.iter().filter(|s| guess(s)).count();
        if n > 0
            && theme::button(ui, format!("Set the {n} that look like interiors"))
                .on_hover_text("Those whose own name, or that of their parts, has a word like interior, seat, cab or floor")
                .clicked()
        {
            for s in self.surfaces.iter_mut().filter(|s| guess(s)) {
                s.takes = Takes::Inside;
            }
            self.dirty = true;
        }
        for (i, s) in self.surfaces.iter_mut().enumerate() {
            ui.add_space(4.0);
            let name = s.path.rsplit('/').next().unwrap_or(&s.path);
            ui.label(name.trim_end_matches(".mtl"))
                .on_hover_text(&s.path);
            let now = Takes::ALL.iter().position(|t| *t == s.takes);
            let names = ["Outside", "Inside", "Both"];
            if let Some(k) = theme::segments(ui, ("takes", i), &names, now.unwrap_or(0)) {
                s.takes = Takes::ALL[k];
                self.dirty = true;
            }
        }
        dim(
            ui,
            "This changes the material, so every model that uses it follows.",
        );
    }

    /// The bottom of the panel. True if it's to be saved.
    fn foot(&mut self, ui: &mut egui::Ui) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some((ok, m)) = &self.message {
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
        for n in &self.notes {
            ui.label(RichText::new(format!("• {n}")).small());
        }
        if self.items.len() + self.removed.len() > 16 && self.message.is_none() {
            let n = self.items.iter().filter(|i| i.light.beam.is_some()).count();
            if n > 16 {
                ui.colored_label(theme::p().warn, format!("{n} lights cast light. Many slow the game down, and the 3D view shows the 16 strongest."));
            }
        }
        theme::wide_primary(ui, "Save the lights", self.changed())
            .on_hover_text(
                "Writes them into the model, with new files beside it. Undo is in the status bar.",
            )
            .clicked()
    }

    fn save(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> LightEvent {
        let r = lights::plan(
            ws,
            &self.file,
            &self.at,
            mdl,
            &self.items,
            &self.removed,
            &self.surfaces,
        )
        .and_then(|p| {
            let notes = p.notes.clone();
            let done = p.commit(&self.file, &mdl.file.src, &backup, protected)?;
            Ok((done, notes))
        });
        match r {
            Ok((done, notes)) => {
                self.message = Some((
                    true,
                    format!("{}. Undo is in the status bar.", done.message),
                ));
                self.notes = notes;
                // Also when only materials changed, which leaves the model's text.
                self.mdl_src.clear();
                LightEvent::Saved(done)
            }
            Err(e) => {
                crashlog::action(format!("lights failed: {e}"));
                self.notes.clear();
                self.message = Some((false, format!("Nothing was changed: {e}.")));
                LightEvent::None
            }
        }
    }
}

/// Put a light where the model was clicked, facing the way the surface does.
fn put(l: &mut Light, p: &Pick, first: bool) {
    let n = p.normal.map(f64::from);
    // The rim of a housing stands on the surface.
    let out = match l.face {
        Some(f) if f.housing => 0.012,
        Some(_) => 0.004,
        // Just inside, for a beam alone.
        None => 0.02,
    };
    let mm = |v: f64| (v * 1000.0).round() / 1000.0;
    l.at = [0, 1, 2].map(|k| mm(f64::from(p.point[k]) + n[k] * out));
    if l.face.is_none() {
        return;
    }
    l.aim = Aim::of(n);
    if let Some(b) = l.beam.as_mut().filter(|_| first) {
        // Along the track, however much the nose slopes; or straight out of a side.
        let turn = if n[0].abs() > 0.35 {
            if n[0] > 0.0 {
                0.0
            } else {
                180.0
            }
        } else {
            l.aim.turn
        };
        b.aim = Aim { turn, ..b.aim };
    }
}

fn place(ui: &mut egui::Ui, item: &mut Item, placing: &mut bool) {
    step(ui, "2  Place it");
    let hint = "Click the model where the light goes, and it faces the way the surface does";
    if *placing {
        ui.colored_label(theme::p().accent, "Click the model where the light goes.");
        if theme::button(ui, "Stop placing").clicked() {
            *placing = false;
        }
    } else if theme::button(ui, "Place it with a click…")
        .on_hover_text(hint)
        .clicked()
    {
        *placing = true;
    }
    if item.is_new() {
        let l = &mut item.light;
        form_row(ui, "Name", "Its part in the model is called this", |ui| {
            ui.add(egui::TextEdit::singleline(&mut l.name).desired_width(f32::INFINITY))
        });
        l.name
            .retain(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        l.name.make_ascii_lowercase();
        let hint = "Also puts one there, mirrored, with the events for that end of the train";
        form_row(ui, "Another", hint, |ui| {
            ui.checkbox(&mut l.other_side, "Other side");
            ui.checkbox(&mut l.other_end, "Other end");
        });
    } else if let Some(n) = item.sits_on() {
        dim(
            ui,
            format!("It sits on the part {n} and goes along with it."),
        );
    }
    let l = &mut item.light;
    let hint = "Forwards, left and up from the middle of the vehicle, in metres. The arrows in the 3D view move it too.";
    form_row(ui, "Place", hint, |ui| {
        let [x, y, z] = &mut l.at;
        numbers(
            ui,
            &mut [
                ("x  ", x, 0.005, -200.0..=200.0, ""),
                ("y  ", y, 0.005, -20.0..=20.0, ""),
                ("z  ", z, 0.005, -20.0..=60.0, ""),
            ],
        )
    });
    if l.face.is_some() {
        let hint = "Turn 0° is to the front, 90° to the left and 180° to the back. Tilt goes up.";
        aim_row(ui, "Faces", hint, &mut l.aim);
    }
}

/// Its lamp: what can be seen of it.
fn looks(ui: &mut egui::Ui, item: &mut Item) {
    step(ui, "3  Its lamp");
    let sizable = item.sizable();
    let has_own = item.node().is_some();
    let new = item.is_new();
    let l = &mut item.light;
    let style = l.face.map(|f| f.style);
    let mut now = style;
    let mut options: Vec<(Option<Style>, &str)> = Vec::new();
    // Only a light that never had a part of its own can do without one.
    if !has_own {
        options.push((None, "None"));
    } else if style == Some(Style::Own) {
        options.push((Some(Style::Own), "Its own"));
    }
    options.extend([
        (Some(Style::Halogen), "Halogen"),
        (Some(Style::Led), "LED matrix"),
        (Some(Style::Plain), "Plain"),
    ]);
    choose(ui, "lamp-style", "Style", "Halogen is a bulb in a faceted reflector, LED matrix a grid of small points, and Plain an even glow for a tube or a marker", &options, &mut now);
    if now != style {
        l.face = now.map(|style| Face {
            style,
            ..l.face.unwrap_or(Face {
                style,
                shape: Shape::Round,
                size: [0.15; 2],
                leds: 12,
                glow: 1.0,
                housing: true,
            })
        });
        // Bulbs are warm and LEDs cold, until a colour is chosen.
        match now {
            Some(Style::Led) if l.color == WARM => l.color = COOL,
            Some(Style::Halogen) if l.color == COOL => l.color = WARM,
            _ => {}
        }
        if style.is_none() {
            if let Some(b) = &l.beam {
                l.aim = b.aim;
            }
        }
    }
    let Some(f) = l.face.as_mut() else {
        dim(ui, "Only the light it casts can be seen.");
        return;
    };
    if f.style == Style::Own {
        dim(ui, "It keeps the picture it has. Choose a style to replace it; the colour below then changes the lamp too.");
        return;
    }
    if sizable {
        let shapes = [(Shape::Round, "Round"), (Shape::Square, "Square")];
        choose(ui, "lamp-shape", "Shape", "", &shapes, &mut f.shape);
        let mut mm = f.size.map(|v| (v * 1000.0).round());
        let [w, h] = &mut mm;
        let sized = form_row(ui, "Size", "In millimetres", |ui| {
            let mut fields = vec![("", w, 1.0, 10.0..=3000.0, " mm")];
            if f.shape == Shape::Square {
                fields[0].0 = "wide  ";
                fields.push(("high  ", h, 1.0, 10.0..=3000.0, " mm"));
            }
            numbers(ui, &mut fields)
        });
        if sized {
            f.size = mm.map(|v| v / 1000.0);
        }
    }
    if f.style == Style::Led {
        let mut n = f64::from(f.leds);
        let hint =
            "How many LEDs there are side by side. Those above each other follow from the size.";
        form_row(ui, "LEDs across", hint, |ui| {
            numbers(ui, &mut [("", &mut n, 1.0, 1.0..=64.0, "")])
        });
        f.leds = n.round() as u32;
    }
    form_row(ui, "Glow", "emissiveScale: how brightly the lamp itself glows. The 3D view shows its colour, not its brightness.", |ui| {
        numbers(ui, &mut [("", &mut f.glow, 0.02, 0.0..=100.0, "")])
    });
    if new {
        ui.checkbox(&mut f.housing, "With a lens and housing")
            .on_hover_text(
            "Can be seen when the light is off too. Leave it out to light a lens the model has.",
        );
    }
}

/// The light it casts.
fn shines(ui: &mut egui::Ui, item: &mut Item) {
    step(ui, "4  The light it casts");
    let l = &mut item.light;
    let kind = l.beam.map(|b| b.kind);
    let mut now = kind;
    let mut options = vec![
        (Some(BeamKind::Cone), "Beam"),
        (Some(BeamKind::Ball), "All round"),
        (Some(BeamKind::Tube), "Tube"),
    ];
    // One that can't be seen has to cast light to be anything.
    if l.face.is_some() {
        options.insert(0, (None, "None"));
    }
    if kind == Some(BeamKind::Other) {
        options.push((kind, "Its own"));
    }
    choose(ui, "beam-kind", "Shape", "A beam is a cone, All round a ball, and Tube goes out from a line, for the length of a saloon", &options, &mut now);
    if now != kind {
        l.beam = now.map(|kind| {
            let base = l.beam.unwrap_or(Beam {
                aim: l.aim,
                reach: if kind == BeamKind::Cone { 30.0 } else { 3.0 },
                ..Beam::headlight()
            });
            Beam { kind, ..base }
        });
    }
    let Some(b) = l.beam.as_mut() else {
        dim(ui, "The lamp glows, but lights nothing around it.");
        return;
    };
    choose(ui, "beam-inside", "Lights", "Interior light doesn't fall on the track or the outside of the vehicle, and shines only on materials set to the inside", &[(false, "Everything outside"), (true, "The inside")], &mut b.inside);
    form_row(ui, "Strength", "Of the light it casts", |ui| {
        numbers(ui, &mut [("", &mut b.strength, 0.02, 0.0..=1000.0, "")])
    });
    let hint = if b.kind == BeamKind::Tube {
        "How far it reaches from its line, and how long that is"
    } else {
        "How far it reaches"
    };
    form_row(ui, "Reach", hint, |ui| {
        let mut fields = vec![("", &mut b.reach, 0.05, 0.05..=2000.0, " m")];
        if b.kind == BeamKind::Tube {
            fields.push(("length  ", &mut b.length, 0.05, 0.05..=100.0, " m"));
        }
        numbers(ui, &mut fields)
    });
    if b.kind == BeamKind::Cone {
        let hint = "Half the width of the beam: at full strength inside the first angle, and gone outside the second";
        form_row(ui, "Width", hint, |ui| {
            let [a, z] = &mut b.cone;
            numbers(
                ui,
                &mut [
                    ("full  ", a, 0.2, 0.0..=89.0, "°"),
                    ("edge  ", z, 0.2, 1.0..=89.0, "°"),
                ],
            )
        });
        b.cone[0] = b.cone[0].min(b.cone[1]);
    }
    if matches!(b.kind, BeamKind::Cone | BeamKind::Tube) {
        let hint = "Turn 0° is to the front, 90° to the left and 180° to the back. Tilt goes up, so a headlight has a little below 0.";
        aim_row(ui, "Points", hint, &mut b.aim);
    }
}

fn when(ui: &mut egui::Ui, item: &mut Item, train: bool) {
    step(ui, "5  Colour and when it's lit");
    let above = item.switched_above;
    let l = &mut item.light;
    let presets = [(WARM, "Warm"), (COOL, "Cold"), (RED, "Red")];
    let hint = "Warm like a bulb, cold like an LED, or a colour of your own";
    form_row(ui, "Colour", hint, |ui| {
        let mut rgb = l.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            l.color = rgb.map(|c| f64::from(c) / 255.0);
        }
        let names = presets.map(|p| p.1);
        let here = presets.iter().position(|p| p.0 == l.color);
        if let Some(i) = theme::segments(ui, "light-colour", &names, here.unwrap_or(usize::MAX)) {
            l.color = presets[i].0;
        }
    });
    if above {
        dim(
            ui,
            format!(
                "Lit: {}. The part it hangs from decides that, so it can't be changed here.",
                l.when.label()
            ),
        );
    } else {
        let mut all: Vec<When> = if train {
            When::TRAIN.to_vec()
        } else {
            When::ROAD.to_vec()
        };
        if !all.contains(&l.when) {
            all.push(l.when.clone());
        }
        let names: Vec<&str> = all.iter().map(When::label).collect();
        let here = all.iter().position(|w| *w == l.when);
        let hint = "The game shows and hides the lamp by the direction of travel and its place in the train, and its beam goes with it";
        let pick = form_row(ui, "Lit", hint, |ui| {
            let w = ui.available_width();
            theme::dropdown(ui, "light-when", w, &names, here, "")
        });
        if let Some(i) = pick {
            l.when = all[i].clone();
        }
    }
    let own = l.face.is_some_and(|f| f.style == Style::Own);
    if own && l.beam.is_none() {
        return;
    }
    let kind = if l.hours == WHEN_DARK {
        0
    } else if l.hours == ALL_DAY {
        1
    } else {
        2
    };
    let hint = "In the dark: the game decides: at night and in heavy rain";
    let names = ["In the dark", "All day", "Hours"];
    let pick = form_row(ui, "Time of day", hint, |ui| {
        theme::segments(ui, "light-hours", &names, kind)
    });
    match pick {
        Some(0) => l.hours = WHEN_DARK,
        Some(1) => l.hours = ALL_DAY,
        Some(_) if kind != 2 => l.hours = [18.0, 7.0],
        _ => {}
    }
    if kind == 2 {
        let [a, z] = &mut l.hours;
        form_row(ui, "", "", |ui| {
            numbers(
                ui,
                &mut [
                    ("from  ", a, 0.05, 0.0..=24.0, " h"),
                    ("to  ", z, 0.05, 0.0..=24.0, " h"),
                ],
            )
        });
    }
}

/// A box round a light, and an arrow along each axis of the vehicle.
fn marks(l: &Light) -> SpliceBox {
    let [w, h] = l.face.map_or([0.12; 2], |f| f.across());
    let long = (w.max(h) * 0.8).clamp(0.35, 1.0);
    SpliceBox {
        place: lights::frame(l.at, l.aim),
        lo: [-0.03, -w / 2.0 - 0.02, -h / 2.0 - 0.02],
        hi: [0.03, w / 2.0 + 0.02, h / 2.0 + 0.02],
        ok: true,
        handles: (0..3)
            .map(|k| {
                let mut dir = [0.0; 3];
                dir[k] = 1.0;
                let mut at = l.at;
                at[k] += long;
                Handle {
                    at,
                    dir,
                    from: Some(l.at),
                }
            })
            .collect(),
    }
}

/// What a beam reaches, as triangles. A long cone is cut off, or it would hide the view.
fn reach_of(l: &Light, b: &Beam) -> Vec<[f32; 3]> {
    const N: usize = 24;
    let at = [0, 1, 2].map(|k| l.at[k] + b.from[k]);
    let m = lights::frame(at, b.aim);
    let ring = |x: f64, r: f64| -> Vec<[f64; 3]> {
        (0..N)
            .map(|i| {
                let (s, c) = (i as f64 / N as f64 * std::f64::consts::TAU).sin_cos();
                [x, c * r, s * r]
            })
            .collect()
    };
    let rings: Vec<Vec<[f64; 3]>> = match b.kind {
        BeamKind::Cone => {
            let long = b.reach.min(4.0);
            vec![
                ring(0.0, 0.0),
                ring(long, long * b.cone[1].min(80.0).to_radians().tan()),
            ]
        }
        BeamKind::Tube => {
            let half = b.length / 2.0;
            vec![
                ring(-half, 0.0),
                ring(-half, b.reach),
                ring(half, b.reach),
                ring(half, 0.0),
            ]
        }
        _ => (0..=8)
            .map(|i| {
                let (s, c) = (f64::from(i) / 8.0 * std::f64::consts::PI).sin_cos();
                ring(-c * b.reach, s * b.reach)
            })
            .collect(),
    };
    let mut out = Vec::new();
    for w in rings.windows(2) {
        for i in 0..N {
            let j = (i + 1) % N;
            out.extend([w[0][i], w[1][i], w[1][j], w[0][i], w[1][j], w[0][j]]);
        }
    }
    out.into_iter()
        .map(|p| apply(&m, p).map(|v| v as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headlight() -> Light {
        Preset::Headlight.light([-9.0, -1.4, 0.0], [9.0, 1.4, 3.8], true)
    }

    #[test]
    fn a_click_on_a_sloping_nose_keeps_the_beam_on_the_track() {
        let mut l = headlight();
        let p = Pick {
            part: 0,
            triangle: 0,
            point: [-9.0, 0.5, 1.5],
            normal: [-0.8, 0.0, 0.6],
            add: false,
        };
        put(&mut l, &p, true);
        assert!((l.aim.tilt - 36.9).abs() < 0.1 && l.aim.turn == 180.0);
        let b = l.beam.unwrap();
        assert_eq!((b.aim.turn, b.aim.tilt), (180.0, -5.0));
        // Placed again, it keeps where it was pointed.
        l.beam.as_mut().unwrap().aim.turn = 170.0;
        put(&mut l, &p, false);
        assert_eq!(l.beam.unwrap().aim.turn, 170.0);
    }

    #[test]
    fn the_arrows_go_along_the_vehicle() {
        let b = marks(&headlight());
        assert_eq!(b.handles.len(), 3);
        assert_eq!(b.handles[2].dir, [0.0, 0.0, 1.0]);
        assert!(b.ok);
    }
}
