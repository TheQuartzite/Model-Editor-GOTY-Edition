//! The "Edit model" window. Details, Particles and All values are in
//! [`crate::model_details`]; the rest are the editing tools of the official Model Editor that
//! a reskinner reaches for, per the TPF3 docs (Model editor guide):
//!
//! - **LODs**: `visibleFrom` / `visibleTo` and the texture LOD flag (`textureLodBase`);
//! - **Bounding box**: the `boundingInfo` fields and Recalculate (meshes of every
//!   LOD, and optionally the lights);
//! - **Nodes**: a node's transform as translation / rotation / scale;
//! - **Materials**: `order` and the material type (with the maps the new type
//!   would ignore named first);
//! - **Store group**: `groupFileName`, and making the group's menu model that is
//!   never sold.
//!
//! Every change is one write: the old file goes to the editor's backups first.

use std::path::{Path, PathBuf};

use eframe::egui;
use tpf3_formats::fileops::{self, Op};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mdl_edit::{self, Trs};
use tpf3_formats::mtl::{Mtl, KNOWN_TYPES};
use tpf3_formats::path::Resolved;
use tpf3_formats::scene;
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::model_details::{DetailsEditor, Page};
use crate::theme;
use crate::view::EmitterMark;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Page(Page),
    Lods,
    Bounds,
    Nodes,
    Materials,
    Group,
}

pub enum EditEvent {
    None,
    Close,
    /// Files were written: reload the model. The text goes in the status bar.
    Written(String),
    /// Files were written, and this puts them back.
    Saved(fileops::Done),
}

pub struct ModelEditWindow {
    pub file: PathBuf,
    at: Option<Resolved>,
    tab: Tab,
    lod_fields: Vec<(String, String, bool)>,
    bb: [String; 6],
    include_lights: bool,
    node_lod: usize,
    node_index: usize,
    trs: [String; 9],
    node_filter: String,
    material: Option<String>,
    mat_type: String,
    mat_order: String,
    group: String,
    message: Option<(bool, String)>,
    details: DetailsEditor,
    /// Closing was asked for with unsaved changes.
    confirm_close: bool,
}

fn f(v: f64) -> String {
    mdl_edit::num(v)
}

fn parse(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

impl ModelEditWindow {
    /// `read_only` says why the model can't be saved, if it can't; only the tabs of
    /// [`crate::model_details`] are shown then.
    pub fn new(file: &Path, at: Option<Resolved>, mdl: &Mdl, read_only: Option<String>) -> Self {
        let details = DetailsEditor::new(file, at.clone(), mdl, read_only);
        let mut w = ModelEditWindow {
            file: file.to_path_buf(),
            at,
            tab: Tab::Page(Page::Details),
            lod_fields: Vec::new(),
            bb: Default::default(),
            include_lights: true,
            node_lod: 0,
            node_index: 0,
            trs: Default::default(),
            node_filter: String::new(),
            material: None,
            mat_type: String::new(),
            mat_order: String::new(),
            group: String::new(),
            message: None,
            details,
            confirm_close: false,
        };
        w.refresh(mdl);
        w
    }

    /// Show the particle emitters, for `--particles`.
    pub fn open_particles(&mut self) {
        self.tab = Tab::Page(Page::Particles);
    }

    /// Show every value, for `--all-values`.
    pub fn open_values(&mut self) {
        self.tab = Tab::Page(Page::Values);
    }

    pub fn is_dirty(&self) -> bool {
        self.details.is_dirty()
    }

    /// The emitters to mark in the preview, while the Particles tab is open.
    pub fn marks(&mut self) -> Vec<EmitterMark> {
        if self.tab == Tab::Page(Page::Particles) {
            self.details.marks()
        } else {
            Vec::new()
        }
    }

    /// Fill the fields from the model as it is on disk.
    pub fn refresh(&mut self, mdl: &Mdl) {
        self.details.refresh(mdl);
        self.lod_fields = mdl
            .lods()
            .iter()
            .map(|l| {
                (
                    l.visible_from.map(f).unwrap_or_default(),
                    l.visible_to.map(f).unwrap_or_default(),
                    mdl_edit::texture_lod_base(mdl, l.index),
                )
            })
            .collect();
        let (lo, hi) = mdl.bounding_box().unwrap_or(([0.0; 3], [0.0; 3]));
        self.bb = [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]].map(f);
        self.load_node(mdl);
        self.group = mdl_edit::group_file_name(mdl).unwrap_or_default();
    }

    fn load_node(&mut self, mdl: &Mdl) {
        let nodes = mdl.nodes(self.node_lod);
        if self.node_index >= nodes.len() {
            self.node_index = 0;
        }
        let t = nodes
            .get(self.node_index)
            .map(|n| Trs::from_matrix(&n.local))
            .unwrap_or(Trs::from_matrix(&tpf3_formats::mdl::IDENTITY));
        let v = [
            t.translate[0],
            t.translate[1],
            t.translate[2],
            t.rotate_deg[0],
            t.rotate_deg[1],
            t.rotate_deg[2],
            t.scale[0],
            t.scale[1],
            t.scale[2],
        ];
        self.trs = v.map(f);
    }

    fn write(
        &mut self,
        file: &Path,
        text: String,
        protected: &[PathBuf],
        backup: &Path,
        what: &str,
    ) -> EditEvent {
        let mut plan = WritePlan::new();
        plan.add(file.to_path_buf(), text.into_bytes());
        match plan.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backup.to_path_buf()),
            protected: protected.to_vec(),
        }) {
            Ok(_) => {
                crashlog::action(format!("{what} in {}", file.display()));
                self.message = Some((
                    true,
                    format!("{what}. The old file is in the editor's backups."),
                ));
                EditEvent::Written(format!("{what} in {}", file.display()))
            }
            Err(e) => {
                self.message = Some((false, format!("Couldn't save: {e}")));
                EditEvent::None
            }
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        ws: &Workspace,
        mdl: &Mdl,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> EditEvent {
        let mut ev = EditEvent::None;
        let mut open = true;
        let mut discard = false;
        let title = format!(
            "{}: {}",
            if self.details.read_only.is_some() {
                "Model details"
            } else {
                "Edit model"
            },
            self.file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        egui::Window::new(title)
            .open(&mut open)
            .default_size([
                690.0,
                (ctx.content_rect().height() * 0.8).clamp(420.0, 820.0),
            ])
            .collapsible(false)
            .show(ctx, |ui| {
                let read_only = self.details.read_only.is_some();
                ui.horizontal_wrapped(|ui| {
                    for (t, name) in [
                        (Tab::Page(Page::Details), "Details"),
                        (Tab::Page(Page::Particles), "Particles"),
                        (Tab::Lods, "LODs"),
                        (Tab::Bounds, "Bounding box"),
                        (Tab::Nodes, "Nodes"),
                        (Tab::Materials, "Materials"),
                        (Tab::Group, "Store group"),
                        (Tab::Page(Page::Values), "All values"),
                    ] {
                        if read_only && !matches!(t, Tab::Page(_)) {
                            continue;
                        }
                        // What's typed on Details has to be valid to move on.
                        if ui.selectable_label(self.tab == t, name).clicked()
                            && self.tab != t
                            && self.details.settle()
                        {
                            self.tab = t;
                            self.message = None;
                        }
                    }
                });
                ui.separator();
                if let Tab::Page(page) = self.tab {
                    egui::ScrollArea::vertical()
                        .id_salt(("page", page as u8))
                        .auto_shrink([false, false])
                        .max_height((ui.available_height() - 90.0).max(160.0))
                        .show(ui, |ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            self.details.show(ui, page);
                        });
                    ui.separator();
                    if self.details.footer(ui) {
                        if let Some(done) = self.details.save(&backup, &protected) {
                            crashlog::action(done.message.clone());
                            ev = EditEvent::Saved(done);
                        }
                    }
                } else if self.details.is_dirty() {
                    // These tabs write straight to the file, which would leave the
                    // unsaved changes behind.
                    ui.label("Details, Particles or All values has changes that aren't saved yet. Save or undo them first.");
                    if self.details.footer(ui) {
                        if let Some(done) = self.details.save(&backup, &protected) {
                            ev = EditEvent::Saved(done);
                        }
                    }
                } else {
                    ev = match self.tab {
                        Tab::Page(_) => EditEvent::None,
                        Tab::Lods => self.lods_tab(ui, mdl, &protected, &backup),
                        Tab::Bounds => self.bounds_tab(ui, ws, mdl, &protected, &backup),
                        Tab::Nodes => self.nodes_tab(ui, mdl, &protected, &backup),
                        Tab::Materials => self.materials_tab(ui, ws, mdl, &protected, &backup),
                        Tab::Group => self.group_tab(ui, ws, mdl, &protected, &backup),
                    };
                }
                if self.confirm_close && self.details.is_dirty() {
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::p().warn, "Close without saving the changes?");
                        theme::button_group(ui, |ui| {
                            discard = theme::button(ui, "Discard changes").clicked();
                            if theme::button(ui, "Keep editing").clicked() {
                                self.confirm_close = false;
                            }
                        });
                    });
                }
                if let Some((ok, m)) = &self.message {
                    ui.add_space(6.0);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
                }
            });
        if !open && self.details.is_dirty() && !matches!(ev, EditEvent::Saved(_)) {
            self.confirm_close = true;
        } else if !open || discard {
            return EditEvent::Close;
        }
        ev
    }

    fn lods_tab(
        &mut self,
        ui: &mut egui::Ui,
        mdl: &Mdl,
        protected: &[PathBuf],
        backup: &Path,
    ) -> EditEvent {
        ui.label("Distances are metres from the camera. The texture LOD flag (textureLodBase) marks the LOD whose textures the lower texture levels start from.");
        ui.add_space(4.0);
        egui::Grid::new("lods")
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                ui.strong("LOD");
                ui.strong("visible from");
                ui.strong("visible to");
                ui.strong("texture LOD base");
                ui.end_row();
                for (i, (a, b, t)) in self.lod_fields.iter_mut().enumerate() {
                    ui.label(i.to_string());
                    ui.add(egui::TextEdit::singleline(a).desired_width(80.0));
                    ui.add(egui::TextEdit::singleline(b).desired_width(80.0));
                    ui.checkbox(t, "");
                    ui.end_row();
                }
            });
        // Gaps and overlaps between neighbouring LODs.
        let mut notes = Vec::new();
        for w in self.lod_fields.windows(2).enumerate() {
            let (i, pair) = w;
            if let (Some(to), Some(from)) = (parse(&pair[0].1), parse(&pair[1].0)) {
                if (to - from).abs() > 1e-6 {
                    notes.push(format!(
                        "LOD {i} ends at {} m but LOD {} starts at {} m",
                        f(to),
                        i + 1,
                        f(from)
                    ));
                }
            }
        }
        for n in notes {
            ui.colored_label(theme::p().warn, n);
        }
        ui.add_space(6.0);
        if theme::primary(ui, "Save LODs").clicked() {
            let mut text = mdl.file.src.clone();
            for (i, (a, b, t)) in self.lod_fields.iter().enumerate() {
                let (Some(from), Some(to)) = (parse(a), parse(b)) else {
                    self.message = Some((false, format!("LOD {i}: the distances must be numbers")));
                    return EditEvent::None;
                };
                let cur = match Mdl::parse(text.clone()) {
                    Ok(m) => m,
                    Err(e) => {
                        self.message = Some((false, e.to_string()));
                        return EditEvent::None;
                    }
                };
                let was = mdl_edit::texture_lod_base(&cur, i);
                let flag = (was != *t).then_some(*t);
                match mdl_edit::set_lod(&cur, i, Some(from), Some(to), flag) {
                    Ok(s) => text = s,
                    Err(e) => {
                        self.message = Some((false, e.to_string()));
                        return EditEvent::None;
                    }
                }
            }
            let file = self.file.clone();
            return self.write(&file, text, protected, backup, "Saved the LOD distances");
        }
        EditEvent::None
    }

    fn bounds_tab(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        protected: &[PathBuf],
        backup: &Path,
    ) -> EditEvent {
        ui.label("boundingInfo is the box the renderer uses to decide whether the model is on screen. It should hold every LOD and the lights, or they pop in at the screen edge.");
        ui.add_space(4.0);
        egui::Grid::new("bb").num_columns(4).show(ui, |ui| {
            ui.label("");
            ui.strong("x");
            ui.strong("y");
            ui.strong("z");
            ui.end_row();
            for (row, name) in [(0, "bbMin"), (1, "bbMax")] {
                ui.label(name);
                for k in 0..3 {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.bb[row * 3 + k]).desired_width(80.0),
                    );
                }
                ui.end_row();
            }
        });
        ui.checkbox(
            &mut self.include_lights,
            "Include the lights when recalculating",
        );
        let mut ev = EditEvent::None;
        ui.horizontal(|ui| {
            if theme::button(ui, "Recalculate")
                .on_hover_text("Measure every mesh of every LOD (and the lights) and fill in the box. Nothing is saved yet.")
                .clicked()
            {
                let at = self.at.clone();
                let file = self.file.clone();
                let load = |written: &str| {
                    let p = scene::find_ref(ws, &file, at.as_ref(), written).ok()?;
                    let src = std::fs::read_to_string(&p).ok()?;
                    let blob = std::fs::read(tpf3_formats::msh::blob_path(&p.to_string_lossy())).ok()?;
                    tpf3_formats::msh::load_geometry(&src, &blob).ok()
                };
                match mdl_edit::compute_bounds(mdl, load, self.include_lights) {
                    Some((lo, hi)) => {
                        self.bb = [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]].map(|v| f((v * 1000.0).round() / 1000.0));
                        self.message = Some((true, "Measured. Check the numbers, then Save.".into()));
                    }
                    None => self.message = Some((false, "No mesh could be read, so nothing was measured.".into())),
                }
            }
            if theme::primary(ui, "Save box").clicked() {
                let v: Option<Vec<f64>> = self.bb.iter().map(|s| parse(s)).collect();
                let Some(v) = v else {
                    self.message = Some((false, "Every field must be a number.".into()));
                    return;
                };
                if (0..3).any(|i| v[i + 3] < v[i]) {
                    self.message = Some((false, "bbMax must be at least bbMin on every axis.".into()));
                    return;
                }
                match mdl_edit::set_bounding_box(mdl, [v[0], v[1], v[2]], [v[3], v[4], v[5]]) {
                    Ok(text) => {
                        let file = self.file.clone();
                        ev = self.write(&file, text, protected, backup, "Saved the bounding box");
                    }
                    Err(e) => self.message = Some((false, e.to_string())),
                }
            }
        });
        ev
    }

    fn nodes_tab(
        &mut self,
        ui: &mut egui::Ui,
        mdl: &Mdl,
        protected: &[PathBuf],
        backup: &Path,
    ) -> EditEvent {
        let lods = mdl.lods().len();
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("LOD");
            for l in 0..lods {
                if ui
                    .selectable_label(self.node_lod == l, l.to_string())
                    .clicked()
                {
                    self.node_lod = l;
                    self.node_index = 0;
                    changed = true;
                }
            }
            ui.add_space(12.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.node_filter)
                    .hint_text("filter nodes")
                    .desired_width(140.0),
            );
        });
        let nodes = mdl.nodes(self.node_lod);
        let filter = self.node_filter.to_lowercase();
        let shown: Vec<usize> = (0..nodes.len())
            .filter(|i| filter.is_empty() || nodes[*i].node_path.to_lowercase().contains(&filter))
            .collect();
        let mut ev = EditEvent::None;
        ui.columns(2, |cols| {
            egui::ScrollArea::vertical()
                .id_salt("nodes")
                .max_height(300.0)
                .show(&mut cols[0], |ui| {
                    for i in &shown {
                        let n = &nodes[*i];
                        let depth = n.node_path.matches('/').count();
                        let name = n.node_path.rsplit('/').next().unwrap_or("");
                        if ui
                            .selectable_label(
                                self.node_index == *i,
                                format!("{}{name}", "  ".repeat(depth)),
                            )
                            .on_hover_text(&n.node_path)
                            .clicked()
                        {
                            self.node_index = *i;
                            changed = true;
                        }
                    }
                });
            let ui = &mut cols[1];
            ui.strong("Transform (relative to the parent node)");
            egui::Grid::new("trs").num_columns(4).show(ui, |ui| {
                for (row, name) in ["Move (m)", "Rotate (°)", "Scale"].iter().enumerate() {
                    ui.label(*name);
                    for k in 0..3 {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.trs[row * 3 + k])
                                .desired_width(56.0),
                        );
                    }
                    ui.end_row();
                }
            });
            ui.weak("Rotation is about X, then Y, then Z. Z is up; vehicles point along X.");
            ui.horizontal(|ui| {
                if theme::button(ui, "Reset")
                    .on_hover_text("Back to what the file says")
                    .clicked()
                {
                    changed = true;
                }
                if theme::primary(ui, "Save transform").clicked() {
                    let v: Option<Vec<f64>> = self.trs.iter().map(|s| parse(s)).collect();
                    match v {
                        None => {
                            self.message = Some((false, "Every field must be a number.".into()))
                        }
                        Some(v) => {
                            let trs = Trs {
                                translate: [v[0], v[1], v[2]],
                                rotate_deg: [v[3], v[4], v[5]],
                                scale: [v[6], v[7], v[8]],
                            };
                            match mdl_edit::set_node_transf(
                                mdl,
                                self.node_lod,
                                self.node_index,
                                &trs.to_matrix(),
                            ) {
                                Ok(text) => {
                                    let name = nodes
                                        .get(self.node_index)
                                        .map(|n| n.node_path.clone())
                                        .unwrap_or_default();
                                    let file = self.file.clone();
                                    ev = self.write(
                                        &file,
                                        text,
                                        protected,
                                        backup,
                                        &format!("Saved the transform of \"{name}\""),
                                    );
                                }
                                Err(e) => self.message = Some((false, e.to_string())),
                            }
                        }
                    }
                }
            });
        });
        if changed {
            self.load_node(mdl);
        }
        ev
    }

    fn materials_tab(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        protected: &[PathBuf],
        backup: &Path,
    ) -> EditEvent {
        let mut uniq: Vec<String> = Vec::new();
        for r in mdl.material_refs() {
            if !uniq.contains(&r.path) {
                uniq.push(r.path);
            }
        }
        let (me_file, me_at) = (self.file.clone(), self.at.clone());
        let find = move |p: &str| scene::find_ref(ws, &me_file, me_at.as_ref(), p).ok();
        let mut ev = EditEvent::None;
        ui.columns(2, |cols| {
            egui::ScrollArea::vertical().id_salt("mats").max_height(320.0).show(&mut cols[0], |ui| {
                for p in &uniq {
                    let name = p.rsplit('/').next().unwrap_or(p);
                    let sel = self.material.as_deref() == Some(p.as_str());
                    if ui.selectable_label(sel, name).on_hover_text(p).clicked() {
                        self.material = Some(p.clone());
                        self.message = None;
                        if let Some(m) = find(p).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| Mtl::parse(s).ok()) {
                            self.mat_type = m.material_type().unwrap_or("").to_string();
                            self.mat_order = f(mdl_edit::material_order(&m));
                        }
                    }
                }
            });
            let ui = &mut cols[1];
            let Some(sel) = self.material.clone() else {
                ui.weak("Pick a material on the left.");
                return;
            };
            let Some(file) = find(&sel) else {
                ui.colored_label(theme::p().err, "This material's file wasn't found.");
                return;
            };
            if let Err(why) = fileops::source_of(ws, &file).map(|_| ()).and_then(|_| {
                if tpf3_formats::write::is_protected(&file, protected) {
                    Err("it's in the game folder or the Mod Hub, which the editor never changes".to_string())
                } else {
                    Ok(())
                }
            }) {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.colored_label(theme::p().warn, format!("Read only: {why}. Copy it into this mod first (right-click it in the Materials list)."));
                return;
            }
            let Some(mtl) = std::fs::read_to_string(&file).ok().and_then(|s| Mtl::parse(s).ok()) else {
                ui.colored_label(theme::p().err, "This material can't be read.");
                return;
            };
            ui.strong(sel.rsplit('/').next().unwrap_or(&sel));
            ui.horizontal(|ui| {
                ui.label("Order");
                ui.add(egui::TextEdit::singleline(&mut self.mat_order).desired_width(50.0))
                    .on_hover_text("Draw order: materials with a higher order are drawn later (useful for glass and decals over a body).");
            });
            ui.label("Type");
            let here = KNOWN_TYPES.iter().position(|t| *t == self.mat_type);
            if let Some(i) = theme::dropdown(ui, "mat-type", 300.0, KNOWN_TYPES, here, &self.mat_type) {
                self.mat_type = KNOWN_TYPES[i].to_string();
            }
            let maps: Vec<String> = mtl.textures().iter().map(|t| t.map.clone()).collect();
            let dropped = mdl_edit::maps_dropped_by(&self.mat_type, &maps);
            if !dropped.is_empty() {
                ui.colored_label(
                    theme::p().warn,
                    format!("This type probably doesn't use: {}. They stay in the file but may not show.", dropped.join(", ")),
                );
            }
            if tpf3_formats::mtl::type_needs_uv1(&self.mat_type) {
                ui.weak("_UV1_ types need meshes with a second UV set; Validate checks this.");
            }
            ui.horizontal(|ui| {
                if theme::primary(ui, "Save material").clicked() {
                    let Some(order) = parse(&self.mat_order) else {
                        self.message = Some((false, "Order must be a number.".into()));
                        return;
                    };
                    let mut text = mtl.file.src.clone();
                    if mtl.material_type() != Some(self.mat_type.as_str()) && !self.mat_type.is_empty() {
                        match mdl_edit::set_material_type(&mtl, &self.mat_type) {
                            Ok(s) => text = s,
                            Err(e) => {
                                self.message = Some((false, e.to_string()));
                                return;
                            }
                        }
                    }
                    if mdl_edit::material_order(&mtl) != order {
                        match Mtl::parse(text.clone()).map_err(|e| e.to_string()).and_then(|m| mdl_edit::set_material_order(&m, order).map_err(|e| e.to_string())) {
                            Ok(s) => text = s,
                            Err(e) => {
                                self.message = Some((false, e));
                                return;
                            }
                        }
                    }
                    if text == mtl.file.src {
                        self.message = Some((true, "Nothing changed.".into()));
                        return;
                    }
                    ev = self.write(&file, text, protected, backup, "Saved the material");
                }
            });
            ui.add_space(6.0);
            ui.weak("Templates (dirt/rust, interior/exterior) aren't here yet: the docs only name them and point to the game's meta_material.lua, whose contents aren't documented.");
        });
        ev
    }

    fn group_tab(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        protected: &[PathBuf],
        backup: &Path,
    ) -> EditEvent {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.label("Variants of a vehicle can share one entry in the Vehicle Store. Each variant names the group's menu model in transportVehicle.groupFileName (relative to its own .mdl). The menu model is never sold itself: multipleUnitOnly = true and no groupFileName.");
        ui.add_space(4.0);
        if mdl_edit::is_multiple_unit_only(mdl) {
            ui.colored_label(theme::p().accent, "This model is never sold on its own (multipleUnitOnly = true): it can be a group's menu model, or a car sold only in units.");
        }
        let mut ev = EditEvent::None;
        ui.horizontal(|ui| {
            ui.label("groupFileName");
            ui.add(
                egui::TextEdit::singleline(&mut self.group)
                    .desired_width(260.0)
                    .hint_text("e.g. my_bus_group.mdl"),
            );
        });
        if !self.group.trim().is_empty() {
            let exists = self
                .file
                .parent()
                .map(|d| d.join(self.group.trim()).is_file())
                .unwrap_or(false)
                || scene::find_ref(ws, &self.file, self.at.as_ref(), self.group.trim()).is_ok();
            if !exists {
                ui.colored_label(
                    theme::p().warn,
                    "That file wasn't found next to this model.",
                );
            }
        }
        ui.horizontal(|ui| {
            if theme::primary(ui, "Save group").clicked() {
                let g = self.group.trim();
                match mdl_edit::set_group_file_name(mdl, (!g.is_empty()).then_some(g)) {
                    Ok(text) => {
                        let file = self.file.clone();
                        ev = self.write(&file, text, protected, backup, if g.is_empty() { "Took the model out of its store group" } else { "Saved the store group" });
                    }
                    Err(e) => self.message = Some((false, e)),
                }
            }
            if theme::button(ui, "Make a menu model for a new group…")
                .on_hover_text("Copy this model to <name>_group.mdl next to it, set the copy to never be sold, and point this model at it")
                .clicked()
            {
                ev = self.make_group(ws, mdl, protected, backup);
            }
        });
        ev
    }

    fn make_group(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        protected: &[PathBuf],
        backup: &Path,
    ) -> EditEvent {
        let Ok(from) = fileops::source_of(ws, &self.file) else {
            self.message = Some((
                false,
                "This model isn't a loose file of the open mod.".into(),
            ));
            return EditEvent::None;
        };
        if let Err(e) = mdl_edit::make_menu_model(mdl) {
            self.message = Some((false, e));
            return EditEvent::None;
        }
        let stem = self
            .file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = format!("{stem}_group.mdl");
        let to = match from.content_path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{name}"),
            None => name.clone(),
        };
        let mut plan = match fileops::plan(ws, Op::Copy, &self.file, &to, &[], &[], false) {
            Ok(p) => p,
            Err(e) => {
                self.message = Some((false, format!("Couldn't make the copy: {e}")));
                return EditEvent::None;
            }
        };
        match Mdl::parse(plan.contents.clone())
            .map_err(|e| e.to_string())
            .and_then(|m| mdl_edit::make_menu_model(&m))
        {
            Ok(s) => plan.contents = s,
            Err(e) => {
                self.message = Some((false, e));
                return EditEvent::None;
            }
        }
        if let Err(e) = fileops::apply(&plan, backup, protected.to_vec()) {
            self.message = Some((false, format!("Couldn't make the copy: {e}")));
            return EditEvent::None;
        }
        // Re-read: the copy didn't change this model, but be safe.
        let cur = std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|s| Mdl::parse(s).ok());
        let Some(cur) = cur else {
            self.message = Some((
                false,
                "Made the menu model, but couldn't re-read this model.".into(),
            ));
            return EditEvent::None;
        };
        match mdl_edit::set_group_file_name(&cur, Some(&name)) {
            Ok(text) => {
                self.group = name.clone();
                let file = self.file.clone();
                self.write(
                    &file,
                    text,
                    protected,
                    backup,
                    &format!("Made {name} (never sold) and put this model in its group"),
                )
            }
            Err(e) => {
                self.message = Some((false, e));
                EditEvent::None
            }
        }
    }
}
