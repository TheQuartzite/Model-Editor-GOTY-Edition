//! The Parts panel: take parts off the open model, and put parts from other
//! models on it.
//!
//! - **Remove**: click parts in the 3D view (or tick them in the list). *Loose
//!   pieces* picks one connected piece of a larger mesh instead, for a headlight
//!   that's part of the body's mesh.
//! - **Add**: pick a model, tick its parts, click the spot on this model. A ghost
//!   shows where they'll go; copies for the other side and end go along.
//! - **Pantograph**: the same for a pantograph, picked from the vehicles that have
//!   one (see [`pantograph`]).
//!
//! The work is done by [`tpf3_formats::parts`]; every change can be undone from the
//! status bar.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::livery::list_vehicle_models;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::parts::{
    self, across, leaf, AddSpec, Change, Copy, Cut, PartGeometry, RemoveOptions, SourceModel,
    Target,
};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::rise::{self, Wire};
use tpf3_formats::workspace::{Location, ModFolder, Workspace};

use crate::model_tree;
use crate::pantographs::wire_extra;
use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::{Extra, Pick, Viewport};

mod lamps;
mod pantograph;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Remove,
    Add,
    Pantograph,
}

const TABS: [(Tab, &str); 3] = [
    (Tab::Remove, "Remove parts"),
    (Tab::Add, "Add parts"),
    (Tab::Pantograph, "Pantograph"),
];

pub enum PartsEvent {
    None,
    Close,
    /// The model was changed on disk.
    Written(Done),
}

/// What was clicked at the bottom of the panel.
enum Foot {
    Nothing,
    Add,
    Done,
}

/// A model parts can be taken from.
struct Listed {
    at: Resolved,
    /// `mod: path`, lower case, for the filter.
    search: String,
    /// File name, without `.mdl`.
    name: String,
    /// The game, or the mod it's in.
    owner: String,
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
    /// Height of the part of the panel that scrolls.
    tall: f32,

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
    /// Which of `models` have one, once looked through.
    pantos: Option<HashSet<usize>>,
    pantos_rx: Option<Receiver<HashSet<usize>>>,
    /// The parts of each pantograph of the chosen model, and which one is taken.
    found: Vec<Vec<usize>>,
    which: usize,
    /// The parts that keep it up both ways, if its vehicle swaps it by direction.
    up: Option<Vec<usize>>,
    /// Take those rather than all of it.
    stay_up: bool,
    /// Open the Pantographs panel on it once it's added.
    fit_next: bool,
    /// Height of the game's overhead wire.
    wire: Wire,
    /// Where the next pantograph stands, and the part to attach it to: the middle
    /// of a well's floor, or where the last one was put.
    stand: Option<([f64; 3], String)>,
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
    /// The headlights and taillights to go with it.
    lamps: lamps::Setup,
    /// What was last added, so the same thing isn't added twice by accident.
    added: Option<String>,
    /// The model text before the last change, to notice when it's undone.
    before: Option<String>,
}

impl PartsWindow {
    pub fn new(ws: &Workspace, file: &Path, at: Resolved, mdl: &Mdl, tab: Tab) -> Self {
        PartsWindow {
            file: file.to_path_buf(),
            at,
            tab,
            seen: (String::new(), 0, 0),
            message: None,
            notes: Vec::new(),
            dirty: true,
            tall: 0.0,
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
            pantos: None,
            pantos_rx: None,
            found: Vec::new(),
            which: 0,
            up: None,
            stay_up: true,
            fit_next: true,
            wire: rise::wire(ws),
            stand: None,
            source: None,
            source_nodes: BTreeSet::new(),
            source_filter: String::new(),
            source_attached: true,
            geometry: PartGeometry::default(),
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: 1.0,
            placed: false,
            parent: tpf3_formats::ride::usual_host(mdl),
            other_side: false,
            other_end: false,
            faces_side: false,
            bring_lights: true,
            lods: Vec::new(),
            lamps: lamps::Setup::default(),
            added: None,
            before: None,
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
                Tab::Add | Tab::Pantograph => self.pick_spot(&p, mdl, view),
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
                let (icon, name) = if self.tab == Tab::Pantograph {
                    (ToolIcon::Pantograph, "Add a pantograph")
                } else {
                    (ToolIcon::Puzzle, "Parts")
                };
                open = panel_title(ui, icon, name);
                clear_of_scroll_bar(ui);
                ui.add_space(4.0);
                let now = TABS.iter().position(|(t, _)| *t == self.tab).unwrap_or(0);
                if let Some(i) = theme::segments(ui, "tabs", &TABS.map(|(_, n)| n), now) {
                    self.switch_to(TABS[i].0);
                }
                ui.add_space(4.0);
                // What was done and the main button stay in reach under the rest.
                let mut add = false;
                egui::Panel::bottom("parts-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| match self.foot(ui, ws) {
                        Foot::Nothing => {}
                        Foot::Add => add = true,
                        Foot::Done => open = false,
                    });
                self.tall = ui.available_height();
                egui::ScrollArea::vertical()
                    .id_salt(("parts-tab", now))
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        Tab::Remove => change = self.remove_tab(ui, ws, mdl, lod, view),
                        Tab::Add => self.add_tab(ui, ws, mdl),
                        Tab::Pantograph => self.pantograph_tab(ui, ws, mdl),
                    });
                if add {
                    change = self.added_parts(ws, mdl);
                }
            });
        if self.tab == Tab::Add && self.lamps.window(&ctx) {
            self.dirty = true;
        }

        if std::mem::take(&mut self.dirty) {
            let extras = match self.tab {
                Tab::Remove => self.highlight(mdl, lod, view),
                _ if self.already_added() => Vec::new(),
                _ => self.ghost(),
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
                    if self.tab != Tab::Remove {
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

    /// Height left in view under what the tab has drawn so far, before scrolling.
    fn room_left(&self, ui: &egui::Ui) -> f32 {
        self.tall - ui.min_rect().height()
    }

    /// The bottom of the panel: what was just done, and the button that adds.
    fn foot(&mut self, ui: &mut egui::Ui, ws: &Workspace) -> Foot {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some((ok, m)) = &self.message {
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
        for n in &self.notes {
            ui.label(RichText::new(format!("• {n}")).small());
        }
        let panto = self.tab == Tab::Pantograph;
        if self.tab == Tab::Remove || (self.source.is_none() && !panto) {
            return Foot::Nothing;
        }
        if self.already_added() {
            wrapped(
                ui,
                if panto {
                    "To add one more, choose another or click a new spot."
                } else {
                    "To add one more, click another spot or change something above."
                },
            );
            return if theme::wide_primary(ui, "Done", true).clicked() {
                Foot::Done
            } else {
                Foot::Nothing
            };
        }
        let ready = !self.source_nodes.is_empty();
        if let Some(Scope::Mod(id)) = self
            .source
            .as_ref()
            .map(|s| &s.at.scope)
            .filter(|s| ready && !ws.is_current(s))
        {
            ui.label(
                RichText::new(format!("This part stays in \"{id}\", so your mod will need that mod. Nothing is copied. If you publish it, ask its author first and credit them."))
                    .small()
                    .color(theme::p().warn),
            );
        }
        if panto {
            ui.checkbox(&mut self.fit_next, "Fit it to the wire next")
                .on_hover_text("Once it's added, opens the Pantographs tool, which sets it to the height of the overhead wire and makes it rise and lower");
        }
        let label = match (panto, self.spots().len()) {
            (true, 1) => "Add the pantograph".to_string(),
            (true, n) => format!("Add {n} pantographs"),
            (false, 1) => "Add to the model".to_string(),
            (false, n) => format!("Add {n} to the model"),
        };
        if theme::wide_primary(ui, label, ready).clicked() {
            Foot::Add
        } else {
            Foot::Nothing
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
        let kinds = ["Whole parts", "Loose pieces"];
        if let Some(i) = theme::segments(ui, "kind", &kinds, usize::from(self.loose)) {
            self.loose = i == 1;
            self.dirty = true;
        }
        wrapped(
            ui,
            if self.loose {
                "One connected piece of a larger mesh, such as a lamp or handrail that belongs to the body's mesh."
            } else {
                "Parts that are separate in the model file, such as a headlight unit or a pantograph."
            },
        );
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
        let list_h = (self.room_left(ui) - 190.0).max(110.0);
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
        self.found.clear();
        self.geometry = PartGeometry::default();
        self.placed = false;
        self.models_open = false;
        self.lamps = lamps::Setup::default();
        self.message = None;
        self.notes.clear();
        self.dirty = true;
    }

    fn read_source(&mut self, ws: &Workspace, file: PathBuf, at: Resolved) {
        let r = std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()));
        match r {
            Ok(mdl) => {
                self.use_source(Source { file, at, mdl });
                if self.tab == Tab::Pantograph {
                    self.find_pantographs(ws);
                } else if let Some(only) = self.only_part() {
                    self.source_nodes.insert(only);
                    self.reload_geometry(ws);
                }
            }
            Err(e) => self.message = Some((false, format!("Can't read that model: {e}"))),
        }
    }

    /// The part of the chosen model, if it's a model of just one.
    fn only_part(&self) -> Option<usize> {
        match &self.source.as_ref()?.mdl.placed_nodes(0)[..] {
            [one] => Some(one.node),
            _ => None,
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
        self.look_for_lamps(ws);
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
                self.lamps.key(),
            )
        )
    }

    fn already_added(&self) -> bool {
        self.added
            .as_ref()
            .is_some_and(|key| *key == self.add_key())
    }

    fn ghost(&self) -> Vec<Extra> {
        let lamps = self.lamps.ghost(&self.places());
        let wire = (self.tab == Tab::Pantograph && !self.source_nodes.is_empty()).then(|| {
            let x = self.pos[0];
            wire_extra(self.wire, x - 6.0, x + 6.0)
        });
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
            .chain(lamps)
            .chain(wire)
            .collect()
    }

    /// How far the turned and scaled box reaches from its centre along `n`.
    fn reach(&self, n: [f64; 3]) -> f64 {
        let m = self.placement();
        let half = [0, 1, 2].map(|k| (self.geometry.hi[k] - self.geometry.lo[k]) / 2.0);
        (0..3)
            .map(|c| {
                let along: f64 = (0..3).map(|r| m[c * 4 + r] * n[r]).sum();
                along.abs() * half[c]
            })
            .sum()
    }

    /// A click on the model: rest the part on that surface.
    fn pick_spot(&mut self, p: &Pick, mdl: &Mdl, view: &Viewport) {
        if self.geometry.triangles.is_empty() {
            self.message = Some((
                false,
                if self.tab == Tab::Pantograph {
                    "Choose a pantograph first, then click its spot.".into()
                } else {
                    "Tick a part to add first, then click its spot.".into()
                },
            ));
            return;
        }
        let n = p.normal.map(f64::from);
        let reach = self.reach(n);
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
        if self.tab == Tab::Pantograph {
            self.pantograph_put(f64::from(p.point[2]));
        }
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

    /// Take parts from the model at `at`.
    fn open_source(&mut self, ws: &Workspace, at: Resolved) {
        match ws.locate(&at) {
            Location::Found(f) => self.read_source(ws, f, at),
            _ => self.message = Some((false, format!("{at} can't be opened."))),
        }
    }

    fn source_ui(&mut self, ui: &mut egui::Ui, ws: &Workspace, mdl: &Mdl) {
        step(ui, "1  Choose a model to take parts from");
        if let Some(s) = &self.source {
            let name = s.file.file_stem().unwrap_or_default().to_string_lossy();
            let side = if self.models_open { "" } else { "Change…" };
            if theme::noted_row(ui, &name, side, true)
                .on_hover_text(s.at.to_string())
                .clicked()
            {
                self.models_open = !self.models_open;
            }
        }
        if !self.models_open {
            return;
        }
        self.poll_models(ui, ws);
        ui.add(
            egui::TextEdit::singleline(&mut self.models_filter)
                .hint_text("Search every model by name or mod")
                .desired_width(f32::INFINITY),
        );
        let (mut same, mut browse) = (false, false);
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                same = theme::button(ui, "Use this model")
                    .on_hover_text("Copy a part this model already has to another spot")
                    .clicked();
                browse = theme::button(ui, "Browse for a file…").clicked();
            });
        });
        if same {
            self.use_source(Source {
                file: self.file.clone(),
                at: self.at.clone(),
                mdl: mdl.clone(),
            });
        }
        if browse {
            if let Some(f) = rfd::FileDialog::new()
                .add_filter("TPF3 model", &["mdl"])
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
            .collect();
        let using = self.source.as_ref().map(|s| &s.at);
        let mut chosen = None;
        let room = if self.source.is_some() {
            170.0
        } else {
            (self.room_left(ui) - 20.0).max(170.0)
        };
        egui::ScrollArea::vertical()
            .id_salt("source-models")
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                theme::visible_rows(ui, "source-rows", hits.len(), |ui, i| {
                    let m = &models[hits[i]];
                    if theme::noted_row(ui, &m.name, &m.owner, using == Some(&m.at))
                        .on_hover_text(m.at.to_string())
                        .clicked()
                    {
                        chosen = Some(m.at.clone());
                    }
                });
                if hits.is_empty() {
                    ui.weak("No model matches.");
                }
            });
        if let Some(at) = chosen {
            self.open_source(ws, at);
        }
    }

    fn add_tab(&mut self, ui: &mut egui::Ui, ws: &Workspace, mdl: &Mdl) {
        self.source_ui(ui, ws, mdl);
        if self.source.is_some() {
            self.parts_ui(ui, ws);
            if !self.source_nodes.is_empty() {
                self.lamps_ui(ui, ws);
                self.place_ui(ui, mdl);
            }
        }
    }

    fn parts_ui(&mut self, ui: &mut egui::Ui, ws: &Workspace) {
        let Some(s) = &self.source else { return };
        let nodes = s.mdl.nodes(0);
        let drawn: HashSet<usize> = s.mdl.placed_nodes(0).iter().map(|p| p.node).collect();
        step(ui, "2  Tick the parts to take");
        ui.add(
            egui::TextEdit::singleline(&mut self.source_filter)
                .hint_text("Filter, e.g. light or shoe")
                .desired_width(f32::INFINITY),
        );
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
                "Also take what is attached to them",
            )
            .changed();
        if changed {
            self.reload_geometry(ws);
        }
        for p in &self.geometry.problems {
            ui.colored_label(theme::p().warn, p);
        }
    }

    fn place_ui(&mut self, ui: &mut egui::Ui, mdl: &Mdl) {
        step(ui, "4  Place them");
        wrapped(
            ui,
            "Click the spot on the model in the 3D view, or type the position. The blue shape shows where it goes.",
        );
        let mut moved = form_row(
            ui,
            "Centre (m)",
            "X is along the vehicle, Y across it, Z up",
            |ui| {
                let [x, y, z] = &mut self.pos;
                numbers(
                    ui,
                    &mut [
                        ("x ", x, 0.005, -200.0..=200.0, ""),
                        ("y ", y, 0.005, -200.0..=200.0, ""),
                        ("z ", z, 0.005, -200.0..=200.0, ""),
                    ],
                )
            },
        );
        moved |= self.size_and_turn(ui);
        if moved {
            self.placed = true;
            self.dirty = true;
        }
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                if theme::button(ui, "Turn 90°")
                    .on_hover_text("Turn it a quarter round, seen from above")
                    .clicked()
                {
                    self.rot[2] = (self.rot[2] + 90.0 + 180.0).rem_euclid(360.0) - 180.0;
                    self.placed = true;
                    self.dirty = true;
                }
                if theme::button(ui, "Reset")
                    .on_hover_text("Back to where it sits on its own model")
                    .clicked()
                {
                    self.placed = false;
                    self.rot = [0.0; 3];
                    self.scale = 1.0;
                    self.pos = self.geometry.center().map(round);
                    self.dirty = true;
                }
            });
        });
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
            let ways = ["Along the vehicle", "Sideways"];
            let hint = "Along: headlights and tail lights, turned round at the other end. Sideways: shoe gear, mirrors and doors, turned round on the other side.";
            let pick = form_row(ui, "It faces", hint, |ui| {
                theme::segments(ui, "faces", &ways, usize::from(self.faces_side))
            });
            if let Some(i) = pick {
                self.faces_side = i == 1;
                self.dirty = true;
            }
        }
        self.attach_ui(ui, mdl);
        self.lods_ui(ui);
        ui.checkbox(&mut self.bring_lights, "Bring its light sources")
            .on_hover_text("The beams attached to the part in its own model");
    }

    /// Size and exact angles. True if one was changed.
    fn size_and_turn(&mut self, ui: &mut egui::Ui) -> bool {
        let turned = form_row(ui, "Turn", "Round each axis, in degrees", |ui| {
            let [x, y, z] = &mut self.rot;
            numbers(
                ui,
                &mut [
                    ("x ", x, 0.5, -360.0..=360.0, "°"),
                    ("y ", y, 0.5, -360.0..=360.0, "°"),
                    ("z ", z, 0.5, -360.0..=360.0, "°"),
                ],
            )
        });
        let sized = form_row(ui, "Size", "1 is the size it was made", |ui| {
            numbers(ui, &mut [("× ", &mut self.scale, 0.005, 0.01..=100.0, "")])
        });
        turned || sized
    }

    fn attach_ui(&mut self, ui: &mut egui::Ui, mdl: &Mdl) {
        let nodes = mdl.nodes(0);
        let mut names = vec!["the vehicle itself"];
        names.extend(
            nodes
                .iter()
                .skip(1)
                .map(|n| leaf(&n.node_path))
                .filter(|l| !l.starts_with('#')),
        );
        let now = if self.parent.is_empty() {
            Some(0)
        } else {
            names
                .iter()
                .skip(1)
                .position(|n| *n == self.parent)
                .map(|i| i + 1)
        };
        let hint =
            "It moves with this part: shoe gear belongs on a bogie so that it turns in curves";
        let pick = form_row(ui, "Attach to", hint, |ui| {
            let w = ui.available_width();
            theme::dropdown(ui, "attach", w, &names, now, &self.parent)
        });
        if let Some(i) = pick {
            self.parent = if i == 0 {
                String::new()
            } else {
                names[i].to_string()
            };
            self.dirty = true;
        }
        let copies = self.copies(mdl);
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
    }

    fn lods_ui(&mut self, ui: &mut egui::Ui) {
        let hint = "LOD 0 is what you see close up. A part that's only in LOD 0 disappears as you zoom out.";
        form_row(ui, "Add to LOD", hint, |ui| {
            for (l, on) in self.lods.iter_mut().enumerate() {
                self.dirty |= ui.checkbox(on, l.to_string()).changed();
            }
        });
    }

    /// Every copy asked for. Those elsewhere attach to the matching part there.
    fn copies(&self, mdl: &Mdl) -> Vec<Copy> {
        self.places()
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
                always_shown: self.tab == Tab::Pantograph && self.stay_up && self.up.is_some(),
            })
            .collect()
    }

    /// The change the add button makes.
    fn added_parts(&self, ws: &Workspace, mdl: &Mdl) -> Option<Result<Change, String>> {
        let s = self.source.as_ref()?;
        let spec = AddSpec {
            from: SourceModel {
                file: &s.file,
                at: &s.at,
                mdl: &s.mdl,
            },
            nodes: self.source_nodes.iter().copied().collect(),
            with_children: self.source_attached,
            lods: (0..self.lods.len()).filter(|l| self.lods[*l]).collect(),
            copies: self.copies(mdl),
            lights: self.bring_lights,
        };
        let change = parts::add_parts(ws, &self.at, mdl, &spec);
        if self.tab != Tab::Add {
            return Some(change);
        }
        Some(change.and_then(|c| self.lamps.add(&self.file, &spec.copies, c)))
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
        // A mod's other models too (converted TPF2 mods keep vehicles elsewhere).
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
            out.push(Listed {
                search: format!("{owner} {p}").to_lowercase(),
                name: leaf(&p).trim_end_matches(".mdl").to_string(),
                owner: owner.clone(),
                at: Resolved {
                    scope: scope.clone(),
                    content_path: p,
                },
            });
        }
    }
    out
}
