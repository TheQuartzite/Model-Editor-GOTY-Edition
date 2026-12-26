//! The Model Splicer's panel: cut or copy a piece of the open model with a box, and
//! paste it onto this model or another.
//!
//! - **Cut or copy**: size the box in the 3D view or by number. What it takes is
//!   lit up. It can also be deleted, without the clipboard.
//! - **Move**: click one door, window or bogie, and put it or a copy of it elsewhere.
//! - **Shorten**: take a section out along the vehicle and draw its ends together.
//! - **Paste**: pick a piece from the clipboard, move, turn and scale it. If wanted,
//!   what is in its place is cut away first, which the 3D view shows.
//!
//! The clipboard is a folder of its own ([`config::clipboard_dir`]), so pieces are
//! still there with another model open, or the next day. The work itself is in
//! [`tpf3_formats::splice`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::panwell::{self, CutModel, DrawnPart, PartKey};
use tpf3_formats::parts::{self, leaf, Change};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::ride::{self, Loose};
use tpf3_formats::scene::ModelLocation;
use tpf3_formats::splice::kinds::{self, Kind};
use tpf3_formats::splice::place::{self, Grip, Held, Placing};
use tpf3_formats::splice::shorten;
use tpf3_formats::splice::wall::{self, Section, Wall};
use tpf3_formats::splice::{self, Choices, Clip, PasteSpec, Reached, Region, Spot, Survey};
use tpf3_formats::workspace::Workspace;

use crate::config;
use crate::part_groups::{self, Kinds};
use crate::splice_fx::{self, Effect};
use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::{Extra, Handle, Pick, SpliceBox, Viewport, WellPreview};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Take,
    Move,
    Shorten,
    Paste,
    Wall,
}

pub enum SpliceEvent {
    None,
    Close,
    /// The model was changed on disk.
    Written(Done),
}

/// What was clicked at the bottom of the panel.
#[derive(Clone, Copy, PartialEq)]
enum Foot {
    Copy,
    Cut,
    Delete,
    Move,
    Shorten,
    Paste,
    Wall,
    /// Hang what is beside the body on it.
    Attach,
}

/// A piece in the clipboard and the folder it is kept in.
struct Kept {
    dir: PathBuf,
    clip: Arc<Clip>,
}

pub struct SpliceWindow {
    pub file: PathBuf,
    at: Resolved,
    pub tab: Tab,
    /// The model can be changed. If not, only copying works.
    editable: bool,
    /// The model text the meshes were loaded for.
    mdl_src: String,
    loading: Option<Receiver<CutModel>>,
    model: Option<Arc<CutModel>>,
    lod: usize,
    /// Something changed since the 3D view was last worked out.
    dirty: bool,
    message: Option<(bool, String)>,
    notes: Vec<String>,

    // Cut or copy
    region: Option<Region>,
    choices: Choices,
    survey: Survey,
    /// What each part is, for the lists.
    kinds: Kinds,
    /// The part that was clicked last.
    clicked: Option<PartKey>,

    // Move
    held: Vec<Held>,
    placing: Placing,
    /// The bodyside goes along, and how far round it.
    swap: bool,
    around: f64,
    /// There is a bodyside round it.
    at_side: bool,
    along: Vec<Reached>,
    in_the_way: BTreeSet<String>,
    /// Why it can't go there.
    move_problem: Option<String>,

    // Shorten
    section: Option<shorten::Section>,
    /// Which parts to cut through.
    short_choices: Choices,
    short_parts: Vec<Reached>,
    /// Show the vehicle with its ends drawn together.
    closed: bool,
    /// Why the section can't be taken out.
    short_problem: Option<String>,

    // Paste
    clips: Vec<Kept>,
    clips_rx: Option<Receiver<Vec<Kept>>>,
    clip: Option<Arc<Clip>>,
    spot: Spot,
    /// Scale it along each axis by itself.
    stretch: bool,
    parent: String,
    /// It was chosen by hand, so it doesn't follow the piece's place.
    parent_set: bool,
    /// Parts that hang beside the body, so that the game lets them drift from it.
    loose: Vec<Loose>,
    cut_out: bool,
    room: f64,
    /// Which parts of this model to cut through when pasting.
    through: Choices,
    reached: Vec<Reached>,
    lights: bool,
    every_lod: bool,
    /// Working out the hole takes too long to do for every step of a drag.
    slow: bool,
    /// The hole shown is from before the drag.
    hole_due: bool,
    /// Keep this model's bogies and wheels rather than the piece's.
    own_gear: bool,
    /// Which parts those are.
    gear: BTreeSet<PartKey>,
    /// The piece's bogies were cut out of this model, so they come back anyway.
    gear_returns: bool,

    // Wall
    wall: Wall,
    /// It has a place. If not, it goes to the last join.
    wall_placed: bool,
    /// Its height was set by hand, so it doesn't follow the body's.
    wall_height_set: bool,
    /// Which parts give it its outline, where they differ from the usual.
    wall_from: Choices,
    outline: Section,
    /// Why it can't stand where it is.
    wall_problem: Option<String>,
}

impl SpliceWindow {
    pub fn new(
        ws: &Workspace,
        file: PathBuf,
        at: Resolved,
        mdl: &Mdl,
        tab: Tab,
        editable: bool,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_clipboard(&config::clipboard_dir()));
        });
        let mut w = SpliceWindow {
            file,
            at,
            tab,
            editable,
            mdl_src: String::new(),
            loading: None,
            model: None,
            lod: 0,
            dirty: true,
            message: None,
            notes: Vec::new(),
            region: None,
            choices: Choices::new(),
            survey: Survey::default(),
            kinds: Kinds::new(),
            clicked: None,
            held: Vec::new(),
            placing: Placing {
                by: [0.0; 3],
                turn: 0.0,
                copy: false,
                swap: None,
                along: Choices::new(),
            },
            swap: true,
            around: 0.08,
            at_side: false,
            along: Vec::new(),
            in_the_way: BTreeSet::new(),
            move_problem: None,
            section: None,
            short_choices: Choices::new(),
            short_parts: Vec::new(),
            closed: false,
            short_problem: None,
            clips: Vec::new(),
            clips_rx: Some(rx),
            clip: None,
            spot: Spot {
                to: [0.0; 3],
                turn_deg: [0.0; 3],
                scale: [1.0; 3],
            },
            stretch: false,
            parent: String::new(),
            parent_set: false,
            loose: Vec::new(),
            cut_out: false,
            room: 0.3,
            through: Choices::new(),
            reached: Vec::new(),
            lights: true,
            every_lod: true,
            slow: false,
            hole_due: false,
            own_gear: true,
            gear: BTreeSet::new(),
            gear_returns: false,
            wall: Wall {
                x: 0.0,
                bottom: 0.0,
                top: 0.0,
                inset: 0.02,
                colour: [52, 54, 58],
            },
            wall_placed: false,
            wall_height_set: false,
            wall_from: Choices::new(),
            outline: Section::default(),
            wall_problem: None,
        };
        w.load(ws, mdl);
        w
    }

    /// Read every LOD's meshes, off the UI thread.
    fn load(&mut self, ws: &Workspace, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        // Its nodes may have other numbers now.
        self.let_go();
        self.model = None;
        let (tx, rx) = mpsc::channel();
        let (ws, file, mdl) = (ws.clone(), self.file.clone(), mdl.clone());
        std::thread::spawn(move || {
            let loc = ModelLocation::find(&ws, &file);
            let _ = tx.send(CutModel::load(&ws, &loc, &mdl));
        });
        self.loading = Some(rx);
    }

    /// Leave the piece's bogies out and this model's in.
    fn keeps_gear(&self) -> bool {
        self.cut_out && self.own_gear
    }

    /// What to cut through when pasting: what was ticked, less the bogies.
    fn through(&self) -> Choices {
        let mut c = self.through.clone();
        if self.keeps_gear() {
            c.extend(self.gear.iter().map(|k| (k.clone(), false)));
        }
        c
    }

    fn poll(&mut self, ctx: &egui::Context, mdl: &Mdl) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(m) => {
                    self.gear = splice::gear_parts(mdl, &m);
                    self.loose = ride::loose(mdl, &m.lods);
                    self.kinds = kinds::of_parts(mdl, &m);
                    self.gear_returns = self
                        .clip
                        .as_ref()
                        .is_some_and(|c| splice::gear_returns(c, mdl));
                    self.model = Some(Arc::new(m));
                    self.loading = None;
                    self.dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.message = Some((false, "Reading the meshes stopped unexpectedly.".into()));
                }
            }
        }
        if let Some(rx) = &self.clips_rx {
            match rx.try_recv() {
                Ok(old) => {
                    // One copied before this was read comes first.
                    self.clips.extend(old);
                    self.clips_rx = None;
                    if self.clip.is_none() {
                        if let Some(c) = self.clips.first().map(|k| k.clip.clone()) {
                            self.choose(c, mdl);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.clips_rx = None,
            }
        }
        if self.loading.is_some() || self.clips_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    fn choose(&mut self, c: Arc<Clip>, mdl: &Mdl) {
        self.gear_returns = splice::gear_returns(&c, mdl);
        self.spot = Spot::of(&c);
        self.stretch = false;
        self.clip = Some(c);
        self.dirty = true;
    }

    // ----- The 3D view -----

    /// Follow the mouse, and work the preview out again if anything changed.
    fn update(&mut self, ctx: &egui::Context, mdl: &Mdl, view: &mut Viewport) {
        self.poll(ctx, mdl);
        view.picking = true;
        let Some(m) = self.model.clone() else {
            view.splice = None;
            return;
        };
        // The view may still be loading the model (or another LOD of it).
        let Some(lod) = view.shown_lod().filter(|l| *l < m.lods.len()) else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        };
        if lod != self.lod {
            self.lod = lod;
            self.dirty = true;
        }
        if self.region.is_none() {
            self.region = m.bounds(lod).map(|b| preset(b, 0));
        }
        if let Some((i, by)) = view.splice_input.take() {
            self.drag(i, by);
        }
        if let Some(p) = view.picked.take() {
            self.pick(&p, view, mdl, &m);
        }
        let dragging = ctx.input(|i| i.pointer.any_down());
        if self.hole_due && !dragging {
            self.dirty = true;
        }
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        match self.tab {
            Tab::Take => {
                view.set_well_preview(None);
                let Some(region) = self.region else { return };
                self.survey = splice::survey(&m.lods[lod], &region, &self.choices);
                view.set_extras(&[Extra {
                    triangles: self.survey.triangles.clone(),
                    color: theme::p().warn,
                    alpha: 0.75,
                }]);
                view.splice = Some(take_box(&region, !self.survey.triangles.is_empty()));
            }
            Tab::Move => self.update_move(mdl, &m, view, dragging),
            Tab::Shorten => {
                if !self.editable {
                    view.set_well_preview(None);
                    view.set_extras(&[]);
                    view.splice = None;
                    return;
                }
                self.update_short(mdl, &m, view, dragging);
            }
            Tab::Paste => {
                let Some(clip) = self.clip.clone().filter(|_| self.editable) else {
                    view.set_well_preview(None);
                    view.set_extras(&[]);
                    view.splice = None;
                    return;
                };
                if !self.parent_set && !dragging {
                    let (from, to) = splice::reach(&clip, &self.spot);
                    self.parent = ride::host(mdl, 0, &m.lods[0], from, to);
                }
                let place = self.spot.matrix();
                let hole = splice::cut_out_box(&clip, &self.spot, self.room);
                self.hole_due = self.cut_out && self.slow && dragging;
                if !self.hole_due {
                    let began = std::time::Instant::now();
                    let preview = self
                        .cut_out
                        .then(|| self.hole(mdl, &m, &hole))
                        .transpose()
                        .unwrap_or_else(|e| {
                            self.message = Some((false, format!("Can't show the cut-out: {e}.")));
                            None
                        });
                    view.set_well_preview(preview);
                    self.slow = began.elapsed().as_millis() > 40;
                }
                let shown = self.gear_returns || !self.keeps_gear();
                let gear = if shown { &clip.gear_shape[..] } else { &[] };
                view.set_extras(&[Extra {
                    triangles: clip
                        .shape
                        .iter()
                        .chain(gear)
                        .map(|p| parts::apply(&place, p.map(f64::from)).map(|v| v as f32))
                        .collect(),
                    color: theme::p().accent,
                    alpha: 0.9,
                }]);
                view.splice = Some(paste_box(&clip, &self.spot, &hole, self.cut_out));
            }
            Tab::Wall => {
                view.set_well_preview(None);
                if !self.editable {
                    view.set_extras(&[]);
                    view.splice = None;
                    return;
                }
                self.update_wall(mdl, &m, view);
            }
        }
        ctx.request_repaint();
    }

    /// Show what is held where it goes, and the bodyside closed up behind it.
    fn update_move(&mut self, mdl: &Mdl, m: &CutModel, view: &mut Viewport, dragging: bool) {
        self.placing.swap = (self.swap && self.at_side).then_some(self.around);
        let Some(region) = place::round(&self.held).filter(|_| self.editable) else {
            view.set_well_preview(None);
            view.set_extras(&[]);
            view.splice = None;
            return;
        };
        let to = place::matrix(&self.held, &self.placing);
        // Working it out takes too long for every step of a drag.
        self.hole_due = dragging && !self.placing.stays();
        let mut shape = false;
        if !self.hole_due {
            self.move_problem = None;
            self.in_the_way.clear();
            // Simpler LODs have other nodes; the piece itself is known from the first.
            let list = &m.lods[self.lod];
            match place::placed(mdl, self.lod, list, &self.held, &self.placing) {
                Ok(p) => {
                    self.along.clone_from(&p.along);
                    if self.placing.stays() {
                        view.set_well_preview(None);
                        shape = true;
                    } else {
                        self.in_the_way.clone_from(&p.in_the_way);
                        view.set_well_preview(Some(moved(mdl, self.lod, list, &p, &self.placing)));
                    }
                }
                Err(e) => {
                    view.set_well_preview(None);
                    self.move_problem = Some(e);
                }
            }
        }
        let held = held_shape(mdl, &m.lods[0], &self.held);
        view.set_extras(&[Extra {
            triangles: held
                .iter()
                .map(|p| parts::apply(&to, *p).map(|v| v as f32))
                .collect(),
            color: theme::p().accent,
            alpha: if shape {
                0.6
            } else if self.hole_due || self.move_problem.is_some() {
                0.9
            } else {
                0.0
            },
        }]);
        let r = place::cut_box(&self.held, self.placing.swap, &m.lods[0]).unwrap_or(region);
        let (c, by) = (region.center(), self.placing.by);
        let c = [0, 1, 2].map(|k| c[k] + by[k]);
        let handles = (0..3)
            .map(|k| {
                let reach = (region.hi[k] - region.lo[k]) / 2.0;
                let (mut from, mut at, mut dir) = (c, c, [0.0; 3]);
                dir[k] = 1.0;
                from[k] += reach;
                at[k] += reach + 0.7;
                Handle {
                    at,
                    dir,
                    from: Some(from),
                }
            })
            .collect();
        view.splice = Some(SpliceBox {
            place: to,
            lo: r.lo,
            hi: r.hi,
            ok: self.move_problem.is_none(),
            handles,
        });
    }

    /// Show the section that goes, or the vehicle without it.
    fn update_short(&mut self, mdl: &Mdl, m: &CutModel, view: &mut Viewport, dragging: bool) {
        let list = &m.lods[self.lod];
        let Some((lo, hi)) = m.bounds(self.lod) else {
            return;
        };
        let section = *self.section.get_or_insert_with(|| {
            let (middle, half) = ((lo[0] + hi[0]) / 2.0, (hi[0] - lo[0]) / 16.0);
            shorten::Section {
                from: cm(middle - half),
                to: cm(middle + half),
            }
        });
        let seen = shorten::reached(list, &section, &self.short_choices);
        self.short_parts = seen.parts;
        self.short_problem = m
            .lods
            .iter()
            .enumerate()
            .find_map(|(lod, l)| shorten::check(mdl, lod, l, &section).err());
        if self.closed && self.short_problem.is_none() {
            view.set_extras(&[]);
            view.splice = None;
            self.hole_due = self.slow && dragging;
            if self.hole_due {
                return;
            }
            let began = std::time::Instant::now();
            match shorten::joined(mdl, self.lod, list, &section, &self.short_choices) {
                Ok(j) => {
                    let lod = self.lod;
                    view.set_well_preview(Some(drawn_together(lod, list, &j)));
                }
                Err(e) => self.short_problem = Some(e),
            }
            self.slow = began.elapsed().as_millis() > 40;
            return;
        }
        view.set_well_preview(None);
        view.set_extras(&[Extra {
            triangles: seen.triangles,
            color: theme::p().warn,
            alpha: 0.75,
        }]);
        let r = Region {
            lo: [section.from, lo[1] - 0.1, lo[2] - 0.1],
            hi: [section.to, hi[1] + 0.1, hi[2] + 0.1],
        };
        let mut shown = take_box(&r, self.short_problem.is_none());
        shown.handles.truncate(2);
        view.splice = Some(shown);
    }

    /// Work the wall out where it stands, and show it.
    fn update_wall(&mut self, mdl: &Mdl, m: &CutModel, view: &mut Viewport) {
        let list = &m.lods[self.lod];
        if !self.wall_placed {
            let joins = wall::joins(list);
            let ahead = m
                .bounds(self.lod)
                .map(|(lo, hi)| lo[0] + (hi[0] - lo[0]) * 0.8);
            self.wall.x = cm(joins.last().copied().or(ahead).unwrap_or(0.0));
            self.wall_placed = true;
        }
        self.outline = wall::section(mdl, self.lod, list, self.wall.x, &self.wall_from);
        if let Some((lo, hi)) = self
            .outline
            .usual_height()
            .filter(|_| !self.wall_height_set)
        {
            (self.wall.bottom, self.wall.top) = (cm(lo), cm(hi));
        }
        let triangles = match wall::surface(&self.outline, &self.wall) {
            Ok(t) => {
                self.wall_problem = None;
                t
            }
            Err(e) => {
                self.wall_problem = Some(e);
                Vec::new()
            }
        };
        let corners: Vec<[f64; 3]> = triangles.iter().map(|p| p.map(f64::from)).collect();
        view.splice = Region::round(&corners).map(|r| {
            let c = r.center();
            let from = [c[0], c[1], r.hi[2]];
            SpliceBox {
                place: tpf3_formats::mdl::IDENTITY,
                lo: r.lo,
                hi: r.hi,
                ok: true,
                handles: vec![Handle {
                    at: [c[0] + 0.9, c[1], r.hi[2] + 0.3],
                    dir: [1.0, 0.0, 0.0],
                    from: Some([from[0], from[1], from[2] + 0.3]),
                }],
            }
        });
        view.set_extras(&[Extra {
            triangles,
            color: theme::p().accent,
            alpha: 0.9,
        }]);
    }

    /// The model on screen with the box cut out of it.
    fn hole(
        &mut self,
        mdl: &Mdl,
        m: &CutModel,
        hole: &splice::Placed,
    ) -> Result<WellPreview, String> {
        let list = &m.lods[self.lod];
        let through = self.through();
        self.reached = splice::reached(list, hole, &through)?;
        let h = splice::hollowed(mdl, self.lod, list, hole, &through)?;
        let mut parts = Vec::new();
        for n in list.iter().filter(|n| h.gone[n.node]) {
            for s in 0..n.raw.submeshes.len() {
                parts.push((n.node, s, DrawnPart::default()));
            }
        }
        for (i, raw) in &h.meshes {
            let n = &list[*i];
            for s in 0..n.raw.submeshes.len() {
                parts.push((n.node, s, panwell::drawn(n, raw, s)));
            }
        }
        Ok(WellPreview {
            lod: self.lod,
            parts,
            own: None,
        })
    }

    /// A handle in the 3D view was dragged this far.
    fn drag(&mut self, handle: usize, by: f64) {
        self.dirty = true;
        self.message = None;
        let axis = handle / 2 % 3;
        match self.tab {
            Tab::Wall => self.wall.x = cm(self.wall.x + by),
            Tab::Move => {
                let axis = handle.min(2);
                self.placing.by[axis] = cm(self.placing.by[axis] + by);
            }
            Tab::Shorten => {
                let Some(s) = &mut self.section else { return };
                if handle == 0 {
                    s.from = cm(s.from - by).min(s.to - 0.01);
                } else {
                    s.to = cm(s.to + by).max(s.from + 0.01);
                }
            }
            Tab::Take => {
                let Some(r) = &mut self.region else { return };
                // The handles go -x, +x, -y, … and each slides outwards.
                if handle.is_multiple_of(2) {
                    r.lo[axis] = cm(r.lo[axis] - by).min(r.hi[axis] - 0.01);
                } else {
                    r.hi[axis] = cm(r.hi[axis] + by).max(r.lo[axis] + 0.01);
                }
            }
            Tab::Paste => {
                let axis = handle.min(2);
                self.spot.to[axis] = cm(self.spot.to[axis] + by);
                if axis == 0 {
                    self.snap_to_end();
                }
                // The middle of the vehicle holds on to it a little.
                if axis == 1 && self.spot.to[1].abs() < 0.03 {
                    self.spot.to[1] = 0.0;
                }
            }
        }
    }

    /// Close the last few centimetres between where the piece was cut off and the end
    /// of the model.
    fn snap_to_end(&mut self) {
        const NEAR: f64 = 0.06;
        let (Some(c), Some(m)) = (&self.clip, &self.model) else {
            return;
        };
        let way = self.spot.matrix()[0];
        let Some((lo, hi)) = m.bounds(self.lod) else {
            return;
        };
        if (way.abs() - self.spot.scale[0]).abs() > 1e-3 {
            return; // turned some other way
        }
        for side in [0, 1].into_iter().filter(|i| c.cut_sides[*i]) {
            let end = [c.lo[0], c.hi[0]][side] * way;
            // Its back end goes against the model's front, and the other way about.
            let to = if end < 0.0 { hi[0] } else { lo[0] };
            if (self.spot.to[0] + end - to).abs() < NEAR {
                self.spot.to[0] = to - end;
            }
        }
    }

    /// A click on the model.
    fn pick(&mut self, p: &Pick, view: &Viewport, mdl: &Mdl, m: &CutModel) {
        self.dirty = true;
        self.message = None;
        if self.tab == Tab::Wall {
            self.wall.x = cm(f64::from(p.point[0]));
            return;
        }
        if self.tab == Tab::Shorten {
            // With the ends drawn together, a click isn't where it seems to be.
            if let Some(s) = self.section.as_mut().filter(|_| !self.closed) {
                let half = s.length() / 2.0;
                let x = f64::from(p.point[0]);
                (s.from, s.to) = (cm(x - half), cm(x + half));
            }
            return;
        }
        if self.tab == Tab::Paste {
            let Some(clip) = &self.clip else { return };
            // Rest the piece's box on the surface that was clicked.
            let n = p.normal.map(f64::from);
            let place = self.spot.matrix();
            let reach: f64 = (0..3)
                .map(|c| {
                    let along: f64 = (0..3).map(|r| place[c * 4 + r] * n[r]).sum();
                    along.abs() * clip.hi[c]
                })
                .sum();
            self.spot.to = [0, 1, 2].map(|k| mm(f64::from(p.point[k]) + n[k] * reach));
            return;
        }
        let Some(part) = view.scene().and_then(|s| s.parts.get(p.part)) else {
            return;
        };
        if self.tab == Tab::Move {
            self.take_hold(p, part.node, part.submesh, mdl, m);
            return;
        }
        let Some((lo, hi)) = m.bounds(self.lod) else {
            return;
        };
        self.clicked = m.lods[self.lod]
            .iter()
            .find(|n| n.node == part.node)
            .map(|n| n.key(part.submesh));
        if let Some(k) = &self.clicked {
            self.choices.insert(k.clone(), true);
        }
        let ids = parts::loose_pieces(&part.positions);
        let id = ids[p.triangle];
        let points: Vec<[f64; 3]> = part
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .zip(&ids)
            .filter(|(_, i)| **i == id)
            .flat_map(|(t, _)| t.map(|p| p.map(f64::from)))
            .collect();
        let long = hi[0] - lo[0];
        match (Region::round(&points), &mut self.region) {
            (Some(r), at) if r.hi[0] - r.lo[0] < long * 0.6 => {
                *at = Some(Region {
                    lo: r.lo.map(|v| cm(v - 0.02)),
                    hi: r.hi.map(|v| cm(v + 0.02)),
                });
            }
            // A side of the body: bring the box to where it was clicked.
            (_, Some(r)) => {
                let half = (r.hi[0] - r.lo[0]) / 2.0;
                let x = cm(f64::from(p.point[0]));
                (r.lo[0], r.hi[0]) = (cm(x - half), cm(x + half));
            }
            _ => {}
        }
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
    ) -> SpliceEvent {
        if mdl.file.src != self.mdl_src {
            self.load(ws, mdl);
        }
        let ctx = ui.ctx().clone();
        self.update(&ctx, mdl, view);
        let mut open = true;
        let mut clicked = None;
        egui::Panel::right("splice-panel")
            .resizable(true)
            .default_size(370.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Scissors, "Model Splicer");
                clear_of_scroll_bar(ui);
                ui.add_space(4.0);
                let names = ["Cut", "Paste", "Move", "Shorten", "Wall"];
                let tabs = [Tab::Take, Tab::Paste, Tab::Move, Tab::Shorten, Tab::Wall];
                let now = tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
                if let Some(i) = theme::segments(ui, "tabs", &names, now) {
                    self.go_to(tabs[i]);
                    self.message = None;
                    self.notes.clear();
                }
                ui.add_space(4.0);
                egui::Panel::bottom("splice-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| clicked = self.foot(ui, ws));
                egui::ScrollArea::vertical()
                    .id_salt(("splice-body", now))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        if self.loading.is_some() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Reading the meshes…");
                            });
                        }
                        match self.tab {
                            Tab::Take => self.take_ui(ui),
                            Tab::Move => self.move_ui(ui),
                            Tab::Shorten => self.short_ui(ui),
                            Tab::Paste => self.paste_ui(ui, mdl),
                            Tab::Wall => self.wall_ui(ui),
                        }
                    });
            });
        let mut change = None;
        match clicked {
            Some(Foot::Copy) => {
                if self.copy(mdl) {
                    self.play(Foot::Copy, &ctx, mdl, view);
                }
            }
            Some(Foot::Cut) => {
                // Copied first, so what is cut is never lost.
                if self.copy(mdl) {
                    change = self.cut(ws, mdl);
                }
            }
            Some(Foot::Delete) => {
                change = self.cut(ws, mdl).map(|c| {
                    c.map(|c| Change {
                        what: c
                            .what
                            .replacen("Cut a piece out of", "Deleted a piece of", 1),
                        ..c
                    })
                });
            }
            Some(Foot::Move) => change = self.place(ws, mdl),
            Some(Foot::Shorten) => change = self.shorten(ws, mdl),
            Some(Foot::Paste) => change = self.paste(ws, mdl),
            Some(Foot::Wall) => change = self.add_wall(ws, mdl),
            Some(Foot::Attach) => change = Some(self.attach(mdl)),
            None => {}
        }
        if let Some(c) = change {
            let r = c.and_then(|c| {
                let notes = c.notes.clone();
                c.commit(&self.file, &mdl.file.src, &backup, protected)
                    .map(|d| (d, notes))
            });
            match r {
                Ok((done, notes)) => {
                    if let Some(f) = clicked {
                        self.play(f, &ctx, mdl, view);
                    }
                    self.message = Some((
                        true,
                        format!("{}. Undo is in the status bar.", done.message),
                    ));
                    self.notes = notes;
                    // A cab that was cut off is open behind: offer the wall for it.
                    let open = self
                        .clip
                        .as_ref()
                        .is_some_and(|c| c.cut_sides[0] != c.cut_sides[1]);
                    match clicked {
                        Some(Foot::Paste) if open => {
                            self.wall_placed = false;
                            self.wall_height_set = false;
                            self.go_to(Tab::Wall);
                        }
                        Some(Foot::Paste | Foot::Wall) => self.go_to(Tab::Take),
                        // The next one would start from the shorter vehicle.
                        Some(Foot::Shorten) => {
                            self.closed = false;
                            self.section = None;
                        }
                        _ => {}
                    }
                    return SpliceEvent::Written(done);
                }
                Err(e) => {
                    crashlog::action(format!("splicer failed: {e}"));
                    self.notes.clear();
                    self.message = Some((false, format!("The model wasn't changed: {e}.")));
                }
            }
        }
        if open {
            SpliceEvent::None
        } else {
            SpliceEvent::Close
        }
    }

    /// Play the effect for what was just done, unless it is switched off.
    fn play(&self, done: Foot, ctx: &egui::Context, mdl: &Mdl, view: &mut Viewport) {
        if theme::motion(ctx).is_some_and(|m| m.splice) {
            if let Some(e) = self.effect(done, mdl) {
                view.play_splice(e, done != Foot::Copy);
            }
        }
    }

    /// The effect, with the shapes as they were before the change.
    fn effect(&self, done: Foot, mdl: &Mdl) -> Option<Effect> {
        let lods = &self.model.as_ref()?.lods;
        // Nodes are numbered as in the first LOD.
        let (shown, first) = (lods.get(self.lod)?, lods.first()?);
        let f32s = |p: [f64; 3]| p.map(|v| v as f32);
        match done {
            Foot::Copy | Foot::Cut | Foot::Delete => {
                let kind = match done {
                    Foot::Copy => splice_fx::Kind::Copy,
                    Foot::Cut => splice_fx::Kind::Cut,
                    _ => splice_fx::Kind::Delete,
                };
                let (r, shape) = (self.region?, &self.survey.triangles);
                let edges = splice_fx::cut_edges(shape, r.lo, r.hi);
                Some(Effect::new(kind, shape)?.seam(edges))
            }
            Foot::Paste => {
                let clip = self.clip.as_ref()?;
                let place = self.spot.matrix();
                let put = |p: [f32; 3]| f32s(parts::apply(&place, p.map(f64::from)));
                let gear = if self.gear_returns || !self.keeps_gear() {
                    &clip.gear_shape[..]
                } else {
                    &[]
                };
                let shape: Vec<_> = clip.shape.iter().chain(gear).map(|p| put(*p)).collect();
                let from_middle = |p: [f64; 3]| [0, 1, 2].map(|k| p[k] - clip.center[k]);
                let (lo, hi) = (from_middle(clip.region.lo), from_middle(clip.region.hi));
                let edges = splice_fx::cut_edges(&clip.shape, lo, hi);
                let edges = edges.into_iter().map(|l| l.map(put)).collect();
                Some(Effect::new(splice_fx::Kind::Paste, &shape)?.seam(edges))
            }
            Foot::Shorten => {
                let s = self.section?;
                let shape = shorten::reached(shown, &s, &self.short_choices).triangles;
                // Both ends move by half of it, so they meet in its middle.
                let (lo, hi) = ([s.from, -1e9, -1e9], [s.from, 1e9, 1e9]);
                let middle = ((s.from + s.to) / 2.0) as f32;
                let edges = splice_fx::cut_edges(&shape, lo, hi)
                    .into_iter()
                    .map(|l| l.map(|p| [middle, p[1], p[2]]))
                    .collect();
                Some(Effect::new(splice_fx::Kind::Shorten, &shape)?.seam(edges))
            }
            Foot::Wall => {
                let shape = wall::surface(&self.outline, &self.wall).ok()?;
                Effect::new(splice_fx::Kind::Wall, &shape)
            }
            Foot::Attach => {
                let nodes = mdl.nodes(0);
                let of = |roots: BTreeSet<usize>| -> Vec<[f32; 3]> {
                    let below: BTreeSet<usize> = roots
                        .iter()
                        .flat_map(|n| parts::subtree(&nodes, *n))
                        .collect();
                    let all = first.iter().filter(|m| below.contains(&m.node));
                    all.flat_map(|m| m.corners())
                        .flatten()
                        .map(|p| f32s(*p))
                        .collect()
                };
                let here = || self.loose.iter().filter(|l| l.lod == 0);
                let shape = of(here().map(|l| l.node).collect());
                let body = of(here().map(|l| l.body).collect());
                Some(Effect::new(splice_fx::Kind::Attach, &shape)?.weld_to(&body))
            }
            Foot::Move => {
                let to = place::matrix(&self.held, &self.placing);
                let shape: Vec<_> = held_shape(mdl, first, &self.held)
                    .iter()
                    .map(|p| f32s(parts::apply(&to, *p)))
                    .collect();
                let r = place::round(&self.held)?;
                let corners = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
                    let p = [0, 1, 2].map(|k| if i >> k & 1 == 0 { r.lo[k] } else { r.hi[k] });
                    f32s(parts::apply(&to, p))
                });
                Some(Effect::new(splice_fx::Kind::Place, &shape)?.corners(corners))
            }
        }
    }

    fn go_to(&mut self, tab: Tab) {
        self.tab = tab;
        self.dirty = true;
    }

    /// The bottom of the panel: how it went, and the buttons.
    fn foot(&mut self, ui: &mut egui::Ui, ws: &Workspace) -> Option<Foot> {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        for p in self.model.iter().flat_map(|m| &m.problems) {
            ui.label(
                RichText::new(format!("Can't cut {p}"))
                    .small()
                    .color(theme::p().muted),
            );
        }
        if let Some((ok, m)) = &self.message {
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
        // Closed, so that they don't push the form out of a small window.
        if !self.notes.is_empty() {
            let plural = if self.notes.len() == 1 { "" } else { "s" };
            egui::CollapsingHeader::new(format!("{} note{plural}", self.notes.len()))
                .id_salt("splice-notes")
                .show(ui, |ui| {
                    for n in &self.notes {
                        ui.label(RichText::new(format!("• {n}")).small());
                    }
                });
        }
        if !self.loose.is_empty() && self.editable {
            if let Some(f) = self.loose_ui(ui) {
                return Some(f);
            }
        }
        let ready = self.model.is_some();
        match self.tab {
            Tab::Take => {
                let any = ready && !self.survey.triangles.is_empty();
                let mut out = None;
                let buttons = [
                    (
                        "Copy",
                        Foot::Copy,
                        any,
                        "Puts the piece in the clipboard. The model stays as it is.",
                    ),
                    (
                        "Cut",
                        Foot::Cut,
                        any && self.editable,
                        "Puts the piece in the clipboard and takes it out of the model. The original meshes stay as they are: the cut ones are new files in this mod.",
                    ),
                    (
                        "Delete",
                        Foot::Delete,
                        any && self.editable,
                        "Takes the piece out of the model and leaves the clipboard as it is. The original meshes stay as they are: the cut ones are new files in this mod.",
                    ),
                ];
                ui.columns(buttons.len(), |ui| {
                    for (ui, (name, foot, on, hint)) in ui.iter_mut().zip(buttons) {
                        if theme::wide_primary(ui, name, on)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            out = Some(foot);
                        }
                    }
                });
                if !self.editable {
                    dim(ui, "This model is in the game's files, the Mod Hub or no mod at all, so it can only be copied from.");
                }
                out
            }
            Tab::Move => {
                let ok = ready
                    && self.editable
                    && !self.held.is_empty()
                    && !self.placing.stays()
                    && self.move_problem.is_none();
                let name = if self.placing.copy {
                    "Put a copy there"
                } else {
                    "Move it there"
                };
                theme::wide_primary(ui, name, ok)
                    .on_hover_text("In every LOD that has it. The original meshes stay as they are: the changed ones are new files in this mod.")
                    .clicked()
                    .then_some(Foot::Move)
            }
            Tab::Shorten => {
                let ok = ready && self.editable && self.short_problem.is_none();
                let by = self.section.map_or(0.0, |s| s.length());
                theme::wide_primary(ui, format!("Shorten by {by:.2} m"), ok)
                    .on_hover_text("Takes the section out of every LOD and closes the gap. The original meshes stay as they are: the cut ones are new files in this mod.")
                    .clicked()
                    .then_some(Foot::Shorten)
            }
            Tab::Paste => {
                let clip = self.clip.as_ref()?;
                let from = ws.resolve_file(&clip.file).map(|r| r.scope);
                if let Some(Scope::Mod(id)) = from.filter(|s| !ws.is_current(s)) {
                    ui.label(
                        RichText::new(format!("The piece's shape is copied into your mod, and it keeps using the textures of \"{id}\", so your mod will need that mod. If you publish it, ask its author first and credit them."))
                            .small()
                            .color(theme::p().warn),
                    );
                }
                theme::wide_primary(ui, "Paste into the model", ready && self.editable)
                    .clicked()
                    .then_some(Foot::Paste)
            }
            Tab::Wall => {
                let ok = ready && self.editable && self.wall_problem.is_none();
                theme::wide_primary(ui, "Add the wall", ok)
                    .on_hover_text("A new part called wall, with a material and texture of its own")
                    .clicked()
                    .then_some(Foot::Wall)
            }
        }
    }

    /// Parts that come apart from the body in the game, and the way to mend that.
    fn loose_ui(&self, ui: &mut egui::Ui) -> Option<Foot> {
        let names: BTreeSet<&str> = self.loose.iter().map(|l| l.name.as_str()).collect();
        let (first, body) = (&self.loose[0].name, &self.loose[0].body_name);
        let what = match names.len() - 1 {
            0 => format!("\"{first}\" isn't"),
            n => format!("\"{first}\" and {n} more aren't"),
        };
        ui.colored_label(
            theme::p().warn,
            format!("{what} attached to the body and will part from it in the game, on slopes and in curves."),
        );
        theme::button(ui, "Attach to the body")
            .on_hover_text(format!(
                "Hangs on \"{body}\", which the game sets on the track by its bogies: {}. Nothing moves in the preview.",
                names.into_iter().collect::<Vec<_>>().join(", ")
            ))
            .clicked()
            .then_some(Foot::Attach)
    }

    fn attach(&self, mdl: &Mdl) -> Result<Change, String> {
        crashlog::action(format!(
            "splicer: attach loose parts of {}",
            self.file.display()
        ));
        let new = ride::attach(mdl, &self.loose)?.ok_or("nothing hangs beside the body")?;
        Ok(Change {
            text: new.file.src,
            what: format!("Attached to {}", self.loose[0].body_name),
            ..Default::default()
        })
    }

    // ----- Move -----

    fn let_go(&mut self) {
        self.held.clear();
        self.placing.by = [0.0; 3];
        self.placing.turn = 0.0;
        self.placing.along.clear();
        self.along.clear();
        self.in_the_way.clear();
        self.move_problem = None;
        self.dirty = true;
    }

    fn take_hold(&mut self, p: &Pick, node: usize, submesh: usize, mdl: &Mdl, m: &CutModel) {
        if self.lod != 0 {
            self.message = Some((false, "Show LOD 0 to pick a part.".into()));
            return;
        }
        // Once it has been moved, a click on the vehicle isn't meant for another.
        if !self.placing.stays() && !p.add {
            self.message = Some((
                false,
                "Finish this one first, or let go of it to pick another.".into(),
            ));
            return;
        }
        let point = p.point.map(f64::from);
        let Some(h) = place::hold(mdl, &m.lods[0], node, submesh, p.triangle, point) else {
            return;
        };
        let before = self.held.iter().position(|o| *o == h);
        if !p.add {
            self.let_go();
        }
        match before {
            Some(i) if p.add => {
                self.held.remove(i);
            }
            _ => {
                self.held.retain(|o| o.grip != Grip::Area || p.add);
                self.held.push(h);
            }
        }
        self.at_side = place::at_side(&self.held, &m.lods[0]);
        let fitted = [Kind::Doors, Kind::Windows, Kind::Signs];
        self.swap = self
            .held
            .iter()
            .any(|h| h.grip == Grip::Area || fitted.contains(&h.kind));
    }

    fn move_ui(&mut self, ui: &mut egui::Ui) {
        if !self.editable {
            ui.colored_label(theme::p().warn, "This model can't be changed where it is. Copy it to your staging area first (Copy to edit, or the Livery Wizard), then move parts of the copy.");
            return;
        }
        step(ui, "1  Click what to move");
        if self.held.is_empty() {
            dim(ui, "Click a door, a window, a bogie or another part in the 3D view. Hold Shift to add another, such as the second half of a double door.");
            return;
        }
        for h in &self.held {
            let kind = h.kind.name();
            let name = if h.name == kind {
                kind.to_owned()
            } else {
                format!("{kind} · {}", h.name)
            };
            ui.label(RichText::new(name).family(theme::semibold()));
        }
        for grip in [Grip::Part, Grip::Piece, Grip::Area] {
            if self.held.iter().any(|h| h.grip == grip) {
                dim(ui, match grip {
                    Grip::Part => "A part of its own. It keeps its animations, lights and wheels.",
                    Grip::Piece => "A separate piece of a larger mesh, which is lifted out of it.",
                    Grip::Area => "This is of one piece with the body, so there is no part to lift out. The box is moved instead, with all of the bodyside in it. Set its size so that it goes round what you want.",
                });
            }
        }
        if let [Held {
            grip: Grip::Area,
            region,
            ..
        }] = &mut self.held[..]
        {
            // Its middle is what is moved, so it stays put on screen too.
            for (k, name) in [(0, "Along"), (2, "Height")] {
                self.dirty |= form_row(ui, name, "From one end of the box to the other", |ui| {
                    numbers(
                        ui,
                        &mut [
                            ("from  ", &mut region.lo[k], 0.01, -200.0..=200.0, " m"),
                            ("to  ", &mut region.hi[k], 0.01, -200.0..=200.0, " m"),
                        ],
                    )
                });
                region.hi[k] = region.hi[k].max(region.lo[k] + 0.05);
            }
        }
        ui.horizontal(|ui| {
            if theme::button(ui, "Let go of it").clicked() {
                self.let_go();
            }
        });
        if self.held.is_empty() {
            return;
        }

        step(ui, "2  Place it");
        let now = usize::from(self.placing.copy);
        if let Some(i) = theme::segments(ui, "move-copy", &["Move it", "Place a copy"], now) {
            self.placing.copy = i == 1;
            self.dirty = true;
        }
        dim(
            ui,
            "Drag the arrows in the 3D view, or type how far it moves.",
        );
        let c = place::round(&self.held).map_or([0.0; 3], |r| r.center());
        let ends = self.model.as_ref().and_then(|m| m.bounds(0));
        let middle = ends.map_or(0.0, |(lo, hi)| (lo[0] + hi[0]) / 2.0);
        let before = self.placing.clone();
        let p = &mut self.placing;
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                if theme::button(ui, "Where it was").clicked() {
                    (p.by, p.turn) = ([0.0; 3], 0.0);
                }
                if theme::button(ui, "Other side")
                    .on_hover_text("Straight across, turned to face outwards. Doors then open with that side's.")
                    .clicked()
                {
                    p.by[1] = -2.0 * c[1] - p.by[1];
                    p.turn = half_turned(p.turn);
                }
                if theme::button(ui, "Other end")
                    .on_hover_text("As far from the middle of the vehicle, on the same side")
                    .clicked()
                {
                    p.by[0] = 2.0 * (middle - c[0]) - p.by[0];
                }
            });
        });
        form_row(
            ui,
            "Moved (m)",
            "X is along the vehicle, Y across it, Z up",
            |ui| {
                let [x, y, z] = &mut p.by;
                numbers(
                    ui,
                    &mut [
                        ("x ", x, 0.01, -200.0..=200.0, ""),
                        ("y ", y, 0.005, -200.0..=200.0, ""),
                        ("z ", z, 0.005, -200.0..=200.0, ""),
                    ],
                )
            },
        );
        form_row(ui, "Turn", "Round its middle, seen from above", |ui| {
            numbers(ui, &mut [("", &mut p.turn, 0.5, -360.0..=360.0, "°")])
        });
        self.dirty |= *p != before;
        if let Some(e) = &self.move_problem {
            ui.colored_label(theme::p().warn, format!("Not there: {e}."));
        }
        if !self.in_the_way.is_empty() {
            let mut names: Vec<&str> = self.in_the_way.iter().map(String::as_str).collect();
            if names.len() > 3 {
                names.truncate(3);
                names.push("and others");
            }
            ui.colored_label(
                theme::p().warn,
                format!("In the way there, and not cut: {}.", names.join(", ")),
            );
        }

        if !self.at_side {
            return;
        }
        step(ui, "3  The bodyside round it");
        let (name, about) = if self.placing.copy {
            (
                "Fit the bodyside round the copy",
                "The bodyside round the original, with its opening, is copied too. It takes the place of what is there now.",
            )
        } else {
            (
                "Swap the bodyside",
                "The bodyside round it goes along, with its opening. The piece that was in the new place fills the old one, so no hole is left. Its paint comes with it, so stripes and lettering may need a look.",
            )
        };
        self.dirty |= ui.checkbox(&mut self.swap, name).changed();
        if !self.swap {
            dim(ui, "The body stays as it is: any opening stays where it was, and there is none in the new place.");
            return;
        }
        dim(ui, about);
        self.dirty |= form_row(
            ui,
            "Round it",
            "How much of the bodyside round it goes along. Enough to take in the frame of the opening, and less than up to the next window.",
            |ui| numbers(ui, &mut [("", &mut self.around, 0.01, 0.0..=1.0, " m")]),
        );
        if part_groups::show(
            ui,
            "along-parts",
            &self.along,
            &self.kinds,
            false,
            &mut self.placing.along,
        ) {
            self.dirty = true;
        }
    }

    fn place(&self, ws: &Workspace, mdl: &Mdl) -> Option<Result<Change, String>> {
        let m = self.model.as_ref()?;
        crashlog::action(format!(
            "splicer: place {:?} by {:?} in {}",
            self.held,
            self.placing,
            self.file.display()
        ));
        Some(place::place(
            ws,
            &self.file,
            &self.at,
            mdl,
            m,
            &self.held,
            &self.placing,
        ))
    }

    // ----- Shorten -----

    fn short_ui(&mut self, ui: &mut egui::Ui) {
        if !self.editable {
            ui.colored_label(theme::p().warn, "This model can't be changed where it is. Copy it to your staging area first (Copy to edit, or the Livery Wizard), then shorten the copy.");
            return;
        }
        dim(ui, "Takes a section out along the vehicle and draws its two ends together until they meet. The middle of the vehicle stays where it is.");
        step(ui, "1  Choose the section to take out");
        dim(ui, "Drag its square handles in the 3D view, or click the body to bring it there. Sections of the same shape at both ends join best, such as from one window to the next.");
        let bounds = self.model.as_ref().and_then(|m| m.bounds(self.lod));
        if let Some(s) = &mut self.section {
            self.dirty |= form_row(
                ui,
                "Along",
                "Back and front end of the section. + is towards the front of the vehicle.",
                |ui| {
                    numbers(
                        ui,
                        &mut [
                            ("from  ", &mut s.from, 0.01, -200.0..=200.0, " m"),
                            ("to  ", &mut s.to, 0.01, -200.0..=200.0, " m"),
                        ],
                    )
                },
            );
            s.to = s.to.max(s.from + 0.01);
            if let Some((lo, hi)) = bounds {
                let long = hi[0] - lo[0];
                ui.label(format!(
                    "{long:.2} m long now, {:.2} m afterwards",
                    long - s.length()
                ));
            }
        }
        if ui
            .checkbox(&mut self.closed, "Show it closed up")
            .on_hover_text("The 3D view shows the vehicle as it will be. Labels and lights move when it is written.")
            .changed()
        {
            self.dirty = true;
        }
        if let Some(e) = &self.short_problem {
            ui.colored_label(theme::p().warn, format!("Not here: {e}."));
        }
        step(ui, "2  Tick the parts to cut through");
        dim(
            ui,
            "Parts that aren't ticked stay whole and go with the end they are nearest to.",
        );
        let changed = tick_buttons(ui, &self.short_parts, &mut self.short_choices, None);
        if part_groups::show(
            ui,
            "short-parts",
            &self.short_parts,
            &self.kinds,
            true,
            &mut self.short_choices,
        ) || changed
        {
            self.dirty = true;
        }
        step(ui, "What moves along");
        dim(ui, "Bogies, wheels, doors, lights, labels, seats, smoke, cameras, cargo, the collider and the bounding box. Lights, labels and seats inside the section are taken out; smoke goes to the join.");
        dim(ui, "Not changed: weight, capacity, power and price (see Model details), and the textures, so stripes and lettering that ran across the section may not line up.");
    }

    fn shorten(&self, ws: &Workspace, mdl: &Mdl) -> Option<Result<Change, String>> {
        let (m, section) = (self.model.as_ref()?, self.section.as_ref()?);
        crashlog::action(format!(
            "splicer: shorten {} by {section:?}",
            self.file.display()
        ));
        Some(shorten::shorten(
            ws,
            &self.file,
            &self.at,
            mdl,
            m,
            section,
            &self.short_choices,
        ))
    }

    // ----- Wall -----

    fn wall_ui(&mut self, ui: &mut egui::Ui) {
        if !self.editable {
            ui.colored_label(theme::p().warn, "This model can't be changed where it is. Copy it to your staging area first (Copy to edit, or the Livery Wizard), then add the wall to the copy.");
            return;
        }
        dim(ui, "Closes the body from side to side, for a cab that was cut off without its back wall. Both sides of it are visible.");
        step(ui, "1  Place it");
        dim(
            ui,
            "Drag the arrow in the 3D view, or click the body where it should stand.",
        );
        let joins = self
            .model
            .as_ref()
            .and_then(|m| m.lods.get(self.lod))
            .map(|l| wall::joins(l))
            .unwrap_or_default();
        if !joins.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (i, x) in joins.iter().enumerate() {
                    let name = if joins.len() == 1 {
                        "At the join".to_string()
                    } else {
                        format!("Join {}", i + 1)
                    };
                    if theme::button(ui, name)
                        .on_hover_text(format!("Just inside the pasted piece, at {x:.2} m"))
                        .clicked()
                    {
                        self.wall.x = cm(*x);
                        self.wall_height_set = false;
                        self.dirty = true;
                    }
                }
            });
        }
        let w = &mut self.wall;
        self.dirty |= form_row(
            ui,
            "Along",
            "Where it stands. + is towards the front of the vehicle.",
            |ui| numbers(ui, &mut [("", &mut w.x, 0.01, -200.0..=200.0, " m")]),
        );
        if form_row(
            ui,
            "Height",
            "Bottom and top, from the rails or the road. It never goes past the body's roof.",
            |ui| {
                numbers(
                    ui,
                    &mut [
                        ("from  ", &mut w.bottom, 0.01, -5.0..=20.0, " m"),
                        ("to  ", &mut w.top, 0.01, -5.0..=20.0, " m"),
                    ],
                )
            },
        ) {
            self.wall_height_set = true;
            self.dirty = true;
        }
        self.dirty |= form_row(
            ui,
            "Gap",
            "How far inside the body's outside the wall ends. Raise it if the wall shows through the side.",
            |ui| numbers(ui, &mut [("", &mut w.inset, 0.002, 0.0..=0.5, " m")]),
        );
        step(ui, "2  Choose its look");
        form_row(
            ui,
            "Colour",
            "The colour its new texture starts in. Paint over it in Malen to add a door.",
            |ui| ui.color_edit_button_srgb(&mut w.colour),
        );
        step(ui, "3  Tick the parts that give it its shape");
        if part_groups::show(
            ui,
            "wall-parts",
            &self.outline.parts,
            &self.kinds,
            false,
            &mut self.wall_from,
        ) {
            self.dirty = true;
        }
        if let Some(e) = &self.wall_problem {
            ui.colored_label(theme::p().warn, format!("No wall here: {e}."));
        }
        ui.checkbox(&mut self.every_lod, "Every LOD").on_hover_text(
            "Also add it to the simpler versions of the model shown from further away",
        );
    }

    fn add_wall(&self, ws: &Workspace, mdl: &Mdl) -> Option<Result<Change, String>> {
        let m = self.model.as_ref()?;
        crashlog::action(format!(
            "splicer: wall {:?} in {}",
            self.wall,
            self.file.display()
        ));
        let lods: Vec<usize> = if self.every_lod {
            (0..mdl.lods().len()).collect()
        } else {
            vec![self.lod]
        };
        Some(wall::add(
            ws,
            &self.file,
            &self.at,
            mdl,
            m,
            self.lod,
            &lods,
            &self.wall,
            &self.wall_from,
        ))
    }

    // ----- Cut or copy -----

    fn take_ui(&mut self, ui: &mut egui::Ui) {
        step(ui, "1  Put the box round the piece");
        dim(ui, "Drag the box's square handles in the 3D view. Click a part, such as a coupler or a gangway, to put the box round it. What it takes is lit up.");
        let bounds = self.model.as_ref().and_then(|m| m.bounds(self.lod));
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                let hints = [
                    "The front third of the vehicle",
                    "The middle third",
                    "The back third",
                    "All of it",
                ];
                for (i, name) in ["Front", "Middle", "Back", "Everything"].iter().enumerate() {
                    if theme::button(ui, *name).on_hover_text(hints[i]).clicked() {
                        self.region = bounds.map(|b| preset(b, i));
                        self.choices.clear();
                        self.dirty = true;
                    }
                }
            });
        });
        let Some(r) = &mut self.region else { return };
        let mut changed = false;
        for (k, name, hint) in [
            (
                0,
                "Along",
                "Back and front end of the box. + is towards the front of the vehicle.",
            ),
            (
                1,
                "Across",
                "Its two sides. 0 is the middle of the vehicle.",
            ),
            (2, "Height", "Bottom and top, from the rails or the road"),
        ] {
            changed |= form_row(ui, name, hint, |ui| {
                numbers(
                    ui,
                    &mut [
                        ("from  ", &mut r.lo[k], 0.01, -200.0..=200.0, " m"),
                        ("to  ", &mut r.hi[k], 0.01, -200.0..=200.0, " m"),
                    ],
                )
            });
            if r.hi[k] < r.lo[k] + 0.01 {
                r.hi[k] = r.lo[k] + 0.01;
            }
        }
        self.dirty |= changed;
        step(ui, "2  Tick the parts to take");
        if self.survey.parts.is_empty() {
            dim(ui, "The box holds nothing.");
        } else if self.clicked.is_some()
            && self.survey.parts.iter().filter(|p| p.ticked).count() > 1
        {
            dim(ui, "The box also reaches the parts around the one you clicked. Untick them to leave them as they are.");
        }
        let clicked = self.clicked.as_ref();
        let changed = tick_buttons(ui, &self.survey.parts, &mut self.choices, clicked);
        if part_groups::show(
            ui,
            "take-parts",
            &self.survey.parts,
            &self.kinds,
            true,
            &mut self.choices,
        ) || changed
        {
            self.dirty = true;
        }
        if self.survey.parts.iter().any(|p| !p.whole) {
            dim(ui, "Parts that are cut through are open where the box cuts them. Whole parts keep their animations and lights.");
        }
    }

    /// Put the piece in the clipboard. True if that worked.
    fn copy(&mut self, mdl: &Mdl) -> bool {
        let (Some(m), Some(region)) = (&self.model, &self.region) else {
            return false;
        };
        crashlog::action(format!(
            "splicer: copy {region:?} of {}",
            self.file.display()
        ));
        self.notes.clear();
        let clip = match splice::copy(&self.file, mdl, m, region, &self.choices) {
            Ok(c) => c,
            Err(e) => {
                self.message = Some((false, format!("Nothing was copied: {e}.")));
                return false;
            }
        };
        self.notes = clip.notes.clone();
        let base = config::clipboard_dir();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let dir = base.join(format!("{stamp:015}"));
        if let Err(e) = clip.save(&dir) {
            crashlog::action(format!("splicer: clipboard: {e}"));
            self.message = Some((
                false,
                format!("The piece couldn't be saved in {}: {e}.", base.display()),
            ));
            return false;
        }
        let clip = Arc::new(clip);
        self.clips.insert(
            0,
            Kept {
                dir,
                clip: clip.clone(),
            },
        );
        self.choose(clip, mdl);
        self.go_to(Tab::Paste);
        self.message = Some((
            true,
            "In the clipboard. Paste it here, or open another model to paste it there.".into(),
        ));
        true
    }

    fn cut(&self, ws: &Workspace, mdl: &Mdl) -> Option<Result<Change, String>> {
        let (m, region) = (self.model.as_ref()?, self.region.as_ref()?);
        let lods: Vec<usize> = (0..m.lods.len()).collect();
        Some(splice::cut(
            ws,
            &self.file,
            &self.at,
            mdl,
            m,
            &lods,
            region,
            &self.choices,
        ))
    }

    // ----- Paste -----

    fn paste_ui(&mut self, ui: &mut egui::Ui, mdl: &Mdl) {
        if !self.editable {
            ui.colored_label(theme::p().warn, "This model can't be changed where it is. Copy it to your staging area first (Copy to edit, or the Livery Wizard), then paste into the copy.");
            return;
        }
        step(ui, "1  Choose a piece from the clipboard");
        self.clips_ui(ui, mdl);
        let Some(clip) = self.clip.clone() else {
            return;
        };
        step(ui, "2  Place it");
        dim(
            ui,
            "Drag the arrows in the 3D view, or click a surface to rest it there.",
        );
        self.place_ui(ui, &clip);
        step(ui, "3  Fit it in");
        if ui
            .checkbox(&mut self.cut_out, "Cut out what is in its place")
            .on_hover_text("Takes away the part of this model that is inside the piece's box, as the 3D view shows")
            .changed()
        {
            self.dirty = true;
        }
        if self.cut_out {
            let hint = "How far the cut-out goes past the piece's own ends, so that a slightly larger body leaves no rim. Where the piece was cut through, the cut-out always ends exactly at the piece.";
            if form_row(ui, "Clearance", hint, |ui| {
                numbers(ui, &mut [("", &mut self.room, 0.01, 0.0..=5.0, " m")])
            }) {
                self.dirty = true;
            }
            if ui
                .checkbox(&mut self.own_gear, "Keep this model's bogies and wheels")
                .on_hover_text("They stay, and the piece's own are left out, so that the wheels still turn. Off: the piece's take their place, but the game doesn't know them, so they don't turn.")
                .changed()
            {
                self.dirty = true;
            }
            if self.reached.is_empty() {
                dim(ui, "Nothing of this model is in its place.");
            }
            if part_groups::show(
                ui,
                "through-parts",
                &self.reached,
                &self.kinds,
                true,
                &mut self.through,
            ) {
                self.dirty = true;
            }
        }
        self.attach_ui(ui, mdl);
        ui.checkbox(&mut self.lights, "Bring its light sources");
        ui.checkbox(&mut self.every_lod, "Every LOD").on_hover_text(
            "Also paste into the simpler versions of the model shown from further away. Off: only the LOD in the 3D view.",
        );
    }

    fn clips_ui(&mut self, ui: &mut egui::Ui, mdl: &Mdl) {
        if self.clips.is_empty() {
            dim(
                ui,
                if self.clips_rx.is_some() {
                    "Reading the clipboard…"
                } else {
                    "It's empty. Copy or cut a piece first, in the Cut tab."
                },
            );
            return;
        }
        let (mut chosen, mut drop) = (None, None);
        egui::ScrollArea::vertical()
            .id_salt("clips")
            .max_height(120.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for k in &self.clips {
                    let c = &k.clip;
                    let on = self.clip.as_ref().is_some_and(|o| Arc::ptr_eq(o, c));
                    let size = [0, 1, 2].map(|a| c.hi[a] - c.lo[a]);
                    let side = format!("{:.1} × {:.1} × {:.1} m", size[0], size[1], size[2]);
                    let name = format!("{} · {}", where_from(c), c.name);
                    let row = theme::noted_row(ui, &name, &side, on)
                        .on_hover_text(c.file.display().to_string());
                    if row.clicked() {
                        chosen = Some(c.clone());
                    }
                }
            });
        ui.horizontal(|ui| {
            if theme::button(ui, "Delete this piece")
                .on_hover_text("Takes it out of the clipboard. Models it was pasted into keep it.")
                .clicked()
            {
                drop = self
                    .clips
                    .iter()
                    .position(|k| self.clip.as_ref().is_some_and(|c| Arc::ptr_eq(c, &k.clip)));
            }
        });
        if let Some(c) = chosen {
            self.choose(c, mdl);
        }
        if let Some(i) = drop {
            let k = self.clips.remove(i);
            if let Err(e) = std::fs::remove_dir_all(&k.dir) {
                self.message = Some((false, format!("It couldn't be deleted: {e}.")));
            }
            self.clip = None;
            self.dirty = true;
            let next = i.min(self.clips.len().saturating_sub(1));
            if let Some(c) = self.clips.get(next).map(|k| k.clip.clone()) {
                self.choose(c, mdl);
            }
        }
    }

    fn place_ui(&mut self, ui: &mut egui::Ui, clip: &Clip) {
        let before = self.spot;
        let s = &mut self.spot;
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                if theme::button(ui, "Where it was")
                    .on_hover_text("Back to the place and size it had in its own model")
                    .clicked()
                {
                    *s = Spot::of(clip);
                }
                if theme::button(ui, "Turn 180°")
                    .on_hover_text("Turn it to face the other way, where it is")
                    .clicked()
                {
                    s.turn_deg[2] = half_turned(s.turn_deg[2]);
                }
                if theme::button(ui, "Other end")
                    .on_hover_text("To the other end of the vehicle, facing the other way. Lights that follow the driving direction are switched to match.")
                    .clicked()
                {
                    s.to[0] = 0.0 - s.to[0];
                    s.to[1] = 0.0 - s.to[1];
                    s.turn_deg[2] = half_turned(s.turn_deg[2]);
                }
            });
        });
        form_row(
            ui,
            "Middle (m)",
            "X is along the vehicle, Y across it, Z up",
            |ui| {
                let [x, y, z] = &mut s.to;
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
        form_row(ui, "Turn", "Round each axis, in degrees", |ui| {
            let [x, y, z] = &mut s.turn_deg;
            numbers(
                ui,
                &mut [
                    ("x ", x, 0.5, -360.0..=360.0, "°"),
                    ("y ", y, 0.5, -360.0..=360.0, "°"),
                    ("z ", z, 0.5, -360.0..=360.0, "°"),
                ],
            )
        });
        if self.stretch {
            form_row(
                ui,
                "Size",
                "Along its length, width and height. 1 is the size it was made.",
                |ui| {
                    let [x, y, z] = &mut s.scale;
                    numbers(
                        ui,
                        &mut [
                            ("x × ", x, 0.002, 0.01..=100.0, ""),
                            ("y × ", y, 0.002, 0.01..=100.0, ""),
                            ("z × ", z, 0.002, 0.01..=100.0, ""),
                        ],
                    )
                },
            );
        } else {
            form_row(ui, "Size", "1 is the size it was made", |ui| {
                let changed = numbers(ui, &mut [("× ", &mut s.scale[0], 0.005, 0.01..=100.0, "")]);
                if changed {
                    s.scale = [s.scale[0]; 3];
                }
            });
        }
        if ui
            .checkbox(&mut self.stretch, "Set length, width and height separately")
            .changed()
            && !self.stretch
        {
            s.scale = [s.scale[0]; 3];
        }
        if self.spot != before {
            self.dirty = true;
        }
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
        let now = names
            .iter()
            .skip(1)
            .position(|n| *n == self.parent)
            .map_or(0, |i| i + 1);
        if now == 0 {
            self.parent.clear();
        }
        let hint = "It moves with this part. The game sets the body on the track by its bogies, so a piece of the body goes on the part that holds the body, or it comes apart from it on slopes and in curves.";
        let pick = form_row(ui, "Attach to", hint, |ui| {
            let w = ui.available_width();
            theme::dropdown(ui, "splice-attach", w, &names, Some(now), &self.parent)
        });
        if let Some(i) = pick {
            self.parent_set = true;
            self.parent = if i == 0 {
                String::new()
            } else {
                names[i].to_string()
            };
        }
    }

    fn paste(&self, ws: &Workspace, mdl: &Mdl) -> Option<Result<Change, String>> {
        let (m, clip) = (self.model.as_ref()?, self.clip.as_ref()?);
        crashlog::action(format!(
            "splicer: paste {} at {:?} into {}, cut out {:?}",
            clip.file.display(),
            self.spot,
            self.file.display(),
            self.cut_out.then_some(self.room)
        ));
        let spec = PasteSpec {
            clip,
            spot: self.spot,
            parent: self.parent.clone(),
            lods: if self.every_lod {
                (0..mdl.lods().len()).collect()
            } else {
                vec![self.lod]
            },
            cut_out: self.cut_out.then(|| (self.room, self.through())),
            own_gear: self.keeps_gear(),
            lights: self.lights,
        };
        Some(splice::paste(ws, &self.file, &self.at, mdl, m, &spec))
    }
}

/// Turned half round, from -180 (not included) to 180 degrees.
fn half_turned(deg: f64) -> f64 {
    if deg > 0.0 {
        deg.rem_euclid(360.0) - 180.0
    } else {
        180.0 - (-deg).rem_euclid(360.0)
    }
}

fn cm(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn mm(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn dim(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::p().text_dim)).wrap());
}

/// The front, middle or back third of the vehicle, or (3) all of it, with a little
/// room where it ends.
fn preset((lo, hi): ([f64; 3], [f64; 3]), which: usize) -> Region {
    const ROOM: f64 = 0.1;
    let mut r = Region {
        lo: lo.map(|v| cm(v - ROOM)),
        hi: hi.map(|v| cm(v + ROOM)),
    };
    let third = (hi[0] - lo[0]) / 3.0;
    if which <= 1 {
        r.lo[0] = cm(hi[0] - third * (which + 1) as f64);
    }
    if which == 1 || which == 2 {
        r.hi[0] = cm(hi[0] - third * which as f64);
    }
    r
}

/// Which part of its vehicle a piece is.
fn where_from(c: &Clip) -> &'static str {
    match (c.cut_sides[0], c.cut_sides[1]) {
        (true, false) => "Front",
        (false, true) => "Back",
        (true, true) => "Middle",
        (false, false) => "Part",
    }
}

/// The box to cut with: a handle on every side.
fn take_box(r: &Region, ok: bool) -> SpliceBox {
    let c = r.center();
    let handles = (0..6)
        .map(|i| {
            let k = i / 2;
            let (mut at, mut dir) = (c, [0.0; 3]);
            (at[k], dir[k]) = if i % 2 == 0 {
                (r.lo[k], -1.0)
            } else {
                (r.hi[k], 1.0)
            };
            Handle {
                at,
                dir,
                from: None,
            }
        })
        .collect();
    SpliceBox {
        place: tpf3_formats::mdl::IDENTITY,
        lo: r.lo,
        hi: r.hi,
        ok,
        handles,
    }
}

/// The piece being placed: an arrow along each axis of the model. The box is what
/// gets cut out, if anything does.
fn paste_box(clip: &Clip, spot: &Spot, hole: &splice::Placed, cut_out: bool) -> SpliceBox {
    let m = spot.matrix();
    let handles = (0..3)
        .map(|k| {
            let reach: f64 = (0..3).map(|c| (m[c * 4 + k] * clip.hi[c]).abs()).sum();
            let mut dir = [0.0; 3];
            dir[k] = 1.0;
            let (mut from, mut at) = (spot.to, spot.to);
            from[k] += reach;
            at[k] += reach + 0.9;
            Handle {
                at,
                dir,
                from: Some(from),
            }
        })
        .collect();
    let (lo, hi) = if cut_out {
        (hole.region.lo, hole.region.hi)
    } else {
        (clip.lo, clip.hi)
    };
    SpliceBox {
        place: m,
        lo,
        hi,
        ok: true,
        handles,
    }
}

/// The surface of what is held, where it is now.
fn held_shape(mdl: &Mdl, list: &[panwell::NodeMesh], held: &[Held]) -> Vec<[f64; 3]> {
    let nodes = mdl.nodes(0);
    let mut out = Vec::new();
    for h in held {
        if let Some(n) = h.node {
            let below = parts::subtree(&nodes, n);
            let all = list.iter().filter(|m| below.contains(&m.node));
            out.extend(all.flat_map(|m| m.corners()).flatten());
            continue;
        }
        // A piece of one part, or everything in the box.
        let mut only = Choices::new();
        if let Some(part) = &h.part {
            for m in list {
                for s in 0..m.raw.submeshes.len() {
                    only.insert(m.key(s), m.key(s) == *part);
                }
            }
        }
        let room = Region {
            lo: h.region.lo.map(|v| v - 0.002),
            hi: h.region.hi.map(|v| v + 0.002),
        };
        let t = splice::survey(list, &room, &only).triangles;
        out.extend(t.iter().map(|p| p.map(f64::from)));
    }
    out
}

/// The LOD on screen with parts in their new place.
fn moved(
    mdl: &Mdl,
    lod: usize,
    list: &[panwell::NodeMesh],
    p: &place::Placed,
    how: &Placing,
) -> WellPreview {
    let nodes = mdl.nodes(lod);
    let mut parts = Vec::new();
    for (i, raw) in &p.meshes {
        let n = &list[*i];
        for s in 0..n.raw.submeshes.len() {
            parts.push((n.node, s, panwell::drawn(n, raw, s)));
        }
    }
    let gone: BTreeSet<usize> = p
        .gone
        .iter()
        .flat_map(|i| parts::subtree(&nodes, *i))
        .collect();
    for n in list.iter().filter(|n| gone.contains(&n.node)) {
        for s in 0..n.raw.submeshes.len() {
            parts.push((n.node, s, DrawnPart::default()));
        }
    }
    for (i, by) in &p.moves {
        let below = parts::subtree(&nodes, *i);
        for n in list.iter().filter(|n| below.contains(&n.node)) {
            for s in 0..n.raw.submeshes.len() {
                let was = panwell::drawn(n, &n.raw, s);
                let mut d = was.clone();
                for p in &mut d.positions {
                    *p = parts::apply(by, p.map(f64::from)).map(|v| v as f32);
                }
                for v in &mut d.normals {
                    let [x, y, z] = v.map(f64::from);
                    *v = [0, 1, 2].map(|r| (by[r] * x + by[4 + r] * y + by[8 + r] * z) as f32);
                }
                if how.copy {
                    // Both are drawn as one.
                    d.positions.extend(was.positions);
                    d.normals.extend(was.normals);
                    d.uvs.extend(was.uvs);
                }
                parts.push((n.node, s, d));
            }
        }
    }
    WellPreview {
        lod,
        parts,
        own: None,
    }
}

/// The LOD on screen with a section taken out and its ends drawn together.
fn drawn_together(lod: usize, list: &[panwell::NodeMesh], j: &shorten::Joined) -> WellPreview {
    let mut parts = Vec::new();
    for (i, n) in list.iter().enumerate() {
        let changed = j.meshes.iter().find(|m| m.0 == i).map(|m| &m.1);
        let by = j.shift[n.node] as f32;
        if changed.is_none() && by == 0.0 && !j.gone[n.node] {
            continue;
        }
        for s in 0..n.raw.submeshes.len() {
            let mut d = DrawnPart::default();
            if !j.gone[n.node] {
                d = panwell::drawn(n, changed.unwrap_or(&n.raw), s);
                d.positions.iter_mut().for_each(|p| p[0] += by);
            }
            parts.push((n.node, s, d));
        }
    }
    WellPreview {
        lod,
        parts,
        own: None,
    }
}

/// Buttons that tick every part of a list, none, or only the one that was clicked in
/// the 3D view. True if one was used.
fn tick_buttons(
    ui: &mut egui::Ui,
    list: &[Reached],
    choices: &mut Choices,
    clicked: Option<&PartKey>,
) -> bool {
    if list.len() < 2 {
        return false;
    }
    let mut set: Option<Vec<bool>> = None;
    let all = |on: bool| Some(vec![on; list.len()]);
    ui.horizontal(|ui| {
        theme::button_group(ui, |ui| {
            if theme::button(ui, "All").clicked() {
                set = all(true);
            }
            if theme::button(ui, "None").clicked() {
                set = all(false);
            }
            if let Some(k) = clicked.filter(|k| list.iter().any(|p| p.key == **k)) {
                if theme::button(ui, "Only the one I clicked")
                    .on_hover_text(format!("Ticks {} and unticks the others", k.0))
                    .clicked()
                {
                    set = Some(list.iter().map(|p| p.key == *k).collect());
                }
            }
        });
    });
    let Some(set) = set else { return false };
    for (p, on) in list.iter().zip(set) {
        choices.insert(p.key.clone(), on);
    }
    true
}

/// Every piece kept in `dir`, the newest first.
fn read_clipboard(dir: &Path) -> Vec<Kept> {
    let dirs: BTreeSet<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("clip.json").is_file())
        .collect();
    dirs.into_iter()
        .rev()
        .filter_map(|dir| match Clip::load(&dir) {
            Ok(clip) => Some(Kept {
                dir,
                clip: Arc::new(clip),
            }),
            Err(e) => {
                crashlog::action(format!("splicer: {}: {e}", dir.display()));
                None
            }
        })
        .collect()
}
