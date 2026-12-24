//! The Recess Cutter's panel (for pan wells, mostly): cut a box-shaped recess into the open vehicle's roof.
//!
//! The well is placed in the 3D view (click the roof, drag the outline or its
//! edges) or by number, and the view shows the cut as it will be saved. The work
//! itself is in [`tpf3_formats::panwell`].

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::panwell::{self, CutModel, Finish, PartKey, Request, Survey, Well};
use tpf3_formats::scene::ModelLocation;
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::{Viewport, WellInput, WellOutline, WellPreview};

pub enum WellEvent {
    None,
    Close,
    /// The well was cut and saved. If a pantograph is wanted in it: the middle of
    /// its floor, and the part that was cut.
    Saved(Done, Option<([f64; 3], String)>),
}

pub struct PanWellWindow {
    pub file: PathBuf,
    /// The model text the meshes were loaded for.
    mdl_src: String,
    loading: Option<Receiver<CutModel>>,
    model: Option<Arc<CutModel>>,
    lod: usize,
    placed: bool,
    well: Well,
    choices: BTreeMap<PartKey, bool>,
    own: bool,
    colour: [u8; 3],
    every_lod: bool,
    /// Choose a pantograph for it once it's cut.
    then_panto: bool,
    /// Something changed since the well was last worked out.
    dirty: bool,
    survey: Option<Survey>,
    /// What's worth saying about the cut, or why there is none.
    result: Result<Vec<String>, String>,
    error: Option<String>,
    /// Wells of this model whose texture the game doesn't show.
    broken: Vec<PathBuf>,
}

impl PanWellWindow {
    pub fn new(ws: &Workspace, file: PathBuf, mdl: &Mdl) -> Self {
        let mut w = PanWellWindow {
            file,
            mdl_src: String::new(),
            loading: None,
            model: None,
            lod: 0,
            placed: false,
            well: Well::default(),
            choices: BTreeMap::new(),
            own: true,
            colour: [74, 76, 80],
            every_lod: true,
            then_panto: false,
            dirty: true,
            survey: None,
            result: Ok(Vec::new()),
            error: None,
            broken: Vec::new(),
        };
        w.load(ws, mdl);
        w
    }

    /// Read every LOD's meshes, off the UI thread.
    fn load(&mut self, ws: &Workspace, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        self.model = None;
        self.broken = panwell::broken_materials(ws, &ModelLocation::find(ws, &self.file), mdl);
        let (tx, rx) = mpsc::channel();
        let (ws, file, mdl) = (ws.clone(), self.file.clone(), mdl.clone());
        std::thread::spawn(move || {
            let loc = ModelLocation::find(&ws, &file);
            let _ = tx.send(CutModel::load(&ws, &loc, &mdl));
        });
        self.loading = Some(rx);
    }

    fn finish(&self) -> Finish {
        if self.own {
            Finish::Own(self.colour)
        } else {
            Finish::Roof
        }
    }

    /// Follow the 3D view and work the well out again if anything changed.
    fn update(&mut self, ctx: &egui::Context, view: &mut Viewport) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(m) => {
                    self.model = Some(Arc::new(m));
                    self.loading = None;
                    self.dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.error = Some("Reading the meshes stopped unexpectedly.".into());
                }
            }
        }
        let Some(m) = self.model.clone() else { return };
        // The view may still be loading the model (or another LOD of it).
        let Some(lod) = view.shown_lod() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        };
        if lod != self.lod {
            self.lod = lod;
            self.dirty = true;
        }
        if !self.placed {
            self.placed = true;
            self.well = m.suggest(self.lod);
            let top = m.bounds(self.lod).map_or(0.0, |(_, hi)| hi[2]);
            view.look_down_at(
                [self.well.x, self.well.y, top - 0.4],
                self.well.length.max(self.well.width),
            );
        }
        match view.well_input.take() {
            Some(WellInput::Drag(w)) => {
                self.well = w;
                self.dirty = true;
            }
            Some(WellInput::Pick(from, dir)) => {
                if let Some(p) = m.pick(self.lod, from, dir) {
                    let cm = |v: f64| (v * 100.0).round() / 100.0;
                    self.well.x = cm(p[0]);
                    // Wells sit in the middle of a roof unless put well off it.
                    self.well.y = if p[1].abs() < 0.4 { 0.0 } else { cm(p[1]) };
                    self.dirty = true;
                }
            }
            None => {}
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.error = None;
        let preview = self.work_out(&m);
        self.result = match preview {
            Ok((notes, preview)) => {
                view.set_well_preview(Some(preview));
                Ok(notes)
            }
            Err(e) => {
                view.set_well_preview(None);
                Err(e)
            }
        };
        if let Some(s) = &self.survey {
            view.well = Some(WellOutline {
                well: self.well,
                roof_z: s.roof_z,
                floor_z: s.floor_z,
                ok: self.result.is_ok(),
            });
        } else if let Some(o) = &mut view.well {
            o.well = self.well;
            o.ok = false;
        } else if let Some((_, hi)) = m.bounds(self.lod) {
            view.well = Some(WellOutline {
                well: self.well,
                roof_z: hi[2],
                floor_z: hi[2] - self.well.depth,
                ok: false,
            });
        }
        ctx.request_repaint();
    }

    fn work_out(&mut self, m: &CutModel) -> Result<(Vec<String>, WellPreview), String> {
        // When every part is unticked there's no roof to find, but the list must
        // stay so that they can be ticked again.
        let survey = match m.survey(self.lod, &self.well, &self.choices, None) {
            Ok(s) => s,
            Err(e) => {
                if let Some(s) = &mut self.survey {
                    for c in &mut s.candidates {
                        if let Some(v) = self.choices.get(&c.key) {
                            c.cut = *v;
                        }
                    }
                    if s.candidates.iter().any(|c| c.cut) {
                        self.survey = None;
                    }
                }
                return Err(e);
            }
        };
        self.survey = Some(survey.clone());
        let cut = m.cut(self.lod, &self.well, &survey, self.finish())?;
        let mut notes = Vec::new();
        if survey.coverage < 0.98 || cut.open_edge > 0.01 {
            notes.push(format!(
                "The outline reaches past the roof: {:.0}% of it is over the ticked parts, and {:.2} m of its edge gets no wall. Make it smaller or move it.",
                survey.coverage * 100.0,
                cut.open_edge
            ));
        }
        let nodes = &m.lods[self.lod];
        let mut parts = Vec::new();
        let mut own = None;
        for (i, raw) in &cut.meshes {
            let n = &nodes[*i];
            for s in 0..n.raw.submeshes.len() {
                parts.push((n.node, s, panwell::drawn(n, raw, s)));
            }
            if cut.host == Some(*i) {
                let t = panwell::draw_textures(&self.well, self.colour);
                let d = panwell::drawn(n, raw, raw.submeshes.len() - 1);
                own = Some((d, t.colour, t.metal_gloss_ao));
            }
        }
        Ok((
            notes,
            WellPreview {
                lod: self.lod,
                parts,
                own,
            },
        ))
    }

    /// Give wells cut by earlier versions a material the game shows.
    fn mend(&mut self, protected: Vec<PathBuf>, backup: PathBuf) -> WellEvent {
        let r = panwell::mend(&self.broken).and_then(|m| {
            let mut plan = WritePlan::new();
            for (f, b) in &m.files {
                plan.add(f.clone(), b.clone());
            }
            for (f, _, new) in &m.materials {
                plan.add(f.clone(), new.clone().into_bytes());
            }
            plan.commit(&CommitOptions {
                allow_overwrite: true,
                backup_dir: Some(backup),
                protected,
            })
            .map_err(|e| e.to_string())?;
            Ok(m)
        });
        match r {
            Ok(m) => {
                crashlog::action("pan well: repaired the texture");
                let changed = m
                    .materials
                    .into_iter()
                    .map(|(f, old, new)| (f, Some(old), new))
                    .collect();
                let msg = "Repaired the texture of the recess already in this model".to_string();
                WellEvent::Saved(Done::written(msg, changed).with_created(m.files), None)
            }
            Err(e) => {
                self.error = Some(format!("Couldn't repair the texture: {e}"));
                WellEvent::None
            }
        }
    }

    fn save(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> WellEvent {
        let Some(m) = &self.model else {
            return WellEvent::None;
        };
        let req = Request {
            well: self.well,
            choices: self.choices.clone(),
            finish: self.finish(),
            lod: self.lod,
            every_lod: self.every_lod,
        };
        let w = self.well;
        crashlog::action(format!(
            "pan well: {} at x {} y {}, {} x {} x {} m, own material {}, every LOD {}",
            self.file.display(),
            w.x,
            w.y,
            w.length,
            w.width,
            w.depth,
            self.own,
            self.every_lod
        ));
        let loc = ModelLocation::find(ws, &self.file);
        let r = panwell::plan(ws, &loc, mdl, m, &req).and_then(|p| {
            let mut plan = WritePlan::new();
            for (f, b) in &p.files {
                plan.add(f.clone(), b.clone());
            }
            // Last, so the model never names a mesh that isn't there yet.
            plan.add(self.file.clone(), p.mdl_text.clone().into_bytes());
            plan.commit(&CommitOptions {
                allow_overwrite: true,
                backup_dir: Some(backup),
                protected,
            })
            .map_err(|e| e.to_string())?;
            Ok(p)
        });
        match r {
            Ok(p) => {
                let lods = p.cut_lods.len();
                let mut msg = format!(
                    "Cut a recess into {} ({lods} LOD{})",
                    self.file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    if lods == 1 { "" } else { "s" }
                );
                for n in &p.notes {
                    crashlog::action(format!("pan well: {n}"));
                    msg += &format!(". {n}");
                }
                let changed = (
                    self.file.clone(),
                    Some(mdl.file.src.clone()),
                    p.mdl_text.clone(),
                );
                let panto = self.survey.as_ref().filter(|_| self.then_panto).map(|s| {
                    (
                        [w.x, w.y, s.floor_z],
                        s.main_part().map(|k| k.0.clone()).unwrap_or_default(),
                    )
                });
                WellEvent::Saved(
                    Done::written(msg, vec![changed]).with_created(p.files),
                    panto,
                )
            }
            Err(e) => {
                crashlog::action(format!("pan well failed: {e}"));
                self.error = Some(format!("Couldn't save: {e}"));
                WellEvent::None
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
    ) -> WellEvent {
        if mdl.file.src != self.mdl_src {
            self.load(ws, mdl);
        }
        let ctx = ui.ctx().clone();
        self.update(&ctx, view);
        let mut open = true;
        let mut ev = WellEvent::None;
        egui::Panel::right("pan-well-panel")
            .resizable(true)
            .default_size(370.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Well, "Recess Cutter");
                clear_of_scroll_bar(ui);
                let mut cut = false;
                let mut mend = false;
                egui::Panel::bottom("pan-well-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| cut = self.foot(ui));
                egui::ScrollArea::vertical()
                    .id_salt("pan-well-body")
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
                        if !self.broken.is_empty() {
                            ui.add_space(6.0);
                            ui.colored_label(theme::p().warn, "The recess already in this model shows a checker pattern in game: its material names its colour texture wrongly.");
                            mend = theme::button(ui, "Repair its texture")
                                .on_hover_text("Rewrites that recess's .mtl and saves its textures as .dds. The cut and anything standing in it stay as they are.")
                                .clicked();
                        }
                        self.place(ui);
                        self.parts(ui);
                        self.looks(ui);
                    });
                if mend {
                    ev = self.mend(protected, backup);
                } else if cut {
                    ev = self.save(ws, mdl, protected, backup);
                }
            });
        if !open && matches!(ev, WellEvent::None) {
            ev = WellEvent::Close;
        }
        ev
    }

    /// The bottom of the panel: what's wrong, and the button. True if clicked.
    fn foot(&mut self, ui: &mut egui::Ui) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if self.loading.is_none() {
            match &self.result {
                Ok(notes) => {
                    for n in notes {
                        ui.colored_label(theme::p().warn, n);
                    }
                }
                Err(e) => {
                    ui.colored_label(theme::p().warn, e);
                }
            }
        }
        for p in self.model.iter().flat_map(|m| &m.problems) {
            ui.label(
                RichText::new(format!("Can't cut {p}"))
                    .small()
                    .color(theme::p().muted),
            );
        }
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        ui.checkbox(&mut self.then_panto, "Choose a pantograph for it next")
            .on_hover_text("Once the recess is cut, pick a pantograph from the game's or a mod's vehicles to stand in it");
        let ready = self.loading.is_none() && self.result.is_ok() && self.survey.is_some();
        theme::wide_primary(ui, "Cut the recess", ready)
            .on_hover_text("Save the cut meshes as new files in this mod and point the model at them. The original meshes stay as they are, and Undo is in the status bar.")
            .clicked()
    }

    fn place(&mut self, ui: &mut egui::Ui) {
        step(ui, "1  Place it");
        ui.label(RichText::new("Click the roof to put the recess there. Drag the outline to move it, or its square handles to resize it.").color(theme::p().text_dim));
        let before = self.well;
        let w = &mut self.well;
        form_row(
            ui,
            "Position",
            "Its middle. Along: + is towards the front of the vehicle. Across: 0 is the middle.",
            |ui| {
                numbers(
                    ui,
                    &mut [
                        ("along  ", &mut w.x, 0.01, -200.0..=200.0, " m"),
                        ("across  ", &mut w.y, 0.01, -20.0..=20.0, " m"),
                    ],
                )
            },
        );
        form_row(ui, "Size", "Along and across the vehicle", |ui| {
            numbers(
                ui,
                &mut [
                    ("length  ", &mut w.length, 0.01, 0.1..=50.0, " m"),
                    ("width  ", &mut w.width, 0.01, 0.1..=10.0, " m"),
                ],
            )
        });
        form_row(
            ui,
            "Depth",
            "From the roof down to the floor of the recess",
            |ui| numbers(ui, &mut [("", &mut w.depth, 0.01, 0.02..=3.0, " m")]),
        );
        if *w != before {
            self.dirty = true;
        }
    }

    fn parts(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.survey else { return };
        step(ui, "2  Tick the parts to cut through");
        let mut change = None;
        egui::ScrollArea::vertical()
            .max_height(130.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut seen: Vec<&PartKey> = Vec::new();
                for c in &s.candidates {
                    if seen.contains(&&c.key) {
                        continue;
                    }
                    seen.push(&c.key);
                    let material = c.key.1.rsplit('/').next().unwrap_or("");
                    let name = if material.is_empty() {
                        c.key.0.clone()
                    } else {
                        format!("{} · {}", c.key.0, material)
                    };
                    let mut on = c.cut;
                    if ui
                        .checkbox(&mut on, name)
                        .on_hover_text(format!(
                            "Covers {:.0}% of the outline. Ticked parts are cut; the rest stay whole, such as a pantograph standing in the recess.",
                            c.coverage * 100.0
                        ))
                        .changed()
                    {
                        change = Some((c.key.clone(), on));
                    }
                }
            });
        if let Some((k, v)) = change {
            self.choices.insert(k, v);
            self.dirty = true;
        }
    }

    fn looks(&mut self, ui: &mut egui::Ui) {
        step(ui, "3  Walls and floor");
        let before = (self.own, self.colour);
        let ways = ["Own texture", "Same as the roof"];
        if let Some(i) = theme::segments(ui, "finish", &ways, usize::from(!self.own)) {
            self.own = i == 0;
        }
        let what = if self.own {
            "A new material and texture in this mod, in one colour, which you can paint over in Malen."
        } else {
            "The roof's colours run down the walls, and the floor is the piece that was cut out. Adds no textures."
        };
        ui.label(RichText::new(what).color(theme::p().text_dim));
        if self.own {
            form_row(ui, "Colour", "The colour the new texture starts in", |ui| {
                ui.color_edit_button_srgb(&mut self.colour)
            });
        }
        if (self.own, self.colour) != before {
            self.dirty = true;
        }
        ui.checkbox(&mut self.every_lod, "Cut every LOD")
            .on_hover_text("Also cut the simpler versions of the model shown from further away, so the recess doesn't vanish");
    }
}
