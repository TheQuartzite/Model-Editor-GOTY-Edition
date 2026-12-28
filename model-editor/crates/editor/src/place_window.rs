//! The Labels and seats panel: puts text, people and the ways in and out of a
//! vehicle where they belong, in the 3D view.
//!
//! Everything is a draft until it's saved. The reading and writing is in
//! [`tpf3_formats::places`], the clicking and dragging in [`crate::placer`].

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::places::{
    self, column, set_column, shifted, turned, Block, Doorway, Entrance, Facing, Item, Label,
    Places, Point, Seat,
};
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::placer::{Event, Ground, Handles, Mark, Spot};
use crate::theme;
use crate::tool_icons::{clear_of_scroll_bar, form_row, numbers, panel_title, step, ToolIcon};
use crate::viewport::Viewport;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Labels,
    Seats,
    Entrances,
}

pub enum PlaceEvent {
    None,
    Close,
    Saved(Done),
}

const CREW: Color32 = Color32::from_rgb(255, 160, 60);
const PASSENGER: Color32 = Color32::from_rgb(110, 235, 135);
const LABEL: Color32 = Color32::from_rgb(120, 200, 255);
const WAY_IN: Color32 = Color32::from_rgb(255, 235, 130);

/// A label type, and what to call it.
const TYPES: [(&str, &str); 7] = [
    ("LINE_NAME", "Line name"),
    ("NEXT_STOP", "Next stop"),
    ("NAME", "Vehicle name"),
    ("COMPANY_NAME", "Company name"),
    ("STATION_NAME", "Station name"),
    ("CUSTOM", "Text from a construction"),
    ("NONE", "Nothing"),
];
const POSES: [(&str, &str); 5] = [
    ("sitting", "Sitting"),
    ("idle", "Standing"),
    ("driving", "Driving"),
    ("driving_upright", "Driving, upright"),
    ("walk", "Walking"),
];
/// What "Letters only" writes: the first run of letters.
const LETTERS: &str = "([a-zA-Z-]+)";

#[derive(Clone)]
struct Draft {
    places: Places,
    tab: Tab,
    chosen: BTreeSet<usize>,
}

/// How something chosen is repeated along the vehicle.
struct Repeat {
    times: f64,
    every: f64,
}

pub struct PlaceWindow {
    pub file: PathBuf,
    /// The model text all of this was read from.
    mdl_src: String,
    places: Places,
    pub tab: Tab,
    /// Places in the list of the open tab.
    chosen: BTreeSet<usize>,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    /// What the last undo step was for, and when, so that dragging a number makes
    /// one step.
    last_step: (&'static str, f64),
    /// How things were when a drag began.
    grabbed: Option<Places>,
    adding: bool,
    /// A block of seats rather than one.
    rows: bool,
    block: Block,
    crew: bool,
    /// Turn new seats by the backrest that was clicked.
    by_backrest: bool,
    /// Heading of new seats without one.
    heading: f64,
    /// What a new label starts as: the last one that was changed.
    new_label: Label,
    /// Height of the floor new seats stand on.
    floor: f64,
    cut_on: bool,
    /// Above the floor.
    cut: f64,
    /// Height passengers wait at.
    outside: f64,
    repeat: Repeat,
    doors: Vec<Doorway>,
    /// The load of the model the doors were found in.
    seen_load: Option<u64>,
    /// The labels as last sent to the 3D view.
    shown: Option<Vec<Label>>,
    error: Option<String>,
    /// Scroll the list to what was just chosen in the 3D view.
    reveal: bool,
    /// How tall the whole list was when it was last drawn.
    list_height: f32,
    /// The chosen labels go back onto the surface behind them once the 3D view is
    /// at hand.
    onto_surface: bool,
    /// One label is being dragged over the model.
    on_surface: bool,
}

fn dim(t: &str) -> RichText {
    RichText::new(t).color(theme::p().text_dim)
}

/// Heights within a few centimetres of each other count as one; the usual one wins.
fn usual(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.iter()
        .copied()
        .max_by_key(|a| v.iter().filter(|b| (*a - **b).abs() < 0.03).count())
}

fn cm(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn mm(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

impl PlaceWindow {
    pub fn new(file: PathBuf, mdl: &Mdl, tab: Tab) -> Self {
        let mut w = PlaceWindow {
            file,
            mdl_src: String::new(),
            places: Places::default(),
            tab,
            chosen: BTreeSet::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_step: ("", 0.0),
            grabbed: None,
            adding: false,
            rows: false,
            block: Block::default(),
            crew: false,
            by_backrest: true,
            heading: 0.0,
            new_label: Label::default(),
            floor: 1.1,
            cut_on: true,
            cut: 1.3,
            outside: 0.56,
            repeat: Repeat {
                times: 1.0,
                every: 0.85,
            },
            doors: Vec::new(),
            seen_load: None,
            shown: None,
            error: None,
            reveal: false,
            list_height: 0.0,
            onto_surface: false,
            on_surface: false,
        };
        w.read(mdl);
        w
    }

    fn read(&mut self, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        self.places = Places::read(mdl);
        self.undo.clear();
        self.redo.clear();
        self.grabbed = None;
        self.shown = None;
        self.chosen.retain(|i| *i < count(&self.places, self.tab));
        let p = &self.places;
        let seats = |crew: bool| {
            let s = p.seats.items.iter().filter(move |s| s.now.crew == crew);
            s.map(|s| s.now.at()[2]).collect::<Vec<_>>()
        };
        let ends = |last: bool| {
            let e = p.entrances.items.iter();
            e.filter_map(|e| match last {
                true => e.now.path.last(),
                false => e.now.path.first(),
            })
            .map(|q| q[2])
            .collect::<Vec<_>>()
        };
        let road = ["BUS", "TRUCK", "TRAM"].contains(&p.licence.as_str());
        self.outside = usual(ends(false)).unwrap_or(if road { 0.3 } else { 0.56 });
        self.floor = usual(seats(false))
            .or_else(|| usual(ends(true)))
            .or_else(|| usual(seats(true)))
            .unwrap_or(if road { 0.4 } else { 1.1 });
        // New labels start like those the model has.
        if let Some(l) = p.labels.items.last() {
            self.new_label = l.now.clone();
        }
    }

    pub fn is_changed(&self) -> bool {
        self.places.is_changed()
    }

    /// The text this was read from is what the model still has.
    pub fn is_of(&self, mdl: &Mdl) -> bool {
        self.mdl_src == mdl.file.src
    }

    /// Choose a label by its number in the file, from 1.
    pub fn choose_label(&mut self, number: usize) {
        self.go_to(Tab::Labels);
        let items = &self.places.labels.items;
        self.chosen = items
            .iter()
            .position(|l| l.from == Some(number - 1))
            .into_iter()
            .collect();
    }

    pub fn go_to(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.chosen.clear();
            self.adding = false;
            self.grabbed = None;
        }
    }

    /// Called when the panel closes, so that the view shows the model as it is.
    pub fn leave(&mut self, view: &mut Viewport) {
        view.placer = None;
        view.show_labels(None);
        self.shown = None;
        self.adding = false;
        self.grabbed = None;
    }

    // ----- Undo -----

    fn draft(&self) -> Draft {
        Draft {
            places: self.places.clone(),
            tab: self.tab,
            chosen: self.chosen.clone(),
        }
    }

    /// Remember how things are before a change. Changes of the same kind in quick
    /// succession make one step.
    fn before(&mut self, what: &'static str, was: Draft, now: f64) {
        let same = !what.is_empty() && self.last_step.0 == what && now - self.last_step.1 < 0.8;
        if !same {
            self.undo.push(was);
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_step = (what, now);
        self.error = None;
    }

    fn step_back(&mut self, forward: bool) {
        let now = self.draft();
        let (from, to) = match forward {
            false => (&mut self.undo, &mut self.redo),
            true => (&mut self.redo, &mut self.undo),
        };
        if let Some(d) = from.pop() {
            to.push(now);
            self.places = d.places;
            self.tab = d.tab;
            self.chosen = d.chosen;
        }
        self.last_step = ("", 0.0);
    }

    // ----- Changing things -----

    /// Move everything chosen, from how it was at `from`.
    fn move_from(&mut self, from: &Places, by: Point) {
        for i in &self.chosen {
            match self.tab {
                Tab::Labels => {
                    let was = &from.labels.items[*i].now;
                    self.places.labels.items[*i].now.place = shifted(&was.place, by);
                }
                Tab::Seats => {
                    let was = &from.seats.items[*i].now;
                    self.places.seats.items[*i].now.place = shifted(&was.place, by);
                }
                Tab::Entrances => {
                    let was = &from.entrances.items[*i].now;
                    self.places.entrances.items[*i].now.path = was
                        .path
                        .iter()
                        .map(|p| [0, 1, 2].map(|k| p[k] + by[k]))
                        .collect();
                }
            }
        }
    }

    fn turn_from(&mut self, from: &Places, angle: f64) {
        // Whole degrees, and right angles hold on a little.
        let mut deg = angle.to_degrees().round();
        let right = (deg / 90.0).round() * 90.0;
        if (deg - right).abs() <= 4.0 {
            deg = right;
        }
        let Some((at, axis)) = middle(from, self.tab, &self.chosen).zip(self.axis(from)) else {
            return;
        };
        for i in &self.chosen {
            match self.tab {
                Tab::Labels => {
                    let was = from.labels.items[*i].now.place;
                    self.places.labels.items[*i].now.place =
                        turned(&was, at, axis, deg.to_radians());
                }
                Tab::Seats => {
                    let was = from.seats.items[*i].now.place;
                    self.places.seats.items[*i].now.place =
                        turned(&was, at, axis, deg.to_radians());
                }
                Tab::Entrances => {}
            }
        }
    }

    /// What the chosen things turn about.
    fn axis(&self, p: &Places) -> Option<Point> {
        match self.tab {
            Tab::Labels => {
                let mut l = self.chosen.iter();
                let one = l.next().filter(|_| l.next().is_none())?;
                Some(p.labels.items[*one].now.faces())
            }
            Tab::Seats => Some([0.0, 0.0, 1.0]),
            Tab::Entrances => None,
        }
    }

    fn act(&mut self, e: Event, view: &Viewport, now: f64) {
        match e {
            Event::Choose { mark, add } => {
                if !add {
                    self.chosen.clear();
                }
                if let Some(i) = mark {
                    if !self.chosen.remove(&i) {
                        self.chosen.insert(i);
                    }
                    self.reveal = true;
                }
            }
            Event::Box(marks) => self.chosen.extend(marks),
            Event::Grab => {
                let was = self.draft();
                self.before("", was, now);
                self.grabbed = Some(self.places.clone());
            }
            Event::Drop => {
                let was = self.grabbed.take();
                if was.is_some_and(|g| g == self.places) {
                    self.undo.pop();
                } else if let (true, Some(i)) = (self.on_surface, self.chosen.first()) {
                    clear_of_bulges(&mut self.places.labels.items[*i].now, view);
                }
                self.on_surface = false;
            }
            Event::Slide(by) => {
                if let Some(g) = self.grabbed.take() {
                    self.move_from(&g, by.map(cm));
                    self.grabbed = Some(g);
                }
            }
            Event::Over(s) => {
                let Some(g) = self.grabbed.take() else { return };
                if let (Tab::Labels, Some(first)) = (self.tab, self.chosen.first().copied()) {
                    let mut l = g.labels.items[first].now.clone();
                    let (n, f) = (s.normal, l.faces());
                    if (0..3).map(|k| n[k] * f[k]).sum::<f64>() < 0.985 && self.chosen.len() == 1 {
                        l.lay(s.point, n);
                    } else {
                        l.set_middle([0, 1, 2].map(|k| s.point[k] + n[k] * 0.005));
                    }
                    let (a, b) = (
                        l.middle(),
                        self.grabbed_middle(&g, first).unwrap_or(l.middle()),
                    );
                    if self.chosen.len() == 1 {
                        self.on_surface = true;
                        self.places.labels.items[first].now.place = l.place;
                    } else {
                        self.move_from(&g, [0, 1, 2].map(|k| a[k] - b[k]));
                    }
                }
                self.grabbed = Some(g);
            }
            Event::Turn(a) => {
                if let Some(g) = self.grabbed.take() {
                    self.turn_from(&g, a);
                    self.grabbed = Some(g);
                }
            }
            Event::Corner(i, to) => {
                let (Some(g), Some(one)) = (&self.grabbed, self.chosen.first().copied()) else {
                    return;
                };
                match self.tab {
                    Tab::Labels => {
                        let mut l = g.labels.items[one].now.clone();
                        l.stretch(CORNERS[i], to);
                        self.places.labels.items[one].now = l;
                    }
                    Tab::Entrances => {
                        let was = g.entrances.items[one].now.path[i];
                        let mut y = cm(to[1]);
                        // The middle of the vehicle holds on to it a little.
                        if y.abs() < 0.08 {
                            y = 0.0;
                        }
                        self.places.entrances.items[one].now.path[i] = [cm(to[0]), y, was[2]];
                    }
                    Tab::Seats => {}
                }
            }
            Event::Put(s) => {
                let was = self.draft();
                let mut new = self.what_goes(view, &s);
                if let New::Labels(l) = &mut new {
                    l.iter_mut().for_each(|l| clear_of_bulges(l, view));
                }
                self.before("", was, now);
                self.add(new);
                if self.tab == Tab::Seats && self.crew && self.places.is_train() {
                    for i in self.chosen.clone() {
                        self.places.lead(i);
                    }
                }
                // One seat after the other is usual, one label isn't.
                if self.tab == Tab::Labels || self.rows && self.tab == Tab::Seats {
                    self.adding = false;
                }
            }
        }
    }

    fn grabbed_middle(&self, g: &Places, i: usize) -> Option<Point> {
        Some(g.labels.items.get(i)?.now.middle())
    }

    /// Add these at the end of the open tab's list, and choose them.
    fn add(&mut self, new: New) {
        let first = count(&self.places, self.tab);
        fn put<T>(list: &mut Vec<Item<T>>, new: Vec<T>) {
            list.extend(new.into_iter().map(|now| Item { from: None, now }));
        }
        match new {
            New::Labels(v) => put(&mut self.places.labels.items, v),
            New::Seats(v) => put(&mut self.places.seats.items, v),
            New::Entrances(v) => put(&mut self.places.entrances.items, v),
        }
        self.chosen = (first..count(&self.places, self.tab)).collect();
    }

    /// What a click there would add.
    fn what_goes(&self, view: &Viewport, s: &Spot) -> New {
        let node = || {
            let path = s
                .part
                .and_then(|p| Some(view.scene()?.parts.get(p)?.node_path.clone()));
            self.places.node_for(&path.unwrap_or_default())
        };
        match self.tab {
            Tab::Labels => {
                let mut l = self.new_label.clone();
                l.lay(s.point, s.normal);
                l.node = node();
                New::Labels(vec![l])
            }
            Tab::Seats => {
                // Passengers go with whatever the others do, usually the body.
                let same = self
                    .places
                    .seats
                    .items
                    .iter()
                    .rev()
                    .find(|x| x.now.crew == self.crew);
                let node = same.map_or_else(node, |x| x.now.node.clone());
                let seat = Seat {
                    node,
                    animation: match self.crew {
                        true => "driving_upright".into(),
                        false => "sitting".into(),
                    },
                    crew: self.crew,
                    ..Default::default()
                };
                let make = |at: Point, heading: f64| {
                    let mut x = seat.clone();
                    set_column(&mut x.place, 3, at.map(mm));
                    x.set_heading(heading);
                    x
                };
                if self.rows && !self.crew {
                    // Seats on both sides fill the width, so they go in the middle.
                    let y = match self.block.left > 0 && self.block.right > 0 {
                        true => 0.0,
                        false => s.point[1],
                    };
                    let v = self.block.seats([s.point[0], y, self.floor]);
                    return New::Seats(v.into_iter().map(|(at, h)| make(at, h)).collect());
                }
                let (at, heading) = self.settle(view, s);
                New::Seats(vec![make(at, heading)])
            }
            Tab::Entrances => {
                let side = if s.point[1] < 0.0 { -1.0 } else { 1.0 };
                New::Entrances(vec![Entrance::straight(
                    cm(s.point[0]),
                    side,
                    self.outside,
                    self.floor,
                )])
            }
        }
    }

    /// Where someone who sits on what was clicked is placed, and which way they
    /// look: on the floor below the cushion, just in front of the backrest.
    fn settle(&self, view: &Viewport, s: &Spot) -> (Point, f64) {
        let p = s.point;
        let mut z = p[2];
        if s.part.is_some() && s.normal[2] > 0.5 {
            // A cushion has the floor (or its own frame) well below it.
            let from = [p[0], p[1], p[2] - 0.3];
            if let Some((t, ..)) = view.surface_along(from, [0.0, 0.0, -1.0]) {
                if t < 0.35 {
                    z = from[2] - t;
                }
            }
        }
        // The floor is level: a centimetre more or less is a carpet or a frame, and
        // up to the top of a backrest it's a seat that stands on it.
        let near_floor = z - self.floor;
        if near_floor.abs() < 0.12 || (0.3..1.3).contains(&near_floor) {
            z = self.floor;
        }
        let mut at = [p[0], p[1], z];
        let mut heading = self.heading;
        // The backrest itself: whoever sits there faces the way it does.
        let n = s.normal;
        if self.by_backrest && p[2] - z > 0.3 && n[2].abs() < 0.7 {
            let d = match n[0].abs() >= n[1].abs() {
                true => [n[0].signum(), 0.0, 0.0],
                false => [0.0, n[1].signum(), 0.0],
            };
            heading = d[1].atan2(d[0]).to_degrees();
            at = [0, 1, 2].map(|k| at[k] + d[k] * places::BACKREST);
        } else if self.by_backrest {
            let high = [at[0], at[1], z + 0.8];
            let look = |d: Point, most: f64| {
                let (t, ..) = view.surface_along(high, d)?;
                (t < most).then_some((t, d))
            };
            // Along the vehicle first: the wall is close to a window seat too.
            let best = |a: Point, b: Point, most: f64| {
                let hits = [look(a, most), look(b, most)];
                hits.into_iter()
                    .flatten()
                    .min_by(|a, b| a.0.total_cmp(&b.0))
            };
            let back = best([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.55)
                .or_else(|| best([0.0, 1.0, 0.0], [0.0, -1.0, 0.0], 0.45));
            if let Some((t, d)) = back {
                heading = (-d[1]).atan2(-d[0]).to_degrees() + 0.0;
                let forth = places::BACKREST - t;
                at = [0, 1, 2].map(|k| at[k] - d[k] * forth);
            }
        }
        (at, heading)
    }

    /// Put the chosen labels flat on what they are in front of, or sunk into.
    fn lay_on_surface(&mut self, view: &Viewport) {
        for i in &self.chosen {
            let l = &mut self.places.labels.items[*i].now;
            let (mid, f) = (l.middle(), l.faces());
            let from = [0, 1, 2].map(|k| mid[k] + f[k] * 0.4);
            let Some((t, n, _)) = view
                .surface_along(from, f.map(|v| -v))
                .filter(|(t, ..)| *t < 0.8)
            else {
                continue;
            };
            l.lay([0, 1, 2].map(|k| from[k] - f[k] * t), n);
            clear_of_bulges(l, view);
        }
    }

    /// Copies of what's chosen, each made by `f`.
    fn copies(&self, f: impl Fn(Thing) -> Thing) -> New {
        let p = &self.places;
        let c = || self.chosen.iter().copied();
        match self.tab {
            Tab::Labels => New::Labels(
                c().filter_map(
                    |i| match f(Thing::Label(p.labels.items[i].now.clone().into())) {
                        Thing::Label(l) => Some(*l),
                        _ => None,
                    },
                )
                .collect(),
            ),
            Tab::Seats => New::Seats(
                c().filter_map(|i| match f(Thing::Seat(p.seats.items[i].now.clone())) {
                    Thing::Seat(l) => Some(l),
                    _ => None,
                })
                .collect(),
            ),
            Tab::Entrances => New::Entrances(
                c().filter_map(
                    |i| match f(Thing::Entrance(p.entrances.items[i].now.clone())) {
                        Thing::Entrance(l) => Some(l),
                        _ => None,
                    },
                )
                .collect(),
            ),
        }
    }

    fn repeat(&mut self) {
        let mut all = self.chosen.clone();
        for n in 1..=self.repeat.times as usize {
            // Towards the rear, like the rows of a block.
            let by = [-self.repeat.every * n as f64, 0.0, 0.0];
            let keep = self.chosen.clone();
            self.add(self.copies(|t| t.moved(by)));
            all.extend(&self.chosen);
            self.chosen = keep;
        }
        self.chosen = all;
    }

    fn remove(&mut self) {
        let gone = std::mem::take(&mut self.chosen);
        fn drop_all<T>(list: &mut Vec<Item<T>>, gone: &BTreeSet<usize>) {
            let mut i = 0;
            list.retain(|_| {
                i += 1;
                !gone.contains(&(i - 1))
            });
        }
        match self.tab {
            Tab::Labels => drop_all(&mut self.places.labels.items, &gone),
            Tab::Seats => drop_all(&mut self.places.seats.items, &gone),
            Tab::Entrances => drop_all(&mut self.places.entrances.items, &gone),
        }
    }

    // ----- The 3D view -----

    fn find_doors(&mut self, view: &Viewport) {
        let Some(sc) = view.scene().filter(|_| self.seen_load != Some(view.loads)) else {
            return;
        };
        self.seen_load = Some(view.loads);
        self.shown = None;
        let moving: BTreeSet<usize> = ["open_doors_left", "open_doors_right"]
            .iter()
            .filter_map(|e| sc.animations.get(*e))
            .flatten()
            .map(|(n, _)| *n)
            .collect();
        // What a part hangs on, up to the door leaf that carries it.
        let leaf = |mut n: usize| loop {
            if moving.contains(&n) {
                return Some(n);
            }
            n = sc.nodes[n].parent?;
        };
        let mut boxes: std::collections::BTreeMap<usize, (Point, Point)> = Default::default();
        for p in &sc.parts {
            let Some(n) = leaf(p.node) else { continue };
            let b = boxes
                .entry(n)
                .or_insert(([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]));
            for v in &p.positions {
                for (k, v) in v.iter().enumerate() {
                    b.0[k] = b.0[k].min(f64::from(*v));
                    b.1[k] = b.1[k].max(f64::from(*v));
                }
            }
        }
        // Lamps and buttons can be animated along with the doors. One mesh with the
        // doors of a whole side can't be told apart.
        let leaves: Vec<(Point, Point)> = boxes
            .into_values()
            .filter(|(lo, hi)| hi[2] - lo[2] > 1.2 && (0.25..3.0).contains(&(hi[0] - lo[0])))
            .collect();
        self.doors = places::doorways(&leaves);
    }

    /// Entrances for the doorways that have none yet.
    fn door_entrances(&self) -> Vec<Entrance> {
        self.doors
            .iter()
            .filter(|d| {
                !self.places.entrances.items.iter().any(|e| {
                    let p = e.now.path[0];
                    p[0] > d.from - 0.2 && p[0] < d.to + 0.2 && p[1] * d.side > 0.0
                })
            })
            .map(|d| {
                let inside = self.floor;
                Entrance::straight(cm((d.from + d.to) / 2.0), d.side, self.outside, inside)
            })
            .collect()
    }

    fn update_view(&mut self, ctx: &egui::Context, view: &mut Viewport) {
        self.find_doors(view);
        if view.scene().is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let labels: Vec<Label> = self
            .places
            .labels
            .items
            .iter()
            .map(|l| l.now.clone())
            .collect();
        if view.scene().is_some() && self.shown.as_ref() != Some(&labels) {
            let drawn = labels.iter().enumerate();
            view.show_labels(Some(drawn.filter_map(|(i, l)| l.drawn(i + 1)).collect()));
            self.shown = Some(labels);
        }
        let mut p = view.placer.take().unwrap_or_default();
        p.adding = self.adding;
        p.cut = (self.tab == Tab::Seats && self.cut_on).then_some(self.floor + self.cut);
        p.ground = match self.tab {
            Tab::Labels => Ground::Surface,
            Tab::Seats if self.rows && !self.crew && self.adding => Ground::Level(self.floor),
            _ => Ground::Either(self.floor),
        };
        p.marks = self.marks();
        p.ghost = match p.hover.filter(|_| self.adding) {
            Some(s) => self.what_goes(view, &s).marks(),
            None => Vec::new(),
        };
        p.handles = self.handles(view);
        view.placer = Some(p);
    }

    fn marks(&self) -> Vec<Mark> {
        let p = &self.places;
        let mut v: Vec<Mark> = match self.tab {
            Tab::Labels => p.labels.items.iter().map(|l| label_mark(&l.now)).collect(),
            Tab::Seats => p.seats.items.iter().map(|l| seat_mark(&l.now)).collect(),
            Tab::Entrances => {
                let e = p.entrances.items.iter();
                e.map(|l| entrance_mark(&l.now)).collect()
            }
        };
        for (i, m) in v.iter_mut().enumerate() {
            m.chosen = self.chosen.contains(&i);
            let (name, about) = self.row(i);
            m.hint = format!("{name}\n{about}");
            if self.tab != Tab::Seats {
                m.name = (i + 1).to_string();
            }
        }
        v
    }

    fn handles(&self, view: &Viewport) -> Option<Handles> {
        let at = middle(&self.places, self.tab, &self.chosen)?;
        let one = self.chosen.first().copied();
        let one = one.filter(|_| self.chosen.len() == 1);
        let mut h = Handles {
            at,
            ways: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            reach: view.reach_at(at).clamp(0.05, 20.0),
            turn: self.axis(&self.places),
            ..Default::default()
        };
        match (self.tab, one) {
            (Tab::Labels, Some(i)) => {
                let l = &self.places.labels.items[i].now;
                let unit = |v: Point| {
                    let n = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-9);
                    v.map(|x| x / n)
                };
                h.ways = vec![
                    unit(column(&l.place, 0)),
                    unit(column(&l.place, 1)),
                    l.faces(),
                ];
                h.corners = CORNERS
                    .iter()
                    .map(|c| l.point(c.map(|b| f64::from(u8::from(b)))))
                    .collect();
                h.corner_plane = l.faces();
            }
            (Tab::Entrances, Some(i)) => {
                h.corners = self.places.entrances.items[i].now.path.clone();
                h.corner_plane = [0.0, 0.0, 1.0];
            }
            _ => {}
        }
        Some(h)
    }

    /// The name of something in the open tab's list, and what stands beside it.
    fn row(&self, i: usize) -> (String, String) {
        match self.tab {
            Tab::Labels => {
                let l = &self.places.labels.items[i].now;
                let name = TYPES
                    .iter()
                    .find(|t| t.0 == l.kind)
                    .map_or(l.kind.as_str(), |t| t.1);
                (
                    format!("{}  {name}", i + 1),
                    format!("{} × {} m", mm(l.size[0]), mm(l.size[1])),
                )
            }
            Tab::Seats => {
                let s = &self.places.seats.items[i].now;
                let who = if s.crew { "Driver" } else { "Passenger" };
                let at = s.at();
                let pose = POSES
                    .iter()
                    .find(|p| p.0 == s.animation)
                    .map_or(s.animation.as_str(), |p| p.1);
                (
                    format!("{}  {who}, {}", i + 1, pose.to_lowercase()),
                    format!("{:.2} along, {:.2} across", at[0], at[1]),
                )
            }
            Tab::Entrances => {
                let e = &self.places.entrances.items[i].now;
                let p = e.path[0];
                let side = if p[1] > 0.0 { "Left" } else { "Right" };
                (
                    format!("{}  {side} side", i + 1),
                    format!("{:.2} along", p[0]),
                )
            }
        }
    }

    // ----- The panel -----

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        mdl: &Mdl,
        view: &mut Viewport,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> PlaceEvent {
        if !self.is_of(mdl) {
            self.read(mdl);
        }
        let now = ui.input(|i| i.time);
        for e in view
            .placer
            .as_mut()
            .map(|p| std::mem::take(&mut p.events))
            .unwrap_or_default()
        {
            self.act(e, view, now);
        }
        self.keys(ui.ctx(), now);
        let mut open = true;
        let mut save = false;
        egui::Panel::right("places-panel")
            .resizable(true)
            .default_size(380.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Seat, "Labels and seats");
                clear_of_scroll_bar(ui);
                egui::Panel::bottom("places-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| save = self.foot(ui));
                ui.add_space(4.0);
                let tabs = [Tab::Labels, Tab::Seats, Tab::Entrances];
                let names = ["Labels", "Seats", "Entry points"];
                let at = tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
                if let Some(i) = theme::segments(ui, "places-tab", &names, at) {
                    self.go_to(tabs[i]);
                }
                egui::ScrollArea::vertical()
                    .id_salt(("places-body", at))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        self.body(ui, now);
                    });
            });
        if std::mem::take(&mut self.onto_surface) {
            let was = self.draft();
            self.lay_on_surface(view);
            if was.places != self.places {
                self.before("", was, now);
            }
        }
        self.update_view(ui.ctx(), view);
        if save {
            return self.save(mdl, protected, backup);
        }
        match open {
            true => PlaceEvent::None,
            false => PlaceEvent::Close,
        }
    }

    fn keys(&mut self, ctx: &egui::Context, now: f64) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        use egui::{Key, Modifiers};
        let hit = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        let ctrl = Modifiers::COMMAND;
        if hit(ctrl | Modifiers::SHIFT, Key::Z) || hit(ctrl, Key::Y) {
            self.step_back(true);
        } else if hit(ctrl, Key::Z) {
            self.step_back(false);
        } else if hit(Modifiers::NONE, Key::Delete) && !self.chosen.is_empty() {
            let was = self.draft();
            self.remove();
            self.before("", was, now);
        } else if self.adding && hit(Modifiers::NONE, Key::Escape) {
            self.adding = false;
        }
    }

    fn body(&mut self, ui: &mut egui::Ui, now: f64) {
        let (closed, unread) = match self.tab {
            Tab::Labels => (&self.places.labels.closed, self.places.labels.unread()),
            Tab::Seats => (&self.places.seats.closed, self.places.seats.unread()),
            Tab::Entrances => (
                &self.places.entrances.closed,
                self.places.entrances.unread(),
            ),
        };
        if let Some(why) = closed {
            ui.add_space(6.0);
            ui.colored_label(theme::p().warn, why);
            return;
        }
        if unread > 0 {
            ui.add_space(6.0);
            ui.colored_label(theme::p().warn, format!("{unread} more in this model couldn't be read, because the file works out their values. They stay as they are."));
        }
        step(ui, "1  Add");
        match self.tab {
            Tab::Labels => self.add_labels(ui),
            Tab::Seats => self.add_seats(ui),
            Tab::Entrances => self.add_entrances(ui, now),
        }
        let n = count(&self.places, self.tab);
        step(ui, "2  Choose and move");
        if n == 0 {
            ui.label(dim(match self.tab {
                Tab::Labels => "This model has no labels yet.",
                Tab::Seats => "This model has no seats yet.",
                Tab::Entrances => "This model has no entry points yet.",
            }));
            return;
        }
        ui.label(dim("Click one in the 3D view or here. Shift-click adds more, and Shift-drag draws a box round them. Drag it, or its arrows and ring."));
        if self.tab == Tab::Seats {
            self.drivers_everywhere(ui, now);
        }
        self.list(ui, n);
        if self.chosen.is_empty() {
            return;
        }
        self.group(ui, now);
        let was = self.draft();
        let what = match self.tab {
            Tab::Labels => {
                step(ui, "3  Change it");
                self.label_form(ui);
                "label"
            }
            Tab::Seats => {
                step(ui, "3  Change it");
                self.seat_form(ui);
                "seat"
            }
            Tab::Entrances => {
                if self.chosen.len() == 1 {
                    step(ui, "3  Change it");
                    self.entrance_form(ui);
                }
                "entrance"
            }
        };
        if was.places != self.places {
            self.before(what, was, now);
        }
    }

    /// Says so when drivers show in every vehicle of a train, and puts it right.
    fn drivers_everywhere(&mut self, ui: &mut egui::Ui, now: f64) {
        let all = self.places.everywhere_drivers();
        let text = match all.len() {
            0 => return,
            1 => "The driver shows in every vehicle of a train.".to_string(),
            n => format!("{n} drivers show in every vehicle of a train."),
        };
        ui.colored_label(theme::p().warn, text);
        if theme::button(ui, "Only in the leading vehicle")
            .on_hover_text("Each is then only in the cab the train is driven from: those facing the front while it runs forwards, those facing the rear while it runs backwards. A direction you set stays.")
            .clicked()
        {
            let was = self.draft();
            for i in all {
                self.places.lead(i);
            }
            self.before("", was, now);
        }
    }

    fn add_button(&mut self, ui: &mut egui::Ui, name: &str, hint: &str) {
        let text = if self.adding { "Stop adding" } else { name };
        if theme::wide_primary(ui, text, true)
            .on_hover_text(hint)
            .clicked()
        {
            self.adding = !self.adding;
            if self.adding {
                self.chosen.clear();
            }
        }
        if self.adding {
            ui.colored_label(theme::p().accent, hint);
        }
    }

    fn add_labels(&mut self, ui: &mut egui::Ui) {
        self.add_button(
            ui,
            "Add a label",
            "Click the model where the middle of the text goes. It lies flat on the surface there.",
        );
    }

    fn add_seats(&mut self, ui: &mut egui::Ui) {
        let who = ["Passenger", "Driver"];
        if let Some(i) = theme::segments(ui, "places-who", &who, usize::from(self.crew)) {
            self.crew = i == 1;
        }
        if !self.crew {
            let ways = ["One seat", "Rows of seats"];
            if let Some(i) = theme::segments(ui, "places-rows", &ways, usize::from(self.rows)) {
                self.rows = i == 1;
            }
        }
        let rows = self.rows && !self.crew;
        if rows {
            let b = &mut self.block;
            let (mut n, mut l, mut r) = (b.rows as f64, b.left as f64, b.right as f64);
            form_row(
                ui,
                "Rows",
                "How many, and how far from one to the next",
                |ui| {
                    numbers(
                        ui,
                        &mut [
                            ("", &mut n, 0.05, 1.0..=60.0, " rows"),
                            ("every  ", &mut b.pitch, 0.005, 0.3..=5.0, " m"),
                        ],
                    )
                },
            );
            form_row(
                ui,
                "Across",
                "Seats on either side of the aisle, as seen looking forwards",
                |ui| {
                    numbers(
                        ui,
                        &mut [
                            ("", &mut l, 0.03, 0.0..=6.0, " left"),
                            ("", &mut r, 0.03, 0.0..=6.0, " right"),
                        ],
                    )
                },
            );
            form_row(ui, "Width", "Of one seat, and of the aisle", |ui| {
                numbers(
                    ui,
                    &mut [
                        ("seat  ", &mut b.width, 0.005, 0.3..=1.5, " m"),
                        ("aisle  ", &mut b.aisle, 0.005, 0.0..=3.0, " m"),
                    ],
                )
            });
            (b.rows, b.left, b.right) =
                (n.round() as usize, l.round() as usize, r.round() as usize);
            let ways = ["Forwards", "Backwards", "Each other"];
            let all = [Facing::Forwards, Facing::Backwards, Facing::EachOther];
            let at = all.iter().position(|f| *f == b.facing).unwrap_or(0);
            form_row(ui, "Facing", "", |ui| {
                if let Some(i) = theme::segments(ui, "places-facing", &ways, at) {
                    b.facing = all[i];
                }
            });
        }
        form_row(
            ui,
            "Floor",
            "Height of the floor above the rail or road. Feet are here: a seat's place is on the floor, not on its cushion.",
            |ui| numbers(ui, &mut [("", &mut self.floor, 0.005, -1.0..=20.0, " m")]),
        );
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.cut_on, "Cut the model open")
                .on_hover_text("Hides everything above a height, in the 3D view only, so that you can see and click the seats inside");
            ui.add_enabled_ui(self.cut_on, |ui| {
                numbers(ui, &mut [("", &mut self.cut, 0.01, 0.05..=10.0, " m above the floor")])
            });
        });
        if !rows {
            ui.checkbox(&mut self.by_backrest, "Fit to the seat I click").on_hover_text("Finds the backrest near where you click, sets the person just in front of it, and turns them away from it");
        }
        match rows {
            true => {
                let n = self.block.rows * (self.block.left + self.block.right);
                self.add_button(
                    ui,
                    &format!("Add {n} seats"),
                    "Click where the front row goes. The others follow behind it.",
                );
            }
            false if self.crew => self.add_button(
                ui,
                "Add a driver",
                "Click the driver's seat, or the floor where they stand.",
            ),
            false => self.add_button(
                ui,
                "Add seats",
                "Click one seat after the other. Press Esc to stop.",
            ),
        }
    }

    fn add_entrances(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.label(dim(
            "The way passengers walk in and out, from the platform or pavement to the middle of the vehicle.",
        ));
        form_row(
            ui,
            "Heights",
            "Above the rail or road: where passengers wait, and the floor inside",
            |ui| {
                numbers(
                    ui,
                    &mut [
                        ("outside  ", &mut self.outside, 0.005, -1.0..=20.0, " m"),
                        ("inside  ", &mut self.floor, 0.005, -1.0..=20.0, " m"),
                    ],
                )
            },
        );
        let new = self.door_entrances();
        let doors = self.doors.len();
        if doors == 0 {
            ui.label(dim(
                "No doors were found by their opening animations. Add the entry points by hand.",
            ));
        } else {
            let name = match new.len() {
                0 => "Every door has one".to_string(),
                n => format!("Put one at each door ({n})"),
            };
            if theme::wide_primary(ui, name, !new.is_empty())
                .on_hover_text(format!("{doors} doorways were found by the parts that move when the doors open. The file has no link between an entry point and its door: the place is all there is."))
                .clicked()
            {
                let was = self.draft();
                self.before("", was, now);
                self.add(New::Entrances(new));
            }
        }
        let text = if self.adding {
            "Stop adding"
        } else {
            "Add one by hand"
        };
        if theme::button(ui, text)
            .on_hover_text("Then click the side of the vehicle where the door is")
            .clicked()
        {
            self.adding = !self.adding;
            self.chosen.clear();
        }
        if self.adding {
            ui.colored_label(
                theme::p().accent,
                "Click the side of the vehicle where the door is. Press Esc to stop.",
            );
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, n: usize) {
        let mut hit = None;
        let height = 150.0;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("places-list")
            .max_height(height)
            .auto_shrink([false, true]);
        if let (true, Some(i)) = (std::mem::take(&mut self.reveal), self.chosen.first()) {
            let row = self.list_height / n as f32;
            area = area.vertical_scroll_offset((row * (*i as f32 + 0.5) - height / 2.0).max(0.0));
        }
        let drawn = area.show(ui, |ui| {
            theme::visible_rows(ui, "places-rows", n, |ui, i| {
                let (name, side) = self.row(i);
                if theme::noted_row(ui, &name, &side, self.chosen.contains(&i)).clicked() {
                    hit = Some(i);
                }
            });
        });
        self.list_height = drawn.content_size.y;
        if let Some(i) = hit {
            let m = ui.input(|i| i.modifiers);
            if m.shift {
                // Everything from the first one chosen to here.
                let from = self.chosen.first().copied().unwrap_or(i);
                self.chosen.extend(from.min(i)..=from.max(i));
            } else if m.command {
                if !self.chosen.remove(&i) {
                    self.chosen.insert(i);
                }
            } else {
                self.chosen = [i].into();
            }
            self.adding = false;
        }
    }

    /// What can be done with all of the chosen at once.
    fn group(&mut self, ui: &mut egui::Ui, now: f64) {
        let was = self.draft();
        let mut did = false;
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                if theme::button(ui, "Copy")
                    .on_hover_text("Put a copy beside it, to drag where it goes")
                    .clicked()
                {
                    let by = match self.tab {
                        Tab::Labels => [0.0, 0.0, -0.3],
                        _ => [-0.6, 0.0, 0.0],
                    };
                    self.add(self.copies(|t| t.moved(by)));
                    did = true;
                }
                if theme::button(ui, "Other side")
                    .on_hover_text("Put a copy in the same place on the other side of the vehicle")
                    .clicked()
                {
                    self.add(self.copies(|t| t.mirrored(1)));
                    did = true;
                }
                if theme::button(ui, "Other end")
                    .on_hover_text("Put a copy in the same place at the other end of the vehicle")
                    .clicked()
                {
                    self.add(self.copies(|t| t.mirrored(0)));
                    if self.tab == Tab::Seats {
                        for i in self.chosen.clone() {
                            self.places.follow_direction(i);
                        }
                    }
                    did = true;
                }
                if theme::button(ui, "Remove")
                    .on_hover_text("Take it out of the model (Delete)")
                    .clicked()
                {
                    self.remove();
                    did = true;
                }
            });
        });
        if self.tab == Tab::Labels && !self.chosen.is_empty() {
            self.onto_surface = theme::button(ui, "Lay on the surface")
                .on_hover_text("Puts it flat on the bodywork nearest to it, just clear of it. Use it when the text has sunk into the model or stands off it.")
                .clicked();
        }
        if self.tab != Tab::Labels && !self.chosen.is_empty() {
            let mut go = false;
            form_row(
                ui,
                "Repeat",
                "Put more of the chosen ones behind them, towards the rear. With a negative distance they go in front.",
                |ui| {
                    // From the right, so that the numbers get what the button leaves.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        go = theme::button(ui, "Add").clicked();
                        numbers(
                            ui,
                            &mut [
                                ("", &mut self.repeat.times, 0.05, 1.0..=60.0, " more"),
                                ("every  ", &mut self.repeat.every, 0.005, -50.0..=50.0, " m"),
                            ],
                        );
                    });
                },
            );
            if go {
                self.repeat.times = self.repeat.times.round();
                self.repeat();
                did = true;
            }
        }
        if did {
            self.before("", was, now);
        }
    }

    /// The node something goes along with.
    fn node_row(&self, ui: &mut egui::Ui, node: &mut String) {
        let mut names: Vec<&str> = self.places.nodes.iter().map(|n| n.name.as_str()).collect();
        names.dedup();
        let at = names.iter().position(|n| n == node);
        let unlisted = if node.is_empty() {
            "The whole model"
        } else {
            node.as_str()
        }
        .to_string();
        form_row(
            ui,
            "Moves with",
            "The part of the model it goes along with, and is hidden with. In a tilting train that should be a part that leans.",
            |ui| {
                let w = ui.available_width();
                if let Some(i) = theme::dropdown(ui, "places-node", w, &names, at, &unlisted) {
                    *node = names[i].to_string();
                }
            },
        );
    }

    fn label_form(&mut self, ui: &mut egui::Ui) {
        let Some(first) = self.chosen.first().copied() else {
            return;
        };
        let was = self.places.labels.items[first].now.clone();
        let mut l = was.clone();
        let wide = ui.available_width() - 100.0;
        let choice = |ui: &mut egui::Ui, salt: &str, all: &[(&str, &str)], v: &mut String| {
            let names: Vec<&str> = all.iter().map(|a| a.1).collect();
            let at = all.iter().position(|a| a.0 == *v);
            if let Some(i) = theme::dropdown(ui, salt, wide, &names, at, v) {
                *v = all[i].0.to_string();
            }
        };
        let row = |ui: &mut egui::Ui, salt: &str, all: &[(&str, &str)], v: &mut String| {
            let names: Vec<&str> = all.iter().map(|a| a.1).collect();
            let at = all.iter().position(|a| a.0 == *v).unwrap_or(usize::MAX);
            if let Some(i) = theme::segments(ui, salt, &names, at.min(names.len())) {
                *v = all[i].0.to_string();
            }
        };
        form_row(ui, "Shows", "What the game writes there", |ui| {
            choice(ui, "places-type", &TYPES, &mut l.kind)
        });
        if l.kind == "CUSTOM" {
            ui.label(dim("The game takes this text from the construction the model is part of. On a vehicle it stays empty."));
        }
        if l.kind == "NEXT_STOP" {
            let mut n = l.offset as f64;
            form_row(
                ui,
                "Which stop",
                "How many stops further on. 0 is the first one.",
                |ui| {
                    ui.horizontal(|ui| {
                        ui.scope(|ui| {
                            ui.set_max_width(90.0);
                            numbers(ui, &mut [("+ ", &mut n, 0.05, -50.0..=50.0, " stops")]);
                        });
                        ui.checkbox(&mut l.relative, "from the next stop")
                            .on_hover_text(
                                "Unticked, it counts from the first stop of the line instead",
                            );
                    });
                },
            );
            l.offset = n.round() as i64;
        }
        // Which part of the text is shown.
        let letters = l.filter == "CUSTOM" && l.replace == "\\1" && l.expr.contains("a-zA-Z");
        let at = match l.filter.as_str() {
            "NUMBER" => 1,
            "CUSTOM" if letters => 2,
            "CUSTOM" => 3,
            _ => 0,
        };
        form_row(ui, "Only", "Leave out part of the text", |ui| {
            let names = ["All", "Digits", "Letters", "Rule"];
            match theme::segments(ui, "places-filter", &names, at) {
                Some(0) => l.filter = "NONE".into(),
                Some(1) => l.filter = "NUMBER".into(),
                Some(2) => {
                    l.filter = "CUSTOM".into();
                    (l.expr, l.replace) = (LETTERS.into(), "\\1".into());
                }
                Some(_) => {
                    l.filter = "CUSTOM".into();
                    (l.expr, l.replace) = ("(.+)".into(), "\\0".into());
                }
                None => {}
            }
        });
        if at == 3 {
            form_row(
                ui,
                "Find",
                "A regular expression. If nothing in the text fits it, the label is empty.",
                |ui| ui.add(egui::TextEdit::singleline(&mut l.expr).desired_width(f32::INFINITY)),
            );
            form_row(
                ui,
                "Write",
                "\\0 is all of what was found, \\1 the first part in brackets",
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut l.replace).desired_width(f32::INFINITY))
                },
            );
        }
        form_row(
            ui,
            "Size",
            "Width and height of its space. The letters are as high as that, shared by its lines.",
            |ui| {
                let [w, h] = &mut l.size;
                numbers(
                    ui,
                    &mut [
                        ("width  ", w, 0.005, 0.02..=30.0, " m"),
                        ("height  ", h, 0.002, 0.02..=10.0, " m"),
                    ],
                )
            },
        );
        if l.size != was.size {
            // It grows about its middle.
            let mid = was.middle();
            l.set_middle(mid);
        }
        let mid = l.middle().map(mm);
        let mut at = mid;
        form_row(
            ui,
            "Middle",
            "Along: + is towards the front. Across: + is left. Height above the rail or road.",
            |ui| {
                let [x, y, z] = &mut at;
                numbers(
                    ui,
                    &mut [
                        ("", x, 0.005, -200.0..=200.0, " along"),
                        ("", y, 0.002, -20.0..=20.0, " across"),
                        ("", z, 0.002, -5.0..=30.0, " high"),
                    ],
                )
            },
        );
        let by = [0, 1, 2].map(|k| at[k] - mid[k]);
        if by != [0.0; 3] {
            l.place = shifted(&l.place, by);
        }
        let ways = [
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
        ];
        let f = l.faces();
        let facing = ways
            .iter()
            .position(|w| (0..3).map(|k| w[k] * f[k]).sum::<f64>() > 0.75);
        form_row(
            ui,
            "Faces",
            "The side it can be read from. Choosing one stands it upright.",
            |ui| {
                let names = ["Left", "Right", "Front", "Rear"];
                if let Some(i) = theme::segments(ui, "places-faces", &names, facing.unwrap_or(4)) {
                    let mid = l.middle();
                    l.lay(mid, ways[i]);
                    l.set_middle(mid);
                }
            },
        );
        form_row(
            ui,
            "Align",
            "Where a text shorter than its space goes",
            |ui| {
                row(
                    ui,
                    "places-align",
                    &[("LEFT", "Left"), ("CENTER", "Middle"), ("RIGHT", "Right")],
                    &mut l.alignment,
                )
            },
        );
        form_row(ui, "", "", |ui| {
            row(
                ui,
                "places-valign",
                &[("TOP", "Top"), ("CENTER", "Middle"), ("BOTTOM", "Bottom")],
                &mut l.vertical,
            )
        });
        form_row(
            ui,
            "Too long",
            "What happens to a text longer than its space",
            |ui| {
                row(
                    ui,
                    "places-fit",
                    &[("SCALE", "Squeeze"), ("CUT", "Cut off"), ("NONE", "Run on")],
                    &mut l.fitting,
                )
            },
        );
        form_row(
            ui,
            "Colour",
            "And how solid it is: 1 can't be seen through",
            |ui| {
                let mut c = l.color.map(|v| v as f32);
                if ui.color_edit_button_rgb(&mut c).changed() {
                    l.color = c.map(|v| (f64::from(v) * 1e4).round() / 1e4);
                }
                numbers(ui, &mut [("solid  ", &mut l.alpha, 0.01, 0.0..=1.0, "")]);
            },
        );
        let mut glows = l.render_mode == "EMISSIVE";
        if ui
            .checkbox(&mut glows, "Glows")
            .on_hover_text(
                "Bright day and night, like an LED display. Otherwise it's lit like paint.",
            )
            .changed()
        {
            l.render_mode = if glows { "EMISSIVE" } else { "STD" }.into();
        }
        let mut lines = l.lines as f64;
        form_row(ui, "Lines", "How many lines the text may take", |ui| {
            numbers(ui, &mut [("", &mut lines, 0.03, 1.0..=20.0, "")])
        });
        if lines.round() as i64 != l.lines.max(1) {
            l.lines = lines.round() as i64;
        }
        form_row(
            ui,
            "Edges",
            "How the letters are drawn over what is behind them (alphaMode). Blended suits glass.",
            |ui| {
                choice(
                    ui,
                    "places-alpha",
                    &[("CUTOUT", "Sharp"), ("BLEND", "Blended"), ("NONE", "None")],
                    &mut l.alpha_mode,
                )
            },
        );
        self.node_row(ui, &mut l.node);
        if l == was {
            return;
        }
        self.new_label = l.clone();
        // The others that are chosen get what was changed, and keep the rest.
        let others: Vec<usize> = self.chosen.iter().copied().skip(1).collect();
        for i in others {
            let o = &mut self.places.labels.items[i].now;
            macro_rules! carry {
                ($($f:ident),*) => { $(if l.$f != was.$f { o.$f = l.$f.clone(); })* };
            }
            let mid = o.middle();
            carry!(
                size,
                kind,
                alignment,
                vertical,
                fitting,
                filter,
                expr,
                replace,
                offset,
                relative,
                lines,
                color,
                alpha,
                alpha_mode,
                render_mode,
                node
            );
            o.set_middle([0, 1, 2].map(|k| mid[k] + by[k]));
        }
        self.places.labels.items[first].now = l;
    }

    fn seat_form(&mut self, ui: &mut egui::Ui) {
        let Some(first) = self.chosen.first().copied() else {
            return;
        };
        let was = self.places.seats.items[first].now.clone();
        let mut s = was.clone();
        let wide = ui.available_width() - 100.0;
        form_row(
            ui,
            "For",
            "The driver is there even when nobody is on board",
            |ui| {
                let who = ["Passenger", "Driver"];
                if let Some(i) = theme::segments(ui, "places-crew", &who, usize::from(s.crew)) {
                    s.crew = i == 1;
                    s.animation = if s.crew { "driving_upright" } else { "sitting" }.into();
                }
            },
        );
        form_row(ui, "Posture", "The animation the person plays", |ui| {
            let names: Vec<&str> = POSES.iter().map(|p| p.1).collect();
            let at = POSES.iter().position(|p| p.0 == s.animation);
            if let Some(i) = theme::dropdown(ui, "places-pose", wide, &names, at, &s.animation) {
                s.animation = POSES[i].0.into();
            }
        });
        let at = s.at().map(mm);
        let mut to = at;
        form_row(ui, "Place", "Along: + is towards the front. Across: + is left. The height is that of the floor under them.", |ui| {
            let [x, y, z] = &mut to;
            numbers(
                ui,
                &mut [
                    ("", x, 0.005, -200.0..=200.0, " along"),
                    ("", y, 0.002, -20.0..=20.0, " across"),
                    ("", z, 0.002, -5.0..=30.0, " high"),
                ],
            )
        });
        let by = [0, 1, 2].map(|k| to[k] - at[k]);
        let heading = s.heading();
        let quarter = [0.0, 180.0, 90.0, -90.0];
        let near = |a: f64| ((heading - a + 540.0).rem_euclid(360.0) - 180.0).abs() < 1.0;
        let mut turn_to = None;
        let mut lead = None;
        let mut turned_round = false;
        form_row(ui, "Faces", "", |ui| {
            let names = ["Front", "Rear", "Left", "Right"];
            let now = quarter.iter().position(|q| near(*q)).unwrap_or(4);
            if let Some(i) = theme::segments(ui, "places-heading", &names, now) {
                turn_to = Some(quarter[i]);
            }
        });
        let mut deg = (heading * 10.0).round() / 10.0;
        form_row(
            ui,
            "Turned",
            "From facing the front, towards the left",
            |ui| {
                if numbers(ui, &mut [("", &mut deg, 0.5, -180.0..=180.0, "°")]) {
                    turn_to = Some(deg);
                }
            },
        );
        if s.crew {
            form_row(
                ui,
                "Driving",
                "In a train that runs both ways: when this driver is there. It counts for every vehicle of the train alike.",
                |ui| {
                    let names = ["Always", "Forwards", "Backwards"];
                    let at = match s.forward {
                        None => 0,
                        Some(true) => 1,
                        Some(false) => 2,
                    };
                    if let Some(i) = theme::segments(ui, "places-forward", &names, at) {
                        s.forward = [None, Some(true), Some(false)][i];
                        turned_round = true;
                    }
                },
            );
            let mut on = self.places.cab_of(&s.node).is_some();
            if self.places.is_train() || on {
                let hint = "Only the vehicle that leads the train then has this driver. The seat goes on a part that the game shows only there, such as a headlight, or on a new empty one.";
                if ui
                    .checkbox(&mut on, "Only in the leading vehicle")
                    .on_hover_text(hint)
                    .changed()
                {
                    lead = Some(on);
                }
            }
        }
        self.node_row(ui, &mut s.node);
        if self.places.seats.items.iter().any(|x| x.now.crew) {
            form_row(
                ui,
                "Drivers",
                "Which of the game's own drivers it gets",
                |ui| {
                    let l = &mut self.places.licence;
                    let names = [
                        "Train",
                        "Tram",
                        "Bus",
                        "Lorry",
                        "Ship",
                        "Aircraft",
                        "Open aircraft",
                        "Helicopter",
                    ];
                    let at = places::LICENCES.iter().position(|x| x == l);
                    if let Some(i) = theme::dropdown(ui, "places-licence", wide, &names, at, l) {
                        *l = places::LICENCES[i].into();
                    }
                },
            );
        }
        if s.crew != was.crew && s.crew {
            s.forward = None;
        }
        let all: Vec<usize> = self.chosen.iter().copied().collect();
        for i in all {
            let o = &mut self.places.seats.items[i].now;
            if s.crew != was.crew {
                (o.crew, o.animation) = (s.crew, s.animation.clone());
            }
            if s.animation != was.animation {
                o.animation = s.animation.clone();
            }
            if s.forward != was.forward {
                o.forward = s.forward;
            }
            if s.node != was.node {
                o.node = s.node.clone();
            }
            if by != [0.0; 3] {
                o.place = shifted(&o.place, by);
            }
            if let Some(d) = turn_to {
                o.set_heading(d);
            }
            if !self.places.seats.items[i].now.crew {
                continue;
            }
            match lead {
                Some(true) => self.places.lead(i),
                Some(false) => self.places.unlead(i),
                None if turned_round => self.places.follow_direction(i),
                None => {}
            }
        }
    }

    fn entrance_form(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.chosen.first().copied() else {
            return;
        };
        let path = &mut self.places.entrances.items[i].now.path;
        ui.label(dim(
            "Its points, from outside to inside. Along: + is towards the front. Across: + is left.",
        ));
        let n = path.len();
        let mut gone = None;
        for (k, p) in path.iter_mut().enumerate() {
            let name = match k {
                0 => "Outside",
                _ if k + 1 == n => "Inside",
                _ => "Between",
            };
            form_row(ui, name, "", |ui| {
                ui.horizontal(|ui| {
                    let room = if n > 2 { 34.0 } else { 0.0 };
                    let w = ui.available_width() - room;
                    ui.scope(|ui| {
                        ui.set_max_width(w);
                        let [x, y, z] = p;
                        numbers(
                            ui,
                            &mut [
                                ("", x, 0.01, -200.0..=200.0, " along"),
                                ("", y, 0.01, -20.0..=20.0, " across"),
                                ("", z, 0.005, -5.0..=30.0, " high"),
                            ],
                        );
                    });
                    if n > 2
                        && theme::button(ui, "×")
                            .on_hover_text("Take this point out")
                            .clicked()
                    {
                        gone = Some(k);
                    }
                });
            });
        }
        if let Some(k) = gone {
            path.remove(k);
        }
        if theme::button(ui, "Add a point between")
            .on_hover_text("For a way in with a bend, such as up steps and round a corner")
            .clicked()
        {
            let k = path.len() - 1;
            let mid = match path[..] {
                [.., a, b] => [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0),
                [a] => a,
                [] => [0.0; 3],
            };
            path.insert(k, mid);
        }
    }

    fn foot(&mut self, ui: &mut egui::Ui) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        let p = &self.places;
        let crew = p.seats.items.iter().filter(|s| s.now.crew).count();
        let text = match self.tab {
            Tab::Seats => format!(
                "{} passenger seats, {crew} for drivers. They don't change how many people fit: that is the capacity in Model details.",
                p.seats.items.len() - crew
            ),
            _ => String::new(),
        };
        if !text.is_empty() {
            ui.label(dim(&text).small());
        }
        let mut go = None;
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                let kind = theme::Kind::Normal;
                if theme::button_ex(ui, "Undo", kind, !self.undo.is_empty())
                    .on_hover_text("Ctrl+Z")
                    .clicked()
                {
                    go = Some(false);
                }
                if theme::button_ex(ui, "Redo", kind, !self.redo.is_empty())
                    .on_hover_text("Ctrl+Y")
                    .clicked()
                {
                    go = Some(true);
                }
            });
        });
        if let Some(f) = go {
            self.step_back(f);
        }
        theme::wide_primary(ui, "Save to the model", self.is_changed())
            .on_hover_text("Writes the labels, seats and entry points you changed into the .mdl. The rest of the file stays as it is, and Undo is in the status bar.")
            .clicked()
    }

    fn save(&mut self, mdl: &Mdl, protected: Vec<PathBuf>, backup: PathBuf) -> PlaceEvent {
        let count = |n: usize, one: &str, more: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {more}"),
        };
        let p = &self.places;
        let mut what = Vec::new();
        if p.labels.is_changed() {
            what.push(count(p.labels.items.len(), "label", "labels"));
        }
        if p.seats.is_changed() {
            what.push(count(p.seats.items.len(), "seat", "seats"));
        }
        if p.entrances.is_changed() {
            what.push(count(
                p.entrances.items.len(),
                "entry point",
                "entry points",
            ));
        }
        if what.is_empty() {
            what.push("the kind of driver".into());
        }
        let r = p.write(mdl).and_then(|w| {
            let mut plan = WritePlan::new();
            plan.add(self.file.clone(), w.text.clone().into_bytes());
            plan.commit(&CommitOptions {
                allow_overwrite: true,
                backup_dir: Some(backup),
                protected,
            })
            .map_err(|e| e.to_string())?;
            Ok(w)
        });
        match r {
            Ok(w) => {
                let name = self.file.file_name().unwrap_or_default().to_string_lossy();
                let mut msg = format!("Saved {} to {name}", what.join(", "));
                for n in &w.notes {
                    msg += &format!(". {n}");
                }
                crashlog::action(format!("labels and seats: {msg}"));
                let was = Some(mdl.file.src.clone());
                PlaceEvent::Saved(Done::written(msg, vec![(self.file.clone(), was, w.text)]))
            }
            Err(e) => {
                crashlog::action(format!("labels and seats failed: {e}"));
                self.error = Some(format!("Couldn't save: {e}"));
                PlaceEvent::None
            }
        }
    }
}

/// The corners of a label: which end along and up.
const CORNERS: [[bool; 2]; 4] = [[false, false], [true, false], [true, true], [false, true]];

/// Things to add to the open tab's list.
enum New {
    Labels(Vec<Label>),
    Seats(Vec<Seat>),
    Entrances(Vec<Entrance>),
}

impl New {
    fn marks(&self) -> Vec<Mark> {
        match self {
            New::Labels(v) => v.iter().map(label_mark).collect(),
            New::Seats(v) => v.iter().map(seat_mark).collect(),
            New::Entrances(v) => v.iter().map(entrance_mark).collect(),
        }
    }
}

enum Thing {
    Label(Box<Label>),
    Seat(Seat),
    Entrance(Entrance),
}

impl Thing {
    fn moved(self, by: Point) -> Thing {
        match self {
            Thing::Label(mut l) => {
                l.place = shifted(&l.place, by);
                Thing::Label(l)
            }
            Thing::Seat(mut s) => {
                s.place = shifted(&s.place, by);
                Thing::Seat(s)
            }
            Thing::Entrance(mut e) => {
                for p in &mut e.path {
                    *p = [0, 1, 2].map(|k| p[k] + by[k]);
                }
                Thing::Entrance(e)
            }
        }
    }

    fn mirrored(self, axis: usize) -> Thing {
        match self {
            Thing::Label(l) => Thing::Label(l.mirrored(axis).into()),
            Thing::Seat(s) => {
                let mut m = s.mirrored(axis);
                // The driver at the other end drives the other way.
                if axis == 0 {
                    m.forward = s.forward.map(|f| !f);
                }
                Thing::Seat(m)
            }
            Thing::Entrance(e) => Thing::Entrance(e.mirrored(axis)),
        }
    }
}

fn count(p: &Places, tab: Tab) -> usize {
    match tab {
        Tab::Labels => p.labels.items.len(),
        Tab::Seats => p.seats.items.len(),
        Tab::Entrances => p.entrances.items.len(),
    }
}

/// The middle of what's chosen, where its handles go.
fn middle(p: &Places, tab: Tab, chosen: &BTreeSet<usize>) -> Option<Point> {
    let at: Vec<Point> = chosen
        .iter()
        .filter_map(|i| match tab {
            Tab::Labels => Some(p.labels.items.get(*i)?.now.middle()),
            Tab::Seats => {
                let a = p.seats.items.get(*i)?.now.at();
                Some([a[0], a[1], a[2] + places::CUSHION])
            }
            Tab::Entrances => {
                let e = &p.entrances.items.get(*i)?.now.path;
                Some([0, 1, 2].map(|k| e.iter().map(|q| q[k]).sum::<f64>() / e.len() as f64))
            }
        })
        .collect();
    let n = at.len() as f64;
    (!at.is_empty()).then(|| [0, 1, 2].map(|k| at.iter().map(|q| q[k]).sum::<f64>() / n))
}

/// Bodywork is curved: move a label out as far as that bulges through it.
fn clear_of_bulges(l: &mut Label, view: &Viewport) {
    let f = l.faces();
    let mut most = 0.0_f64;
    for (x, y) in (0..15).map(|i| (f64::from(i % 5) / 4.0, f64::from(i / 5) / 2.0)) {
        let p = l.point([x, y]);
        let from = [0, 1, 2].map(|k| p[k] + f[k] * 0.1);
        if let Some((t, ..)) = view.surface_along(from, f.map(|v| -v)) {
            most = most.max(0.105 - t);
        }
    }
    // What isn't more than a bulge is something else: a handle, a mirror.
    if most < 0.08 {
        l.place = shifted(&l.place, f.map(|v| v * most));
    }
}

fn label_mark(l: &Label) -> Mark {
    let c = CORNERS.map(|c| l.point(c.map(|b| f64::from(u8::from(b)))));
    Mark {
        at: l.middle(),
        lines: (0..4).map(|i| [c[i], c[(i + 1) % 4]]).collect(),
        face: c.to_vec(),
        faces: Some(l.faces()),
        colour: LABEL,
        ..Default::default()
    }
}

/// A person, sitting or standing, looking the way they will.
fn seat_mark(s: &Seat) -> Mark {
    let at = |x: f64, y: f64, z: f64| -> Point {
        let m = &s.place;
        [0, 1, 2].map(|k| m[k] * x + m[4 + k] * y + m[8 + k] * z + m[12 + k])
    };
    let sits = !matches!(s.animation.as_str(), "idle" | "walk");
    let (hip, w) = (if sits { places::CUSHION } else { 0.85 }, 0.17);
    let (neck, head) = (hip + 0.58, hip + 0.72);
    let mut lines = Vec::new();
    for y in [-w, w] {
        lines.push([at(0.0, y, hip), at(0.0, y, neck)]);
        if sits {
            lines.push([at(0.0, y, hip), at(0.42, y, hip)]);
            lines.push([at(0.42, y, hip), at(0.42, y, 0.0)]);
        } else {
            lines.push([at(0.0, y, hip), at(0.0, y, 0.0)]);
        }
        let toe = if sits { 0.42 } else { 0.0 };
        lines.push([at(toe, y, 0.0), at(toe + 0.16, y, 0.0)]);
    }
    for z in [hip, neck] {
        lines.push([at(0.0, -w, z), at(0.0, w, z)]);
    }
    // The head, with a nose.
    let round: Vec<Point> = (0..=8)
        .map(|i| {
            let (s, c) = (f64::from(i) / 8.0 * std::f64::consts::TAU).sin_cos();
            at(0.0, 0.1 * c, head + 0.1 * s)
        })
        .collect();
    lines.extend(round.windows(2).map(|w| [w[0], w[1]]));
    lines.push([at(0.0, 0.0, head), at(0.2, 0.0, head)]);
    let far = if sits { 0.45 } else { 0.2 };
    Mark {
        at: at(if sits { 0.15 } else { 0.0 }, 0.0, hip),
        lines,
        face: vec![
            at(-0.1, -0.2, hip),
            at(far, -0.2, hip),
            at(far, 0.2, hip),
            at(-0.1, 0.2, hip),
        ],
        colour: if s.crew { CREW } else { PASSENGER },
        ..Default::default()
    }
}

fn entrance_mark(e: &Entrance) -> Mark {
    let p = &e.path;
    let mut lines: Vec<[Point; 2]> = p.windows(2).map(|w| [w[0], w[1]]).collect();
    // An arrow head at the end inside, level.
    if let [.., a, b] = p[..] {
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-9);
        let d = d.map(|v| v / l * 0.3);
        for s in [-0.6, 0.6] {
            lines.push([b, [b[0] - d[0] - d[1] * s, b[1] - d[1] + d[0] * s, b[2]]]);
        }
    }
    for q in p {
        lines.push([[q[0] - 0.12, q[1], q[2]], [q[0] + 0.12, q[1], q[2]]]);
    }
    let mid = [0, 1, 2].map(|k| p.iter().map(|q| q[k]).sum::<f64>() / p.len() as f64);
    Mark {
        at: mid,
        lines,
        colour: WAY_IN,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "return { version = 2, lods = { { node = { name = \"RootNode\", }, }, }, metadata = { transportVehicle = { carrier = \"RAIL\", }, }, }";

    fn window(tab: Tab) -> PlaceWindow {
        PlaceWindow::new("x.mdl".into(), &Mdl::parse(SRC).unwrap(), tab)
    }

    fn click(x: f64, y: f64) -> Event {
        Event::Put(Spot {
            point: [x, y, 1.1],
            normal: [0.0, 0.0, 1.0],
            part: None,
        })
    }

    #[test]
    fn rows_are_added_moved_and_undone() {
        let mut w = window(Tab::Seats);
        let view = Viewport::new(None);
        (w.adding, w.rows) = (true, true);
        w.act(click(5.0, 0.1), &view, 0.0);
        assert_eq!((w.chosen.len(), w.adding), (24, false));
        // Two at each window and the aisle between them, in the middle of the car.
        assert_eq!(w.places.seats.items[0].now.at()[1], 1.025);
        w.act(Event::Grab, &view, 1.0);
        w.act(Event::Slide([1.0, 0.0, 0.0]), &view, 1.1);
        w.act(Event::Slide([2.004, 0.0, 0.0]), &view, 1.2);
        w.act(Event::Drop, &view, 1.3);
        assert_eq!(w.places.seats.items[0].now.at()[0], 7.0);
        w.step_back(false);
        assert_eq!(w.places.seats.items[0].now.at()[0], 5.0);
        w.step_back(false);
        assert!(w.places.seats.items.is_empty() && !w.is_changed());
        w.step_back(true);
        assert_eq!(w.places.seats.items.len(), 24);
    }

    #[test]
    fn a_new_driver_only_leads() {
        let mut w = window(Tab::Seats);
        let view = Viewport::new(None);
        (w.adding, w.crew) = (true, true);
        w.act(click(5.0, 0.5), &view, 0.0);
        assert!(w.places.everywhere_drivers().is_empty());
        w.step_back(false);
        assert!(!w.is_changed());
    }

    #[test]
    fn a_drag_that_goes_nowhere_is_no_step() {
        let mut w = window(Tab::Seats);
        let view = Viewport::new(None);
        w.act(click(0.0, 0.5), &view, 0.0);
        let n = w.undo.len();
        w.act(Event::Grab, &view, 1.0);
        w.act(Event::Drop, &view, 1.1);
        assert_eq!(w.undo.len(), n);
    }

    #[test]
    fn repeats_and_the_other_end() {
        let mut w = window(Tab::Seats);
        let view = Viewport::new(None);
        w.act(click(4.0, 0.5), &view, 0.0);
        w.repeat = Repeat {
            times: 3.0,
            every: 0.8,
        };
        w.repeat();
        assert_eq!(w.chosen.len(), 4);
        assert!((w.places.seats.items[3].now.at()[0] - 1.6).abs() < 1e-9);
        w.chosen = [0].into();
        w.add(w.copies(|t| t.mirrored(0)));
        let s = &w.places.seats.items[4].now;
        assert_eq!(s.at(), [-4.0, 0.5, 1.1]);
        assert!((s.heading().abs() - 180.0).abs() < 1e-6);
    }
}
