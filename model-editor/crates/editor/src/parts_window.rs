//! The Parts panel: take parts off the open model, and put parts from other
//! models on it.
//!
//! - **Remove**: click parts in the 3D view (or tick them in the list). *Loose
//!   pieces* picks one connected piece of a larger mesh instead, for a headlight
//!   that's part of the body's mesh.
//! - **Add**: pick a model, tick its parts, click the spot on this model. A ghost
//!   shows where they'll go; copies for the other side and end go along.
//!
//! The work is done by [`tf3_formats::parts`]; every change can be undone from the
//! status bar.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, RichText};
use tf3_formats::fileops::Done;
use tf3_formats::livery::list_vehicle_models;
use tf3_formats::mdl::Mdl;
use tf3_formats::panto;
use tf3_formats::parts::{
    self, across, leaf, AddSpec, Change, Copy, Cut, PartGeometry, RemoveOptions, SourceModel,
    Target,
};
use tf3_formats::path::{Resolved, Scope};
use tf3_formats::workspace::{Location, ModFolder, Workspace};

use crate::model_tree;
use crate::theme;
use crate::viewport::{Extra, Pick, Viewport};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Remove,
    Add,
}

pub enum PartsEvent {
    None,
    Close,
    /// The model was changed on disk.
    Written(Done),
}

/// A model parts can be taken from.
struct Listed {
    at: Resolved,
    /// `mod: path`, lower case, for the filter.
    search: String,
    label: String,
}

struct Source {
    file: PathBuf,
    at: Resolved,
    mdl: Mdl,
}

pub struct PartsWindow {
    pub file: PathBuf,
    at: Resolved,
    tab: Tab,
    /// The model text and scene the picks below belong to.
    seen: (String, u64, usize),
    message: Option<(bool, String)>,
    notes: Vec<String>,
    /// The 3D highlight needs drawing again.
    dirty: bool,

    // Remove
    loose: bool,
    nodes: BTreeSet<usize>,
    /// Picked triangles, by part of the scene.
    pieces: BTreeMap<usize, HashSet<usize>>,
    /// Loose piece of each triangle, by part of the scene (worked out when clicked).
    piece_ids: HashMap<usize, Vec<u32>>,
    with_attached: bool,
    lights_too: bool,
    skip_lods: BTreeSet<usize>,
    filter: String,

    // Add
    models: Option<Vec<Listed>>,
    models_rx: Option<Receiver<Vec<Listed>>>,
    models_open: bool,
    models_filter: String,
    /// Only list models with a pantograph, and pick that right away.
    only_pantos: bool,
    /// Which of `models` have one, once looked through.
    pantos: Option<HashSet<usize>>,
    pantos_rx: Option<Receiver<HashSet<usize>>>,
    /// Where the next pantograph goes: the middle of a well's floor, and the part
    /// to attach it to.
    well_floor: Option<([f64; 3], String)>,
    source: Option<Source>,
    source_nodes: BTreeSet<usize>,
    source_filter: String,
    source_attached: bool,
    geometry: PartGeometry,
    pos: [f64; 3],
    rot: [f64; 3],
    scale: f64,
    /// It has been put somewhere, so picking another part keeps the spot.
    placed: bool,
    parent: String,
    other_side: bool,
    other_end: bool,
    faces_side: bool,
    bring_lights: bool,
    lods: Vec<bool>,
    /// What was last added, so the same thing isn't added twice by accident.
    added: Option<String>,
    /// The model text before the last change, to notice when it's undone.
    before: Option<String>,
}

impl PartsWindow {
    pub fn new(file: &Path, at: Resolved, tab: Tab) -> Self {
        PartsWindow {
            file: file.to_path_buf(),
            at,
            tab,
            seen: (String::new(), 0, 0),
            message: None,
            notes: Vec::new(),
            dirty: true,
            loose: false,
            nodes: BTreeSet::new(),
            pieces: BTreeMap::new(),
            piece_ids: HashMap::new(),
            with_attached: false,
            lights_too: true,
            skip_lods: BTreeSet::new(),
            filter: String::new(),
            models: None,
            models_rx: None,
            models_open: true,
            models_filter: String::new(),
            only_pantos: false,
            pantos: None,
            pantos_rx: None,
            well_floor: None,
            source: None,
            source_nodes: BTreeSet::new(),
            source_filter: String::new(),
            source_attached: true,
            geometry: PartGeometry::default(),
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: 1.0,
            placed: false,
            parent: String::new(),
            other_side: false,
            other_end: false,
            faces_side: false,
            bring_lights: true,
            lods: Vec::new(),
            added: None,
            before: None,
        }
    }

    /// Straight to choosing a pantograph for the well just cut, whose floor's
    /// middle is `floor`.
    pub fn for_well(&mut self, floor: [f64; 3], parent: String) {
        self.only_pantos = true;
        self.well_floor = Some((floor, parent));
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        view: &mut Viewport,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> PartsEvent {
        view.picking = true;
        let lod = view.scene().map_or(self.seen.2, |s| s.lod);
        // Picks are numbers into one version of one LOD: drop them when that changes.
        if self.seen.0 != mdl.file.src || self.seen.2 != lod {
            self.nodes.clear();
            self.pieces.clear();
            self.dirty = true;
        }
        if self.seen.1 != view.loads {
            // Meshes may have changed on disk too.
            self.pieces.clear();
            self.piece_ids.clear();
            self.dirty = true;
        }
        if self.seen.0 != mdl.file.src || self.seen.1 != view.loads || self.seen.2 != lod {
            if self.seen.0 != mdl.file.src && self.before.as_ref() == Some(&mdl.file.src) {
                // Undone.
                self.before = None;
                self.added = None;
                self.message = None;
                self.notes.clear();
                self.dirty = true;
            }
            self.seen = (mdl.file.src.clone(), view.loads, lod);
        }
        let n_lods = mdl.lods().len();
        if self.lods.len() != n_lods {
            self.lods = (0..n_lods).map(|l| l < 2).collect();
        }
        if let Some(p) = view.picked.take() {
            self.message = None;
            self.notes.clear();
            match self.tab {
                Tab::Remove => self.pick_to_remove(&p, view),
                Tab::Add => self.pick_spot(&p, mdl, view),
            }
        }

        let mut open = true;
        let mut change: Option<Result<Change, String>> = None;
        let ctx = ui.ctx().clone();
        egui::Panel::right("parts-panel")
            .resizable(true)
            .default_size(370.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::section_label(ui, "Parts");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::button(ui, "×").on_hover_text("Close").clicked() {
                            open = false;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    for (t, name) in [(Tab::Remove, "Remove parts"), (Tab::Add, "Add parts")] {
                        if ui.selectable_label(self.tab == t, name).clicked() && self.tab != t {
                            self.tab = t;
                            self.message = None;
                            self.notes.clear();
                            self.dirty = true;
                        }
                    }
                });
                ui.separator();
                change = match self.tab {
                    Tab::Remove => {
                        let tall = ui.available_height() - self.message_room();
                        egui::ScrollArea::vertical()
                            .id_salt("remove-tab")
                            .max_height(tall)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_max_height(tall);
                                self.remove_tab(ui, ws, mdl, lod, view)
                            })
                            .inner
                    }
                    Tab::Add => self.add_tab(ui, ws, mdl),
                };
                ui.scope(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    if let Some((ok, m)) = &self.message {
                        ui.add_space(4.0);
                        ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
                    }
                    for n in &self.notes {
                        ui.label(RichText::new(format!("• {n}")).small());
                    }
                });
            });

        if std::mem::take(&mut self.dirty) {
            let extras = match self.tab {
                Tab::Remove => self.highlight(mdl, lod, view),
                Tab::Add if self.already_added() => Vec::new(),
                Tab::Add => self.ghost(),
            };
            view.set_extras(&extras);
            ctx.request_repaint();
        }

        if let Some(c) = change {
            let r = c.and_then(|c| {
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
                    if self.tab == Tab::Add {
                        self.added = Some(self.add_key());
                    }
                    self.before = Some(mdl.file.src.clone());
                    return PartsEvent::Written(done);
                }
                Err(e) => {
                    self.notes.clear();
                    self.message = Some((false, format!("Nothing was changed: {e}.")));
                }
            }
        }
        if open {
            PartsEvent::None
        } else {
            PartsEvent::Close
        }
    }

    /// Height kept free under the tab for the message and its notes.
    fn message_room(&self) -> f32 {
        if self.message.is_none() && self.notes.is_empty() {
            8.0
        } else {
            60.0 + 34.0 * self.notes.len() as f32
        }
    }

    // ----- Remove -----

    fn pick_to_remove(&mut self, p: &Pick, view: &Viewport) {
        let Some(part) = view.scene().and_then(|s| s.parts.get(p.part)) else {
            return;
        };
        self.dirty = true;
        if !self.loose {
            let was = self.nodes.contains(&part.node);
            if !p.add {
                self.nodes.clear();
            }
            if was {
                self.nodes.remove(&part.node);
            } else {
                self.nodes.insert(part.node);
            }
            return;
        }
        let ids = self
            .piece_ids
            .entry(p.part)
            .or_insert_with(|| parts::loose_pieces(&part.positions));
        let id = ids[p.triangle];
        let piece: Vec<usize> = (0..ids.len()).filter(|t| ids[*t] == id).collect();
        let was = self
            .pieces
            .get(&p.part)
            .is_some_and(|s| s.contains(&p.triangle));
        if !p.add {
            self.pieces.clear();
        }
        let set = self.pieces.entry(p.part).or_default();
        for t in piece {
            if was {
                set.remove(&t);
            } else {
                set.insert(t);
            }
        }
        self.pieces.retain(|_, s| !s.is_empty());
    }

    /// Add every loose piece of the same nodes that lies inside the box round what's
    /// picked: the lens and reflector inside a lamp's ring, for example.
    fn grow(&mut self, view: &Viewport) {
        let Some(sc) = view.scene() else { return };
        const ROOM: f32 = 0.03;
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut nodes = BTreeSet::new();
        for (pi, tris) in &self.pieces {
            let Some(p) = sc.parts.get(*pi) else { continue };
            nodes.insert(p.node);
            for v in tris.iter().flat_map(|t| &p.positions[t * 3..t * 3 + 3]) {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k] - ROOM);
                    hi[k] = hi[k].max(v[k] + ROOM);
                }
            }
        }
        for (pi, p) in sc.parts.iter().enumerate() {
            if !nodes.contains(&p.node) {
                continue;
            }
            let ids = self
                .piece_ids
                .entry(pi)
                .or_insert_with(|| parts::loose_pieces(&p.positions));
            let mut outside: HashSet<u32> = HashSet::new();
            for (i, v) in p.positions.iter().enumerate() {
                if (0..3).any(|k| v[k] < lo[k] || v[k] > hi[k]) {
                    outside.insert(ids[i / 3]);
                }
            }
            let inside = (0..ids.len()).filter(|t| !outside.contains(&ids[*t]));
            self.pieces.entry(pi).or_default().extend(inside);
        }
        self.pieces.retain(|_, s| !s.is_empty());
        self.dirty = true;
    }

    fn highlight(&self, mdl: &Mdl, lod: usize, view: &Viewport) -> Vec<Extra> {
        let Some(sc) = view.scene() else {
            return Vec::new();
        };
        let mut triangles = Vec::new();
        if self.loose {
            for (pi, tris) in &self.pieces {
                if let Some(p) = sc.parts.get(*pi) {
                    for t in tris {
                        triangles.extend_from_slice(&p.positions[t * 3..t * 3 + 3]);
                    }
                }
            }
        } else {
            let going = self.going(mdl, lod);
            for p in sc.parts.iter().filter(|p| going.contains(&p.node)) {
                triangles.extend_from_slice(&p.positions);
            }
        }
        vec![Extra {
            triangles,
            color: theme::p().warn,
            alpha: 0.85,
        }]
    }

    /// Every node that goes, with the parts attached to it if those go too. A
    /// group that draws nothing itself always means what's in it.
    fn going(&self, mdl: &Mdl, lod: usize) -> BTreeSet<usize> {
        let nodes = mdl.nodes(lod);
        let drawn: HashSet<usize> = mdl.placed_nodes(lod).iter().map(|p| p.node).collect();
        self.nodes
            .iter()
            .filter(|i| **i < nodes.len())
            .flat_map(|&i| {
                if self.with_attached || !drawn.contains(&i) {
                    parts::subtree(&nodes, i)
                } else {
                    vec![i]
                }
            })
            .collect()
    }

    fn remove_tab(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        lod: usize,
        view: &Viewport,
    ) -> Option<Result<Change, String>> {
        ui.horizontal(|ui| {
            for (l, name, hint) in [
                (false, "Whole parts", "Parts that are separate in the model file, such as a headlight unit or a pantograph"),
                (true, "Loose pieces", "One connected piece of a larger mesh, such as a lamp or handrail that belongs to the body's mesh"),
            ] {
                if ui.radio(self.loose == l, name).on_hover_text(hint).clicked() {
                    self.loose = l;
                    self.dirty = true;
                }
            }
        });
        wrapped(
            ui,
            "Click it in the 3D view. Hold Shift to pick several; click again to let go.",
        );
        ui.add_space(4.0);
        if self.loose {
            return self.pieces_ui(ui, ws, mdl, lod, view);
        }

        let nodes = mdl.nodes(lod);
        let drawn: HashSet<usize> = mdl.placed_nodes(lod).iter().map(|p| p.node).collect();
        ui.horizontal(|ui| {
            ui.label(format!("Parts in LOD {lod}"));
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("filter")
                    .desired_width(150.0),
            );
        });
        // Leaves room for the choices and the button below.
        let list_h = (ui.available_height() - 190.0).max(110.0);
        let terms = model_tree::terms(&self.filter);
        let shown: Vec<usize> = (1..nodes.len())
            .filter(|i| model_tree::matches(&nodes[*i].node_path.to_lowercase(), &terms))
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("remove-list")
            .max_height(list_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for &i in &shown {
                    let mut on = self.nodes.contains(&i);
                    if node_row(ui, &nodes[i].node_path, drawn.contains(&i), &mut on) {
                        if on {
                            self.nodes.insert(i);
                        } else {
                            self.nodes.remove(&i);
                        }
                        self.dirty = true;
                    }
                }
            });
        ui.separator();
        if self.nodes.is_empty() {
            ui.weak("Nothing picked yet.");
            return None;
        }
        let going = self.going(mdl, lod);
        let picked: Vec<&str> = self
            .nodes
            .iter()
            .map(|i| leaf(&nodes[*i].node_path))
            .collect();
        wrapped(ui, &format!("Picked: {}", picked.join(", ")));
        let attached: usize = self
            .nodes
            .iter()
            .flat_map(|&i| parts::subtree(&nodes, i))
            .collect::<BTreeSet<_>>()
            .len()
            - self.nodes.len();
        if attached > 0
            && ui
                .checkbox(
                    &mut self.with_attached,
                    format!("Also the {attached} attached to it"),
                )
                .on_hover_text("Parts further down the tree, such as the axles of a bogie")
                .changed()
        {
            self.dirty = true;
        }
        ui.checkbox(&mut self.lights_too, "Also its light sources and labels")
            .on_hover_text("Light beams and text boards that sit on a removed part would otherwise stay, hanging in the air");

        // The same parts in the other LODs.
        let mut targets: Vec<Target> = going.iter().map(|&node| Target { lod, node }).collect();
        let drawn_going: Vec<usize> = going
            .iter()
            .copied()
            .filter(|i| drawn.contains(i))
            .collect();
        for other in (0..mdl.lods().len()).filter(|l| *l != lod) {
            let there: BTreeSet<usize> = going
                .iter()
                .filter_map(|&i| parts::twin(mdl, lod, i, other))
                .collect();
            let found = drawn_going
                .iter()
                .filter(|&&i| parts::twin(mdl, lod, i, other).is_some())
                .count();
            if found == 0 {
                ui.weak(format!("LOD {other}: no such part there"))
                    .on_hover_text("It may be merged into a bigger mesh in this LOD. Switch the preview to it and look; Loose pieces can often take it out.");
                continue;
            }
            let mut on = !self.skip_lods.contains(&other);
            let label = if found == drawn_going.len() {
                format!("Also in LOD {other}")
            } else {
                format!(
                    "Also in LOD {other} ({found} of {} found)",
                    drawn_going.len()
                )
            };
            if ui.checkbox(&mut on, label).changed() {
                if on {
                    self.skip_lods.remove(&other);
                } else {
                    self.skip_lods.insert(other);
                }
            }
            if on {
                targets.extend(there.into_iter().map(|node| Target { lod: other, node }));
            }
        }
        ui.add_space(4.0);
        theme::primary(ui, "Remove from the model")
            .clicked()
            .then(|| {
                parts::remove_parts(
                    mdl,
                    &targets,
                    RemoveOptions {
                        with_children: false,
                        lights_and_labels: self.lights_too,
                    },
                )
            })
    }

    fn pieces_ui(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        lod: usize,
        view: &Viewport,
    ) -> Option<Result<Change, String>> {
        let n: usize = self.pieces.values().map(HashSet::len).sum();
        if n == 0 {
            ui.weak("Nothing picked yet.");
            return None;
        }
        let sc = view.scene()?;
        // By node, then sub-mesh.
        let mut cuts: BTreeMap<usize, Cut> = BTreeMap::new();
        for (pi, tris) in &self.pieces {
            let p = sc.parts.get(*pi)?;
            cuts.entry(p.node)
                .or_default()
                .insert(p.submesh, tris.clone());
        }
        let nodes = mdl.nodes(lod);
        let names: Vec<&str> = cuts
            .keys()
            .filter_map(|i| nodes.get(*i))
            .map(|n| leaf(&n.node_path))
            .collect();
        let total: usize = sc
            .parts
            .iter()
            .filter(|p| cuts.contains_key(&p.node))
            .map(|p| p.positions.len() / 3)
            .sum();
        wrapped(
            ui,
            &format!(
                "Picked {n} of the {total} triangles of {}",
                names.join(", ")
            ),
        );
        if n == total {
            wrapped(ui, "That's all of it: use Whole parts instead.");
            return None;
        }
        if theme::button(ui, "Also pick what's inside it")
            .on_hover_text("Adds the other loose pieces of the same part that lie inside the picked one's box, such as the lens inside a lamp's ring")
            .clicked()
        {
            self.grow(view);
        }
        ui.weak(format!("This changes LOD {lod} only."))
            .on_hover_text("From further away the game shows the other LODs. Pick one in the preview's LOD box to cut the piece out there too.");
        ui.add_space(4.0);
        theme::primary(ui, "Cut out of the mesh")
            .on_hover_text("Writes a copy of the mesh without these pieces beside the model, and points the model at it. The old mesh stays as it is.")
            .clicked()
            .then(|| {
                let cuts: Vec<(usize, Cut)> = cuts.into_iter().collect();
                parts::cut_pieces(ws, &self.file, &self.at, mdl, lod, &cuts)
            })
    }

    // ----- Add -----

    fn use_source(&mut self, s: Source) {
        self.source = Some(s);
        self.source_nodes.clear();
        self.geometry = PartGeometry::default();
        self.placed = false;
        self.models_open = false;
        self.message = None;
        self.notes.clear();
        self.dirty = true;
    }

    /// Tick the first pantograph of the chosen model, and stand it in the well.
    fn take_pantograph(&mut self, ws: &Workspace) {
        let Some(s) = &self.source else { return };
        let from = SourceModel {
            file: &s.file,
            at: &s.at,
            mdl: &s.mdl,
        };
        self.source_nodes = panto::first(ws, &from).into_iter().collect();
        self.source_attached = true;
        self.reload_geometry(ws);
        if self.source_nodes.is_empty() {
            self.message = Some((
                false,
                "Its pantograph's meshes can't be read. Try another model.".into(),
            ));
            return;
        }
        if let Some((floor, parent)) = &self.well_floor {
            let tall = self.geometry.hi[2] - self.geometry.lo[2];
            self.pos = [floor[0], floor[1], floor[2] + tall / 2.0].map(round);
            self.parent = parent.clone();
            self.placed = true;
        }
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

    fn read_source(&mut self, ws: &Workspace, file: PathBuf, at: Resolved) {
        let r = std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()));
        match r {
            Ok(mdl) => {
                self.use_source(Source { file, at, mdl });
                if self.only_pantos {
                    self.take_pantograph(ws);
                }
            }
            Err(e) => self.message = Some((false, format!("Can't read that model: {e}"))),
        }
    }

    fn reload_geometry(&mut self, ws: &Workspace) {
        let Some(s) = &self.source else { return };
        let from = SourceModel {
            file: &s.file,
            at: &s.at,
            mdl: &s.mdl,
        };
        let nodes: Vec<usize> = self.source_nodes.iter().copied().collect();
        self.geometry = parts::geometry(ws, &from, 0, &nodes, self.source_attached);
        if !self.placed {
            self.pos = self.geometry.center().map(round);
        }
        self.dirty = true;
    }

    fn placement(&self) -> [f64; 16] {
        parts::placement(self.geometry.center(), self.pos, self.rot, self.scale)
    }

    /// (other end, other side) of every copy asked for, the first one first.
    fn spots(&self) -> Vec<(bool, bool)> {
        let mut v = vec![(false, false)];
        if self.other_side {
            v.push((false, true));
        }
        if self.other_end {
            v.push((true, false));
            if self.other_side {
                v.push((true, true));
            }
        }
        v
    }

    fn places(&self) -> Vec<(bool, bool, [f64; 16])> {
        let m = self.placement();
        let c = self.geometry.center();
        self.spots()
            .into_iter()
            .map(|(end, side)| {
                let p = if end || side {
                    parts::other_place(&m, c, end, side, self.faces_side)
                } else {
                    m
                };
                (end, side, p)
            })
            .collect()
    }

    /// Everything that decides what the Add button would write.
    fn add_key(&self) -> String {
        format!(
            "{:?}",
            (
                self.source.as_ref().map(|s| &s.file),
                &self.source_nodes,
                self.source_attached,
                self.places(),
                &self.parent,
                &self.lods,
            )
        )
    }

    fn already_added(&self) -> bool {
        self.added
            .as_ref()
            .is_some_and(|key| *key == self.add_key())
    }

    fn ghost(&self) -> Vec<Extra> {
        self.places()
            .into_iter()
            .map(|(_, _, m)| Extra {
                triangles: self
                    .geometry
                    .triangles
                    .iter()
                    .map(|p| parts::apply(&m, p.map(f64::from)).map(|v| v as f32))
                    .collect(),
                color: theme::p().accent,
                alpha: 0.9,
            })
            .collect()
    }

    /// A click on the model: rest the part on that surface.
    fn pick_spot(&mut self, p: &Pick, mdl: &Mdl, view: &Viewport) {
        if self.geometry.triangles.is_empty() {
            self.message = Some((
                false,
                "Tick a part to add first, then click its spot.".into(),
            ));
            return;
        }
        let n = p.normal.map(f64::from);
        // How far the turned and scaled box reaches from its centre along the normal.
        let m = self.placement();
        let half = [0, 1, 2].map(|k| (self.geometry.hi[k] - self.geometry.lo[k]) / 2.0);
        let reach: f64 = (0..3)
            .map(|c| {
                let along: f64 = (0..3).map(|r| m[c * 4 + r] * n[r]).sum();
                along.abs() * half[c]
            })
            .sum();
        self.pos = [0, 1, 2].map(|k| round(f64::from(p.point[k]) + n[k] * reach));
        self.placed = true;
        self.faces_side = n[1].abs() > n[0].abs();
        self.dirty = true;
        // Attach it to what was clicked, but not to something that rolls.
        let Some(part) = view.scene().and_then(|s| s.parts.get(p.part)) else {
            return;
        };
        let path = &part.node_path;
        let name = leaf(path);
        let rolls = rolling_parts(mdl).iter().any(|r| r == name);
        let on = if rolls {
            path.rsplit_once('/').map_or("", |(up, _)| leaf(up))
        } else {
            name
        };
        let nodes = mdl.nodes(0);
        self.parent = nodes
            .iter()
            .position(|n| leaf(&n.node_path) == on)
            .filter(|i| nodes[*i].parent.is_some())
            .map(|_| on.to_string())
            .unwrap_or_default();
    }

    fn poll_models(&mut self, ui: &egui::Ui, ws: &Workspace) {
        if self.models.is_none() && self.models_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            let (ws, ctx) = (ws.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let _ = tx.send(list_models(&ws));
                ctx.request_repaint();
            });
            self.models_rx = Some(rx);
        }
        if let Some(rx) = &self.models_rx {
            match rx.try_recv() {
                Ok(m) => {
                    self.models = Some(m);
                    self.models_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.models = Some(Vec::new());
                    self.models_rx = None;
                }
            }
        }
    }

    fn source_ui(&mut self, ui: &mut egui::Ui, ws: &Workspace, mdl: &Mdl) {
        ui.horizontal(|ui| {
            ui.strong("1. From");
            if let Some(s) = &self.source {
                let name = s.file.file_name().unwrap_or_default().to_string_lossy();
                ui.label(name).on_hover_text(s.at.to_string());
                if ui.button("Change…").clicked() {
                    self.models_open = !self.models_open;
                }
            }
        });
        if !self.models_open {
            return;
        }
        self.poll_models(ui, ws);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.models_filter)
                    .hint_text("search every model: mod or name")
                    .desired_width(210.0),
            );
            if ui
                .button("This model")
                .on_hover_text("Copy a part this model already has to another spot")
                .clicked()
            {
                self.use_source(Source {
                    file: self.file.clone(),
                    at: self.at.clone(),
                    mdl: mdl.clone(),
                });
            }
            if ui.button("Browse…").clicked() {
                if let Some(f) = rfd::FileDialog::new()
                    .add_filter("TF3 model", &["mdl"])
                    .pick_file()
                {
                    match ws.resolve_file(&f) {
                        Some(at) => self.read_source(ws, f, at),
                        None => {
                            self.message = Some((false, "That model isn't in the game or in a mod the editor knows. Add its folder in Settings first, so the game can find the part too.".into()))
                        }
                    }
                }
            }
        });
        ui.checkbox(&mut self.only_pantos, "Only models with a pantograph")
            .on_hover_text("Choosing one picks its first pantograph for you");
        if self.only_pantos {
            self.poll_pantos(ui, ws);
        }
        if self.only_pantos && self.models.is_some() && self.pantos.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Looking for pantographs…");
            });
            return;
        }
        let Some(models) = &self.models else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Looking for models…");
            });
            return;
        };
        let terms = model_tree::terms(&self.models_filter);
        let hits: Vec<usize> = (0..models.len())
            .filter(|i| model_tree::matches(&models[*i].search, &terms))
            .filter(|i| !self.only_pantos || self.pantos.as_ref().is_some_and(|p| p.contains(i)))
            .collect();
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .id_salt("source-models")
            .max_height(170.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                theme::visible_rows(ui, "source-rows", hits.len(), |ui, i| {
                    let m = &models[hits[i]];
                    if ui
                        .selectable_label(false, &m.label)
                        .on_hover_text(m.at.to_string())
                        .clicked()
                    {
                        chosen = Some(m.at.clone());
                    }
                });
                if hits.is_empty() {
                    ui.weak(if self.only_pantos && ws.base_content.is_none() {
                        "No model matches. The game's own aren't listed because its folder isn't set (Settings)."
                    } else {
                        "No model matches."
                    });
                }
            });
        if let Some(at) = chosen {
            match ws.locate(&at) {
                Location::Found(f) => self.read_source(ws, f, at),
                _ => self.message = Some((false, format!("{at} can't be opened."))),
            }
        }
    }

    fn add_tab(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
    ) -> Option<Result<Change, String>> {
        let mut result = None;
        egui::ScrollArea::vertical()
            .id_salt("add-tab")
            .max_height((ui.available_height() - self.message_room()).max(240.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                self.source_ui(ui, ws, mdl);
                if self.source.is_some() {
                    ui.separator();
                    self.parts_ui(ui, ws);
                    if !self.source_nodes.is_empty() {
                        ui.separator();
                        result = self.place_ui(ui, ws, mdl);
                    }
                }
            });
        result
    }

    fn parts_ui(&mut self, ui: &mut egui::Ui, ws: &Workspace) {
        let Some(s) = &self.source else { return };
        let nodes = s.mdl.nodes(0);
        let drawn: HashSet<usize> = s.mdl.placed_nodes(0).iter().map(|p| p.node).collect();
        ui.horizontal(|ui| {
            ui.strong("2. Parts");
            ui.add(
                egui::TextEdit::singleline(&mut self.source_filter)
                    .hint_text("filter, e.g. light or shoe")
                    .desired_width(170.0),
            );
        });
        let terms = model_tree::terms(&self.source_filter);
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("source-parts")
            .max_height(if self.source_nodes.is_empty() {
                240.0
            } else {
                105.0
            })
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (i, n) in nodes.iter().enumerate() {
                    // The root is offered only when it is the part itself.
                    if (n.parent.is_none() && !drawn.contains(&i))
                        || !model_tree::matches(&n.node_path.to_lowercase(), &terms)
                    {
                        continue;
                    }
                    let mut on = self.source_nodes.contains(&i);
                    if node_row(ui, &n.node_path, drawn.contains(&i), &mut on) {
                        if on {
                            self.source_nodes.insert(i);
                        } else {
                            self.source_nodes.remove(&i);
                        }
                        changed = true;
                    }
                }
            });
        changed |= ui
            .checkbox(
                &mut self.source_attached,
                "With everything attached to them",
            )
            .changed();
        if changed {
            self.reload_geometry(ws);
        }
        for p in &self.geometry.problems {
            ui.colored_label(theme::p().warn, p);
        }
    }

    fn place_ui(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
    ) -> Option<Result<Change, String>> {
        // The button sits here so it's always in reach, however long the panel.
        let label = match self.spots().len() {
            1 => "Add to the model".to_string(),
            n => format!("Add {n} to the model"),
        };
        let again = self.already_added();
        let add = ui
            .horizontal(|ui| {
                ui.strong("3. Place");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!again, |ui| theme::primary(ui, label).clicked())
                        .inner
                })
                .inner
            })
            .inner;
        wrapped(
            ui,
            if again {
                "Added. Click another spot, or change something here, to add one more."
            } else {
                "Click the spot on the model in the 3D view. The blue ghost shows where it goes."
            },
        );
        let mut moved = false;
        egui::Grid::new("place").num_columns(4).show(ui, |ui| {
            ui.label("Centre (m)").on_hover_text(
                "X is along the vehicle, Y across it, Z up. Drag a number, or click it to type.",
            );
            for (k, name) in ["x ", "y ", "z "].iter().enumerate() {
                moved |= ui
                    .add(
                        egui::DragValue::new(&mut self.pos[k])
                            .speed(0.005)
                            .max_decimals(3)
                            .prefix(*name),
                    )
                    .changed();
            }
            ui.end_row();
            ui.label("Turn (°)");
            for (k, name) in ["x ", "y ", "z "].iter().enumerate() {
                moved |= ui
                    .add(
                        egui::DragValue::new(&mut self.rot[k])
                            .speed(0.5)
                            .max_decimals(2)
                            .prefix(*name),
                    )
                    .changed();
            }
            ui.end_row();
            ui.label("Size");
            moved |= ui
                .add(
                    egui::DragValue::new(&mut self.scale)
                        .speed(0.005)
                        .range(0.01..=100.0)
                        .max_decimals(3)
                        .prefix("× "),
                )
                .changed();
            if ui
                .button("Turn 90°")
                .on_hover_text("Turn it a quarter round, seen from above")
                .clicked()
            {
                self.rot[2] = (self.rot[2] + 90.0 + 180.0).rem_euclid(360.0) - 180.0;
                moved = true;
            }
            if ui
                .button("Reset")
                .on_hover_text("Back to where it sits on its own model")
                .clicked()
            {
                self.placed = false;
                self.rot = [0.0; 3];
                self.scale = 1.0;
                self.pos = self.geometry.center().map(round);
                self.dirty = true;
            }
            ui.end_row();
        });
        if moved {
            self.placed = true;
            self.dirty = true;
        }
        ui.horizontal(|ui| {
            let a = ui.checkbox(&mut self.other_side, "Other side too");
            let b = ui
                .checkbox(&mut self.other_end, "Other end too")
                .on_hover_text(
                "Front/back events (lights that follow the driving direction) are swapped to match",
            );
            if a.changed() || b.changed() {
                self.dirty = true;
            }
        });
        if self.other_side || self.other_end {
            ui.horizontal(|ui| {
                for (v, name, hint) in [
                    (
                        false,
                        "Faces along the vehicle",
                        "Headlights, tail lights: turned round at the other end",
                    ),
                    (
                        true,
                        "Faces sideways",
                        "Shoe gear, mirrors, doors: turned round on the other side",
                    ),
                ] {
                    if ui
                        .radio(self.faces_side == v, name)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.faces_side = v;
                        self.dirty = true;
                    }
                }
            });
        }
        let nodes = mdl.nodes(0);
        ui.horizontal(|ui| {
            ui.label("Attach to").on_hover_text(
                "It moves with this part: shoe gear belongs on a bogie so that it turns in curves",
            );
            let name = if self.parent.is_empty() {
                "the vehicle itself"
            } else {
                self.parent.as_str()
            };
            let mut pick = None;
            egui::ComboBox::from_id_salt("attach")
                .selected_text(name)
                .width(180.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.parent.is_empty(), "the vehicle itself")
                        .clicked()
                    {
                        pick = Some(String::new());
                    }
                    for n in nodes.iter().skip(1) {
                        let l = leaf(&n.node_path);
                        if !l.starts_with('#')
                            && ui
                                .selectable_label(self.parent == l, l)
                                .on_hover_text(&n.node_path)
                                .clicked()
                        {
                            pick = Some(l.to_string());
                        }
                    }
                });
            if let Some(p) = pick {
                self.parent = p;
                self.dirty = true;
            }
        });
        // Copies elsewhere attach to the matching part there.
        let copies: Vec<Copy> = self
            .places()
            .into_iter()
            .map(|(end, side, place)| Copy {
                place,
                parent: if self.parent.is_empty() || !(end || side) {
                    self.parent.clone()
                } else {
                    parts::counterpart(mdl, &self.parent, |p| across(p, end, side))
                        .unwrap_or_else(|| self.parent.clone())
                },
                other_end: end,
                other_side: side,
            })
            .collect();
        let others: BTreeSet<&str> = copies
            .iter()
            .map(|c| c.parent.as_str())
            .filter(|p| *p != self.parent)
            .collect();
        if !others.is_empty() {
            ui.weak(format!(
                "Copies attach to {}",
                others.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        ui.horizontal(|ui| {
            ui.label("In LOD")
                .on_hover_text("LOD 0 is what you see close up. A part that's only in LOD 0 disappears as you zoom out.");
            for (l, on) in self.lods.iter_mut().enumerate() {
                self.dirty |= ui.checkbox(on, l.to_string()).changed();
            }
        });
        ui.checkbox(&mut self.bring_lights, "Bring its light sources")
            .on_hover_text("The beams attached to the part in its own model");

        let s = self.source.as_ref()?;
        if let Scope::Mod(id) = &s.at.scope {
            if !ws.is_current(&s.at.scope) {
                ui.scope(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.label(
                        RichText::new(format!("This part stays in \"{id}\", so your mod will need that mod. Nothing is copied. If you publish it, ask its author first and credit them."))
                            .small()
                            .color(theme::p().warn),
                    );
                });
            }
        }
        add.then(|| {
            let spec = AddSpec {
                from: SourceModel {
                    file: &s.file,
                    at: &s.at,
                    mdl: &s.mdl,
                },
                nodes: self.source_nodes.iter().copied().collect(),
                with_children: self.source_attached,
                lods: (0..self.lods.len()).filter(|l| self.lods[*l]).collect(),
                copies,
                lights: self.bring_lights,
            };
            parts::add_parts(ws, &self.at, mdl, &spec)
        })
    }
}

fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn wrapped(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::p().text_dim)).wrap());
}

/// One tickable node of a model, indented by how deep it sits. True if clicked.
fn node_row(ui: &mut egui::Ui, path: &str, drawn: bool, on: &mut bool) -> bool {
    let depth = path.matches('/').count().saturating_sub(1);
    let text = RichText::new(leaf(path));
    let text = if drawn {
        text
    } else {
        text.color(theme::p().muted)
    };
    ui.horizontal(|ui| {
        ui.add_space(depth as f32 * 12.0);
        ui.checkbox(on, text)
            .on_hover_text(if drawn {
                path.to_string()
            } else {
                format!("{path}\nA group: it draws nothing itself")
            })
            .changed()
    })
    .inner
}

/// The nodes the game rolls or steers as wheels.
fn rolling_parts(mdl: &Mdl) -> Vec<String> {
    let Some(meta) = mdl.table().get_table("metadata") else {
        return Vec::new();
    };
    ["roadVehicle", "railVehicle", "airVehicle"]
        .iter()
        .filter_map(|b| meta.get_table(b)?.get_table("config"))
        .flat_map(|c| ["axles", "wheels"].map(|k| c.get_table(k)))
        .flatten()
        .flat_map(|t| t.array())
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect()
}

/// Every model of the open mod, the game and the mods the editor knows.
fn list_models(ws: &Workspace) -> Vec<Listed> {
    let mut out = Vec::new();
    for (scope, content) in ws.roots() {
        // The open mod is there under its own id as well.
        if scope != Scope::Current && ws.is_current(&scope) {
            continue;
        }
        let mut paths = list_vehicle_models(&content);
        // A mod's other models too (converted TF2 mods keep vehicles elsewhere).
        if scope != Scope::BaseGame {
            let root = content.parent().unwrap_or(&content);
            paths.extend(
                ModFolder::new(root)
                    .content_files()
                    .into_iter()
                    .filter(|f| f.ends_with(".mdl")),
            );
            paths.sort();
            paths.dedup();
        }
        let owner = match &scope {
            Scope::Current => "this mod".to_string(),
            Scope::BaseGame => "game".to_string(),
            Scope::Mod(id) => id.clone(),
        };
        for p in paths {
            let label = format!("{}  ·  {owner}", leaf(&p));
            out.push(Listed {
                search: format!("{owner} {p}").to_lowercase(),
                label,
                at: Resolved {
                    scope: scope.clone(),
                    content_path: p,
                },
            });
        }
    }
    out
}
