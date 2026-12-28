//! Labels, seats and entrances of a `.mdl`: what a vehicle's metadata places by
//! coordinates for text and people.
//!
//! - `labelList.labels`: text such as line numbers. `transf` is the lower-left
//!   corner, relative to the node `childId`; text runs along its X, up is its Y.
//! - `seatProvider.seats`: where people sit or stand, relative to the node `group`.
//!   `transf` is on the floor; a person faces along its X.
//! - `transportVehicle.entrances`: paths passengers walk, in the model's own space.
//!
//! Everything is read into model space, changed there, and written back with edits
//! to only the values that changed. Entries whose values the file computes are left
//! alone.

use std::collections::{BTreeMap, BTreeSet};

use crate::lua::{quote, Edits, Node, Table, Value};
use crate::mdl::{mat_mul, Mdl, IDENTITY};
use crate::mdl_edit::{insert_entry, num, remove_entry, set_field};
use crate::mdl_tree::{at, keys, set_at};
use crate::parts::{checked, insert_children};
use crate::scene::invert;

pub type Point = [f64; 3];

/// Height of a cushion above the floor a seated person's feet are on, as in the
/// vehicles this was measured on.
pub const CUSHION: f64 = 0.43;
/// How far in front of the backrest a seated person is placed.
pub const BACKREST: f64 = 0.2;

pub const LABEL_TYPES: [&str; 6] = [
    "LINE_NAME",
    "NEXT_STOP",
    "NAME",
    "COMPANY_NAME",
    "STATION_NAME",
    "CUSTOM",
];
/// The animations the official Model Editor offers for a seat.
pub const SEAT_ANIMATIONS: [&str; 5] = ["sitting", "idle", "driving", "driving_upright", "walk"];
pub const LICENCES: [&str; 8] = [
    "RAIL",
    "TRAM",
    "BUS",
    "TRUCK",
    "WATER",
    "AIR",
    "AIR_OUTDOOR",
    "HELICOPTER",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// Name of the node it goes along with (`childId`), or empty.
    pub node: String,
    /// Lower-left corner in model space.
    pub place: [f64; 16],
    pub size: [f64; 2],
    pub kind: String,
    pub alignment: String,
    pub vertical: String,
    pub fitting: String,
    pub filter: String,
    /// `params.expr` and `params.replace`, for the filter `CUSTOM`.
    pub expr: String,
    pub replace: String,
    /// `params.offset` and `params.relative`, for the type `NEXT_STOP`.
    pub offset: i64,
    pub relative: bool,
    pub lines: i64,
    pub color: [f64; 3],
    pub alpha: f64,
    pub alpha_mode: String,
    pub render_mode: String,
    /// Empty for the game's usual one.
    pub font: String,
}

impl Default for Label {
    fn default() -> Self {
        Label {
            node: String::new(),
            place: IDENTITY,
            size: [1.0, 0.2],
            kind: "LINE_NAME".into(),
            alignment: "CENTER".into(),
            vertical: "CENTER".into(),
            fitting: "SCALE".into(),
            filter: "NONE".into(),
            expr: String::new(),
            replace: String::new(),
            offset: 0,
            relative: true,
            lines: 1,
            color: [1.0; 3],
            alpha: 1.0,
            alpha_mode: "CUTOUT".into(),
            render_mode: "STD".into(),
            font: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Seat {
    /// Name of the node it goes along with (`group`), or empty.
    pub node: String,
    /// On the floor, facing +X, in model space.
    pub place: [f64; 16],
    pub animation: String,
    pub crew: bool,
    /// Which way the train goes when this crew seat is taken. `None`: not written.
    pub forward: Option<bool>,
    /// `standing`, which the docs don't explain. Kept as it is.
    pub standing: Option<bool>,
}

impl Default for Seat {
    fn default() -> Self {
        Seat {
            node: String::new(),
            place: IDENTITY,
            animation: "sitting".into(),
            crew: false,
            forward: None,
            standing: None,
        }
    }
}

/// A path passengers walk along, from outside to inside.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entrance {
    pub path: Vec<Point>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item<T> {
    /// Its place in the list of the file it was read from, from 0; `None` if new.
    pub from: Option<usize>,
    pub now: T,
}

#[derive(Debug, Clone, PartialEq)]
pub struct List<T> {
    /// What the file had, by place. `None` for one that couldn't be read.
    was: Vec<Option<T>>,
    pub items: Vec<Item<T>>,
    /// Why the list can't be changed at all.
    pub closed: Option<String>,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        List {
            was: Vec::new(),
            items: Vec::new(),
            closed: None,
        }
    }
}

impl<T: Clone + PartialEq> List<T> {
    fn new(was: Vec<Option<T>>) -> Self {
        let items = was
            .iter()
            .enumerate()
            .filter_map(|(i, w)| w.clone().map(|now| Item { from: Some(i), now }));
        List {
            items: items.collect(),
            was,
            closed: None,
        }
    }

    /// How many entries the file has that couldn't be read, and stay as they are.
    pub fn unread(&self) -> usize {
        self.was.iter().filter(|w| w.is_none()).count()
    }

    pub fn is_changed(&self) -> bool {
        self.items.len() != self.was.iter().flatten().count()
            || self.items.iter().any(|i| self.old(i) != Some(&i.now))
    }

    fn old(&self, i: &Item<T>) -> Option<&T> {
        self.was.get(i.from?)?.as_ref()
    }

    fn removed(&self) -> BTreeSet<usize> {
        let kept: BTreeSet<usize> = self.items.iter().filter_map(|i| i.from).collect();
        (0..self.was.len())
            .filter(|i| self.was[*i].is_some() && !kept.contains(i))
            .collect()
    }
}

/// A node of the first LOD, by the name metadata finds it by.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub world: [f64; 16],
    /// Every LOD has a node of that name.
    pub everywhere: bool,
    /// Shown only on the vehicle that leads the train: while it runs forwards
    /// (true) or backwards (false).
    pub cab: Option<bool>,
    /// The nearest node above it with a name.
    pub above: String,
    /// Not in the file yet: made when something on it is saved.
    pub new: bool,
}

/// The animation event that shows a node only on the leading vehicle.
fn cab_event(forwards: bool) -> &'static str {
    match forwards {
        true => "front_forward_parts",
        false => "front_backward_parts",
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Places {
    pub labels: List<Label>,
    pub seats: List<Seat>,
    pub entrances: List<Entrance>,
    /// `seatProvider.drivingLicense`, or what fits the vehicle if there is none.
    pub licence: String,
    was_licence: Option<String>,
    /// The nodes something can go along with. Those without a name are left out.
    pub nodes: Vec<Place>,
    train: bool,
    reversible: bool,
}

/// All that `write` made, and what is worth knowing about it.
pub struct Written {
    pub text: String,
    pub notes: Vec<String>,
}

fn text_of(t: &Table, k: &str, or: &str) -> Option<String> {
    match t.get(k) {
        None => Some(or.into()),
        Some(n) => n.as_str().map(str::to_string),
    }
}

fn number_of(t: &Table, k: &str, or: f64) -> Option<f64> {
    match t.get(k) {
        None => Some(or),
        Some(n) => n.as_number(),
    }
}

fn flag_of(t: &Table, k: &str) -> Option<Option<bool>> {
    match t.get(k).map(|n| &n.value) {
        None => Some(None),
        Some(Value::Bool(b)) => Some(Some(*b)),
        Some(_) => None,
    }
}

fn numbers<const N: usize>(n: &Node) -> Option<[f64; N]> {
    let v: Option<Vec<f64>> = n.as_table()?.array().map(Node::as_number).collect();
    v?.try_into().ok()
}

fn numbers_of<const N: usize>(t: &Table, k: &str, or: [f64; N]) -> Option<[f64; N]> {
    match t.get(k) {
        None => Some(or),
        Some(n) => numbers(n),
    }
}

fn list(v: &[f64]) -> String {
    let v: Vec<String> = v.iter().map(|x| num(*x)).collect();
    format!("{{ {}, }}", v.join(", "))
}

fn seat_list(mdl: &Mdl) -> &'static str {
    let has = |p: &str| at(&mdl.file.root, &keys(p)).is_some();
    // Older files keep them with the transport vehicle, from where the game makes a
    // seatProvider of its own.
    if !has("metadata.seatProvider.seats") && has("metadata.transportVehicle.seats") {
        "metadata.transportVehicle.seats"
    } else {
        "metadata.seatProvider.seats"
    }
}

const LABELS: &str = "metadata.labelList.labels";
const ENTRANCES: &str = "metadata.transportVehicle.entrances";

/// The licence a vehicle's own crew would have, from how it travels.
fn usual_licence(mdl: &Mdl) -> &'static str {
    let tv = at(&mdl.file.root, &keys("metadata.transportVehicle")).and_then(Node::as_table);
    let modes: Vec<&str> = tv
        .and_then(|t| t.get_table("transportModes"))
        .map(|t| t.array().filter_map(Node::as_str).collect())
        .unwrap_or_default();
    let has = |m: &str| modes.iter().any(|x| x.contains(m));
    match tv.and_then(|t| t.get_str("carrier")).unwrap_or("RAIL") {
        _ if has("HELICOPTER") => "HELICOPTER",
        "TRAM" => "TRAM",
        "ROAD" if has("TRUCK") => "TRUCK",
        "ROAD" => "BUS",
        "WATER" => "WATER",
        "AIR" => "AIR",
        _ => "RAIL",
    }
}

impl Places {
    pub fn read(mdl: &Mdl) -> Places {
        let infos = mdl.nodes(0);
        let mut worlds: Vec<[f64; 16]> = Vec::with_capacity(infos.len());
        for n in &infos {
            let w = n.parent.map_or(n.local, |p| mat_mul(&worlds[p], &n.local));
            worlds.push(w);
        }
        let name = |i: usize| infos[i].node_path.rsplit('/').next().unwrap_or("");
        let leaf = |p: &str| p.rsplit('/').next().unwrap_or("").to_string();
        let others: Vec<BTreeSet<String>> = (1..mdl.lods().len())
            .map(|l| mdl.nodes(l).iter().map(|n| leaf(&n.node_path)).collect())
            .collect();
        let nodes: Vec<Place> = (0..infos.len())
            .filter(|i| !name(*i).is_empty() && !name(*i).starts_with('#'))
            .map(|i| Place {
                name: name(i).to_string(),
                world: worlds[i],
                everywhere: others.iter().all(|o| o.contains(name(i))),
                cab: [true, false].into_iter().find(|f| {
                    let e = cab_event(*f);
                    let has = |e: String| infos[i].animations.iter().any(|(k, _)| *k == e);
                    has(format!("{e}_on")) && has(format!("{e}_off"))
                }),
                above: std::iter::successors(infos[i].parent, |p| infos[*p].parent)
                    .map(name)
                    .find(|n| !n.is_empty() && !n.starts_with('#'))
                    .unwrap_or("")
                    .to_string(),
                new: false,
            })
            .collect();
        let vehicle = at(&mdl.file.root, &keys("metadata.transportVehicle"));
        let vehicle = vehicle.and_then(Node::as_table);
        let old = at(&mdl.file.root, &keys("metadata.railVehicle")).is_some();
        let mut p = Places {
            nodes,
            train: vehicle
                .and_then(|v| v.get_str("carrier"))
                .map_or(old, |c| c == "RAIL"),
            reversible: vehicle
                .and_then(|v| v.get("reversible"))
                .is_some_and(|n| matches!(n.value, Value::Bool(true))),
            ..Default::default()
        };
        // By name, or by number as TPF2 did.
        let node_of = |t: &Table, k: &str| -> Option<(String, [f64; 16])> {
            let Some(n) = t.get(k) else {
                return Some((String::new(), IDENTITY));
            };
            if let Some(s) = n.as_str() {
                return Some((s.to_string(), p.world_of(s)));
            }
            let i = n.as_number()? as usize;
            infos.get(i)?;
            Some((name(i).to_string(), worlds[i]))
        };
        let label = |n: &Node| -> Option<Label> {
            let t = n.as_table()?;
            let d = Label::default();
            let (node, world) = node_of(t, "childId")?;
            let none = Table::default();
            let params = match t.get("params") {
                None => &none,
                Some(p) => p.as_table()?,
            };
            Some(Label {
                node,
                place: mat_mul(&world, &numbers_of(t, "transf", IDENTITY)?),
                size: numbers_of(t, "size", [0.0; 2])?,
                kind: text_of(t, "type", "NONE")?,
                alignment: text_of(t, "alignment", "CENTER")?,
                vertical: text_of(t, "verticalAlignment", "CENTER")?,
                fitting: text_of(t, "fitting", "NONE")?,
                filter: text_of(t, "filter", "NONE")?,
                expr: text_of(params, "expr", "")?,
                replace: text_of(params, "replace", "")?,
                offset: number_of(params, "offset", 0.0)? as i64,
                relative: flag_of(params, "relative")?.unwrap_or(false),
                lines: number_of(t, "nLines", 1.0)? as i64,
                color: numbers_of(t, "color", d.color)?,
                alpha: number_of(t, "alpha", 1.0)?,
                alpha_mode: text_of(t, "alphaMode", "NONE")?,
                render_mode: text_of(t, "renderMode", "STD")?,
                font: text_of(t, "font", "")?,
            })
        };
        let seat = |n: &Node| -> Option<Seat> {
            let t = n.as_table()?;
            let (node, world) = node_of(t, "group")?;
            Some(Seat {
                node,
                place: mat_mul(&world, &numbers_of(t, "transf", IDENTITY)?),
                animation: text_of(t, "animation", "sitting")?,
                crew: flag_of(t, "crew")?.unwrap_or(false),
                forward: flag_of(t, "forward")?,
                standing: flag_of(t, "standing")?,
            })
        };
        let entrance = |n: &Node| -> Option<Entrance> {
            let path = n.as_table()?.get_table("path")?;
            let path: Option<Vec<Point>> = path.array().map(numbers).collect();
            path.filter(|p| !p.is_empty()).map(|path| Entrance { path })
        };
        let labels = read_list(mdl, LABELS, label);
        let seats = read_list(mdl, seat_list(mdl), seat);
        let entrances = read_list(mdl, ENTRANCES, entrance);
        (p.labels, p.seats, p.entrances) = (labels, seats, entrances);
        p.was_licence = at(
            &mdl.file.root,
            &keys("metadata.seatProvider.drivingLicense"),
        )
        .and_then(Node::as_str)
        .map(str::to_string);
        p.licence = p
            .was_licence
            .clone()
            .unwrap_or_else(|| usual_licence(mdl).into());
        p
    }

    /// Where the node of that name is at rest.
    pub fn world_of(&self, name: &str) -> [f64; 16] {
        self.nodes
            .iter()
            .find(|n| n.name == name)
            .map_or(IDENTITY, |n| n.world)
    }

    /// The travel direction in which the node of that name is shown on the leading
    /// vehicle only, if it is such a node.
    pub fn cab_of(&self, node: &str) -> Option<bool> {
        self.nodes.iter().find(|n| n.name == node)?.cab
    }

    /// Whether it's a vehicle of a train, where only one cab is driven from.
    pub fn is_train(&self) -> bool {
        self.train
    }

    /// The drivers that show in every vehicle of a train.
    pub fn everywhere_drivers(&self) -> Vec<usize> {
        let all = self.seats.items.iter().enumerate();
        all.filter(|(_, s)| self.train && s.now.crew && self.cab_of(&s.now.node).is_none())
            .map(|(i, _)| i)
            .collect()
    }

    /// Show seat `i` only on the leading vehicle, in the direction it's for, or else
    /// the one it faces. By the docs a seat does that when its node does: `forward`
    /// alone only tells the directions apart, in every vehicle.
    pub fn lead(&mut self, i: usize) {
        let s = &self.seats.items[i].now;
        let forwards = s.forward.unwrap_or(s.heading().abs() <= 90.0);
        let node = self.cab_node(forwards, &s.node.clone());
        let s = &mut self.seats.items[i].now;
        (s.node, s.forward) = (node, Some(forwards));
    }

    /// Put a driver that only leads on a node for the direction it's for now.
    pub fn follow_direction(&mut self, i: usize) {
        let s = &self.seats.items[i].now;
        if let (true, Some(was)) = (s.crew, self.cab_of(&s.node)) {
            match s.forward {
                Some(f) if f != was => self.lead(i),
                // Such a node is there in one direction only.
                None => self.unlead(i),
                _ => {}
            }
        }
    }

    /// Show seat `i` in every vehicle again.
    pub fn unlead(&mut self, i: usize) {
        let node = self.seats.items[i].now.node.clone();
        self.seats.items[i].now.node = self.off_cab(&node);
    }

    /// The nearest node at or above that one that's always there.
    fn off_cab(&self, node: &str) -> String {
        let mut at = node;
        for _ in 0..self.nodes.len() {
            match self.nodes.iter().find(|n| n.name == at) {
                Some(n) if n.cab.is_some() => at = &n.above,
                _ => break,
            }
        }
        at.to_string()
    }

    /// The name of a node shown only on the leading vehicle: one of the model's own,
    /// such as a headlight, or a new empty one beside what is on `beside`.
    fn cab_node(&mut self, forwards: bool, beside: &str) -> String {
        if self.cab_of(beside) == Some(forwards) {
            return beside.to_string();
        }
        // What is found by its name has to be the first of that name.
        let own = self.nodes.iter().enumerate().filter(|(i, n)| {
            n.cab == Some(forwards) && !self.nodes[..*i].iter().any(|o| o.name == n.name)
        });
        if let Some((_, n)) = own.max_by_key(|(i, n)| (n.everywhere, std::cmp::Reverse(*i))) {
            return n.name.clone();
        }
        let above = self.off_cab(beside);
        let base = if forwards {
            "driver_forward"
        } else {
            "driver_backward"
        };
        let name = (1..)
            .map(|i| match i {
                1 => base.to_string(),
                i => format!("{base}_{i}"),
            })
            .find(|n| !self.nodes.iter().any(|o| o.name == *n))
            .expect("there is always a free number");
        self.nodes.push(Place {
            name: name.clone(),
            world: self.world_of(&above),
            everywhere: true,
            cab: Some(forwards),
            above,
            new: true,
        });
        name
    }

    /// Make the new nodes that seats are on, in every LOD.
    fn make_nodes(&self, text: String) -> Result<String, String> {
        let used = |n: &&Place| n.new && self.seats.items.iter().any(|s| s.now.node == n.name);
        let new: Vec<&Place> = self.nodes.iter().filter(used).collect();
        if new.is_empty() {
            return Ok(text);
        }
        let mdl = Mdl::parse(text).map_err(|e| e.to_string())?;
        let mut kids: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
        for lod in 0..mdl.lods().len() {
            let infos = mdl.nodes(lod);
            if infos.is_empty() {
                continue;
            }
            for n in &new {
                let on = infos
                    .iter()
                    .position(|i| i.node_path.rsplit('/').next() == Some(&n.above))
                    .unwrap_or(0);
                let e = n.cab.map_or("", cab_event);
                let one = |e: String| {
                    format!("{e} = {{ params = {{ id = \"::/vehicle/shared/ani/{e}.ani\", }}, type = \"FILE_REF\", }}")
                };
                kids.entry((lod, on)).or_default().push(format!(
                    "{{ animations = {{ {}, {}, }}, name = {}, transf = {}, }}",
                    one(format!("{e}_off")),
                    one(format!("{e}_on")),
                    quote(&n.name),
                    list(&IDENTITY)
                ));
            }
        }
        let mut e = Edits::new();
        insert_children(&mut e, &mdl, kids)?;
        checked(e, &mdl.file.src)
    }

    pub fn is_changed(&self) -> bool {
        self.labels.is_changed()
            || self.seats.is_changed()
            || self.entrances.is_changed()
            || self.licence_changed()
    }

    /// The node to go along with for something on the part drawn by the node at
    /// `path` (names joined by `/`): that one, or the nearest above it that every
    /// LOD has.
    pub fn node_for(&self, path: &str) -> String {
        let known = |n: &&str| self.nodes.iter().any(|p| p.name == **n && p.everywhere);
        path.rsplit('/').find(known).unwrap_or("").to_string()
    }

    fn licence_changed(&self) -> bool {
        self.was_licence
            .as_ref()
            .is_some_and(|l| *l != self.licence)
    }

    /// `place` as seen from its node.
    fn local(&self, node: &str, place: &[f64; 16]) -> String {
        let inv = invert(&self.world_of(node)).unwrap_or(IDENTITY);
        list(&mat_mul(&inv, place))
    }

    /// The model with every change made. `mdl` must be what this was read from.
    pub fn write(&self, mdl: &Mdl) -> Result<Written, String> {
        let mut notes = Vec::new();
        let mut text = mdl.file.src.clone();
        let label = |l: &Label| self.label_fields(l);
        text = write_list(text, LABELS, &self.labels, &label)?;
        let seats = seat_list(mdl);
        let had_provider = at(&mdl.file.root, &keys("metadata.seatProvider")).is_some();
        if self.seats.is_changed() {
            let gone = self.seats.removed();
            text = self.make_nodes(text)?;
            text = write_list(text, seats, &self.seats, &|s| self.seat_fields(s))?;
            text = self.renumber(text, &gone, &mut notes)?;
            let backwards = |s: &Item<Seat>| s.now.crew && self.cab_of(&s.now.node) == Some(false);
            if self.seats.items.iter().any(backwards) && !self.reversible {
                notes.push("A driver is only there while the train runs backwards, and this vehicle isn't set as reversible (Edit model, Details).".into());
            }
        }
        if self.licence_changed()
            || (!had_provider && seats.contains("seatProvider") && !self.seats.items.is_empty())
        {
            text = set_at(
                &text,
                &keys("metadata.seatProvider.drivingLicense"),
                Some(&quote(&self.licence)),
            )?;
        }
        text = write_list(text, ENTRANCES, &self.entrances, &|e| {
            let p: Vec<String> = e.path.iter().map(|p| list(p)).collect();
            vec![("path".into(), format!("{{ {}, }}", p.join(", ")))]
        })?;
        self.confirm(&text)?;
        Ok(Written { text, notes })
    }

    /// Read `text` back and compare, so that an odd file is refused, not damaged.
    fn confirm(&self, text: &str) -> Result<(), String> {
        let m = Mdl::parse(text).map_err(|e| format!("that would break the file: {e}"))?;
        let now = Places::read(&m);
        let near = |a: &[f64], b: &[f64]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
        };
        fn ends<T>(l: &List<T>) -> Vec<&T> {
            l.items.iter().map(|i| &i.now).collect()
        }
        let (a, b) = (ends(&self.labels), ends(&now.labels));
        let labels = a.len() == b.len()
            && a.iter().zip(&b).all(|(a, b)| {
                near(&a.place, &b.place)
                    && near(&a.size, &b.size)
                    && (&a.kind, &a.node, &a.expr) == (&b.kind, &b.node, &b.expr)
            });
        let (a, b) = (ends(&self.seats), ends(&now.seats));
        let seats = a.len() == b.len()
            && a.iter()
                .zip(&b)
                .all(|(a, b)| near(&a.place, &b.place) && (&a.node, a.crew) == (&b.node, b.crew));
        let (a, b) = (ends(&self.entrances), ends(&now.entrances));
        let entrances = a.len() == b.len()
            && a.iter()
                .zip(&b)
                .all(|(a, b)| near(a.path.as_flattened(), b.path.as_flattened()));
        if labels && seats && entrances {
            Ok(())
        } else {
            Err("the file has an unusual layout there, so it was left alone".into())
        }
    }

    fn label_fields(&self, l: &Label) -> Vec<(String, String)> {
        let mut params = Vec::new();
        if l.filter == "CUSTOM" || !l.expr.is_empty() || !l.replace.is_empty() {
            params.push(format!("expr = {}", quote(&l.expr)));
            params.push(format!("replace = {}", quote(&l.replace)));
        }
        if l.kind == "NEXT_STOP" {
            params.push(format!("offset = {}", l.offset));
            params.push(format!("relative = {}", l.relative));
        }
        let params = match params.is_empty() {
            true => "{ }".to_string(),
            false => format!("{{ {}, }}", params.join(", ")),
        };
        let mut v = vec![
            ("alignment", quote(&l.alignment)),
            ("alpha", num(l.alpha)),
            ("alphaMode", quote(&l.alpha_mode)),
            ("childId", quote(&l.node)),
            ("color", list(&l.color)),
            ("filter", quote(&l.filter)),
            ("fitting", quote(&l.fitting)),
        ];
        if !l.font.is_empty() {
            v.push(("font", quote(&l.font)));
        }
        v.extend([
            ("nLines", l.lines.to_string()),
            ("params", params),
            ("renderMode", quote(&l.render_mode)),
            ("size", list(&l.size)),
            ("transf", self.local(&l.node, &l.place)),
            ("type", quote(&l.kind)),
            ("verticalAlignment", quote(&l.vertical)),
        ]);
        v.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    fn seat_fields(&self, s: &Seat) -> Vec<(String, String)> {
        let mut v = vec![("animation", quote(&s.animation))];
        if s.crew {
            v.push(("crew", "true".into()));
        }
        if let Some(f) = s.forward {
            v.push(("forward", f.to_string()));
        }
        v.push(("group", quote(&s.node)));
        if let Some(f) = s.standing {
            v.push(("standing", f.to_string()));
        }
        v.push(("transf", self.local(&s.node, &s.place)));
        v.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    /// Load configurations can list the seats they fill by number. Keep those lists
    /// right after seats came and went.
    fn renumber(
        &self,
        text: String,
        gone: &BTreeSet<usize>,
        notes: &mut Vec<String>,
    ) -> Result<String, String> {
        let mdl = Mdl::parse(text).map_err(|e| e.to_string())?;
        let lists = seat_numbers(&mdl);
        let used: Vec<usize> = lists.iter().flat_map(|(_, v)| v.iter().copied()).collect();
        if used.is_empty() {
            return Ok(mdl.file.src);
        }
        // The docs don't say whether they count from 0 or 1.
        let count = self.seats.was.len();
        let base = usize::from(!used.contains(&0) && used.contains(&count));
        if base == 0 && !used.contains(&0) {
            notes.push("This model's load configurations list their seats by number. They were taken to count from 0; check them in Model details › All values.".into());
        }
        let added: Vec<usize> = {
            let first = count - gone.len();
            let new = self.seats.items.iter().filter(|i| i.from.is_none());
            new.enumerate()
                .filter(|(_, s)| !s.now.crew)
                .map(|(i, _)| first + i + base)
                .collect()
        };
        let mut e = Edits::new();
        for (node, old) in &lists {
            let mut now: Vec<String> = old
                .iter()
                .filter(|n| **n < base || !gone.contains(&(**n - base)))
                .map(|n| {
                    let before = gone.iter().filter(|g| **g + base < *n).count();
                    (n - before).to_string()
                })
                .collect();
            if lists.len() == 1 {
                now.extend(added.iter().map(usize::to_string));
            }
            let old: Vec<String> = old.iter().map(usize::to_string).collect();
            if now != old {
                let body = match now.is_empty() {
                    true => "{ }".to_string(),
                    false => format!("{{ {}, }}", now.join(", ")),
                };
                e.replace(node.span, body);
            }
        }
        if lists.len() > 1 && !added.is_empty() {
            notes.push("This model has several loads that each list their seats by number, so the new seats aren't in any of them yet. Add them in Model details › All values.".into());
        }
        e.apply(&mdl.file.src).map_err(|e| e.to_string())
    }
}

/// Every list of seat numbers in the load configurations that isn't empty.
fn seat_numbers(mdl: &Mdl) -> Vec<(&Node, Vec<usize>)> {
    fn visit<'a>(n: &'a Node, out: &mut Vec<(&'a Node, Vec<usize>)>) {
        let Some(t) = n.as_table() else { return };
        if let Some(s) = t.get("seats") {
            let v: Option<Vec<usize>> = s.as_table().and_then(|t| {
                t.array()
                    .map(|n| n.as_number().map(|v| v as usize))
                    .collect()
            });
            if let Some(v) = v.filter(|v| !v.is_empty()) {
                out.push((s, v));
            }
        }
        for e in &t.entries {
            visit(&e.value, out);
        }
    }
    let mut out = Vec::new();
    let tv = at(&mdl.file.root, &keys("metadata.transportVehicle")).and_then(Node::as_table);
    for k in ["compartments", "compartmentsList"] {
        if let Some(c) = tv.and_then(|t| t.get(k)) {
            visit(c, &mut out);
        }
    }
    out
}

fn read_list<T: Clone + PartialEq>(
    mdl: &Mdl,
    path: &str,
    read: impl Fn(&Node) -> Option<T>,
) -> List<T> {
    let steps = keys(path);
    for n in 1..=steps.len() {
        let Some(node) = at(&mdl.file.root, &steps[..n]) else {
            return List::default();
        };
        if node.as_table().is_none() {
            return List {
                closed: Some(
                    "This model works its list out with a script, so it can't be changed here."
                        .into(),
                ),
                ..Default::default()
            };
        }
    }
    let t = at(&mdl.file.root, &steps).and_then(Node::as_table);
    List::new(t.into_iter().flat_map(Table::array).map(read).collect())
}

fn write_list<T: Clone + PartialEq>(
    text: String,
    path: &str,
    items: &List<T>,
    fields: &dyn Fn(&T) -> Vec<(String, String)>,
) -> Result<String, String> {
    if !items.is_changed() {
        return Ok(text);
    }
    if let Some(why) = &items.closed {
        return Err(why.clone());
    }
    let steps = keys(path);
    let parse = |t: String| Mdl::parse(t).map_err(|e| e.to_string());
    let apply = |e: Edits, m: &Mdl| e.apply(&m.file.src).map_err(|e| e.to_string());
    // What changed in place: only the values that differ.
    let mdl = parse(text)?;
    let mut e = Edits::new();
    let entries: Vec<&Node> = at(&mdl.file.root, &steps)
        .and_then(Node::as_table)
        .map(|t| t.array().collect())
        .unwrap_or_default();
    for i in &items.items {
        let (Some(from), Some(old)) = (i.from, items.old(i)) else {
            continue;
        };
        if *old == i.now {
            continue;
        }
        let node = entries.get(from).ok_or("the model changed meanwhile")?;
        let (old, now) = (fields(old), fields(&i.now));
        for (k, v) in &now {
            if !old.contains(&(k.clone(), v.clone())) {
                set_field(&mut e, &mdl.file.src, node, k, v);
            }
        }
        for (k, _) in old.iter().filter(|(k, _)| !now.iter().any(|n| n.0 == *k)) {
            crate::mdl_edit::remove_field(&mut e, &mdl.file.src, node, k);
        }
    }
    let text = apply(e, &mdl)?;
    // New ones, at the end.
    let new: Vec<&T> = items
        .items
        .iter()
        .filter(|i| i.from.is_none())
        .map(|i| &i.now)
        .collect();
    let text = if new.is_empty() {
        text
    } else {
        append(text, path, &new, fields)?
    };
    // Last, those that were taken out, while their numbers still hold.
    let gone = items.removed();
    if gone.is_empty() {
        return Ok(text);
    }
    let mdl = parse(text)?;
    let mut e = Edits::new();
    let t = at(&mdl.file.root, &steps).and_then(Node::as_table);
    for (_, n) in t
        .into_iter()
        .flat_map(Table::array)
        .enumerate()
        .filter(|(i, _)| gone.contains(i))
    {
        remove_entry(&mut e, &mdl.file.src, n.span.start, n.span.end);
    }
    apply(e, &mdl)
}

fn append<T>(
    text: String,
    path: &str,
    new: &[&T],
    fields: &dyn Fn(&T) -> Vec<(String, String)>,
) -> Result<String, String> {
    let steps = keys(path);
    let mut mdl = Mdl::parse(text).map_err(|e| e.to_string())?;
    if at(&mdl.file.root, &steps).is_none() {
        let t = set_at(&mdl.file.src, &steps, Some("{ }"))?;
        mdl = Mdl::parse(t).map_err(|e| e.to_string())?;
    }
    let src = &mdl.file.src;
    let node = at(&mdl.file.root, &steps).ok_or("the list couldn't be made")?;
    let indent = |p: usize| -> String {
        let line = src[..p].rfind('\n').map_or(0, |i| i + 1);
        src[line..]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    };
    let last = node.as_table().and_then(|t| t.array().last());
    let ind = match last {
        Some(l) => indent(l.span.start),
        None => format!("{}\t", indent(node.span.start)),
    };
    let entries: Vec<String> = new
        .iter()
        .map(|t| {
            let lines: Vec<String> = fields(t)
                .into_iter()
                .map(|(k, v)| format!("{ind}\t{k} = {v},\n"))
                .collect();
            format!("{{\n{}{ind}}}", lines.concat())
        })
        .collect();
    let mut e = Edits::new();
    match node.as_table() {
        Some(t) if !t.entries.is_empty() => {
            insert_entry(&mut e, src, node, &entries.join(&format!(",\n{ind}")));
        }
        _ => {
            let end = &ind[..ind.len() - 1];
            let body = entries.join(&format!(",\n{ind}"));
            e.replace(node.span, format!("{{\n{ind}{body},\n{end}}}"));
        }
    }
    e.apply(src).map_err(|e| e.to_string())
}

// ----- Working out places -----

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: Point) -> Option<Point> {
    let l = dot(a, a).sqrt();
    (l > 1e-9).then(|| a.map(|v| v / l))
}

/// One of a matrix's columns: 0 to 2 its axes, 3 where it is.
pub fn column(m: &[f64; 16], c: usize) -> Point {
    [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]]
}

pub fn set_column(m: &mut [f64; 16], c: usize, v: Point) {
    m[c * 4..c * 4 + 3].copy_from_slice(&v);
}

pub fn shifted(m: &[f64; 16], by: Point) -> [f64; 16] {
    let mut m = *m;
    for k in 0..3 {
        m[12 + k] += by[k];
    }
    m
}

/// `m` turned by `angle` (radians) about the line through `about` along `axis`.
pub fn turned(m: &[f64; 16], about: Point, axis: Point, angle: f64) -> [f64; 16] {
    let Some(u) = unit(axis) else { return *m };
    let (s, c) = angle.sin_cos();
    let spin = |v: Point| {
        let (k, w) = (dot(u, v) * (1.0 - c), cross(u, v));
        [0, 1, 2].map(|i| v[i] * c + w[i] * s + u[i] * k)
    };
    let mut out = *m;
    for i in 0..3 {
        set_column(&mut out, i, spin(column(m, i)));
    }
    let from = [0, 1, 2].map(|k| m[12 + k] - about[k]);
    let at = spin(from);
    set_column(&mut out, 3, [0, 1, 2].map(|k| about[k] + at[k]));
    out
}

impl Label {
    /// As the 3D preview draws it; `None` if there is nothing to see.
    pub fn drawn(&self, number: usize) -> Option<crate::scene::Label> {
        if self.kind == "NONE" || self.size.iter().any(|v| *v <= 0.0) {
            return None;
        }
        let side = |s: &str, a: &str, b: &str| i8::from(s == b) - i8::from(s == a);
        let custom = self.filter == "CUSTOM";
        Some(crate::scene::Label {
            number,
            car: None,
            node: None,
            transf: self.place.map(|v| v as f32),
            size: self.size.map(|v| v as f32),
            kind: self.kind.clone(),
            color: self.color.map(|v| v as f32),
            alpha: self.alpha.clamp(0.0, 1.0) as f32,
            emissive: self.render_mode == "EMISSIVE",
            align: side(&self.alignment, "LEFT", "RIGHT"),
            valign: side(&self.vertical, "BOTTOM", "TOP"),
            fitting: self.fitting.clone(),
            lines: self.lines.max(1) as u32,
            filter: self.filter.clone(),
            filter_expr: custom.then(|| self.expr.clone()),
            filter_replace: custom.then(|| self.replace.clone()),
        })
    }

    pub fn middle(&self) -> Point {
        self.point([0.5, 0.5])
    }

    /// A point of its rectangle, from 0 to 1 along and up.
    pub fn point(&self, at: [f64; 2]) -> Point {
        let m = &self.place;
        let (x, y) = (at[0] * self.size[0], at[1] * self.size[1]);
        [0, 1, 2].map(|k| m[k] * x + m[4 + k] * y + m[12 + k])
    }

    pub fn set_middle(&mut self, to: Point) {
        let at = self.middle();
        self.place = shifted(&self.place, [0, 1, 2].map(|k| to[k] - at[k]));
    }

    /// Which way its text faces.
    pub fn faces(&self) -> Point {
        unit(cross(column(&self.place, 0), column(&self.place, 1))).unwrap_or([0.0, 0.0, 1.0])
    }

    /// Put it flat on a surface facing `normal` with its middle at `at`, the text
    /// level and upright, or on a roof or floor running across the vehicle.
    pub fn lay(&mut self, at: Point, normal: Point) {
        let n = unit(normal).unwrap_or([0.0, -1.0, 0.0]);
        let up = if n[2].abs() > 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let y = unit([0, 1, 2].map(|k| up[k] - n[k] * dot(up, n))).unwrap_or(up);
        let mut m = IDENTITY;
        set_column(&mut m, 0, cross(y, n));
        set_column(&mut m, 1, y);
        set_column(&mut m, 2, n);
        self.place = m;
        // Just off the surface, or it flickers through it.
        self.set_middle([0, 1, 2].map(|k| at[k] + n[k] * 0.005));
    }

    /// The same label on the other side (`axis` 1) or the other end (`axis` 0),
    /// with its text still readable.
    pub fn mirrored(&self, axis: usize) -> Label {
        let mut l = self.clone();
        let flip = |mut v: Point| {
            v[axis] = -v[axis];
            v
        };
        let m = &self.place;
        set_column(&mut l.place, 0, flip(column(m, 0)).map(|v| -v));
        set_column(&mut l.place, 1, flip(column(m, 1)));
        set_column(&mut l.place, 2, flip(column(m, 2)));
        // The far end of the text is the near end over there.
        set_column(&mut l.place, 3, flip(self.point([1.0, 0.0])));
        l
    }

    /// What its size and place become when a corner is dragged to `to`. `corner`
    /// says which: 0 or 1 along and up. The opposite corner stays.
    pub fn stretch(&mut self, corner: [bool; 2], to: Point) {
        let still = self.point(corner.map(|c| f64::from(u8::from(!c))));
        let d = [0, 1, 2].map(|k| to[k] - still[k]);
        for (k, far) in corner.into_iter().enumerate() {
            let axis = column(&self.place, k);
            let l2 = dot(axis, axis).max(1e-12);
            let way = if far { 1.0 } else { -1.0 };
            let s = (dot(d, axis) / l2 * way).max(0.02);
            self.size[k] = (s * 1000.0).round() / 1000.0;
        }
        let now = self.point(corner.map(|c| f64::from(u8::from(!c))));
        self.place = shifted(&self.place, [0, 1, 2].map(|k| still[k] - now[k]));
    }
}

impl Seat {
    pub fn at(&self) -> Point {
        column(&self.place, 3)
    }

    /// Degrees it is turned from facing the front, counter-clockwise from above.
    pub fn heading(&self) -> f64 {
        self.place[1].atan2(self.place[0]).to_degrees()
    }

    /// Stand it upright, turned that many degrees.
    pub fn set_heading(&mut self, degrees: f64) {
        let at = self.at();
        let mut m = turned(&IDENTITY, [0.0; 3], [0.0, 0.0, 1.0], degrees.to_radians());
        for v in &mut m[..12] {
            // Straight angles without crumbs.
            if (*v - v.round()).abs() < 1e-9 {
                *v = v.round() + 0.0;
            }
        }
        set_column(&mut m, 3, at);
        self.place = m;
    }

    pub fn mirrored(&self, axis: usize) -> Seat {
        let mut s = self.clone();
        let (h, mut at) = (self.heading(), self.at());
        at[axis] = -at[axis];
        s.set_heading(if axis == 1 { -h } else { 180.0 - h });
        if axis == 0 && s.crew {
            // The cab at the other end is for the other direction.
            s.forward = s.forward.map(|f| !f);
        }
        set_column(&mut s.place, 3, at);
        s
    }
}

impl Entrance {
    /// From outside at `x` in to the middle of the vehicle. `side` is +1 for the
    /// left, seen in the direction of travel, and -1 for the right.
    pub fn straight(x: f64, side: f64, outside: f64, inside: f64) -> Entrance {
        Entrance {
            path: vec![[x, 3.0 * side, outside], [x, 0.0, inside]],
        }
    }

    pub fn mirrored(&self, axis: usize) -> Entrance {
        let mut e = self.clone();
        for p in &mut e.path {
            p[axis] = -p[axis] + 0.0;
        }
        e
    }
}

/// Which way the seats of a block look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    Forwards,
    Backwards,
    /// In pairs of rows that look at each other.
    EachOther,
}

/// Rows of seats across the vehicle, with an aisle between.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub rows: usize,
    /// From row to row.
    pub pitch: f64,
    /// Seats to the left and to the right of the aisle.
    pub left: usize,
    pub right: usize,
    /// From seat to seat within a row.
    pub width: f64,
    pub aisle: f64,
    pub facing: Facing,
}

impl Default for Block {
    fn default() -> Self {
        Block {
            rows: 6,
            pitch: 0.85,
            left: 2,
            right: 2,
            width: 0.5,
            aisle: 0.55,
            facing: Facing::Forwards,
        }
    }
}

impl Block {
    /// Where its seats go with the middle of the front row at `at`: the place on
    /// the floor, and the heading in degrees.
    pub fn seats(&self, at: Point) -> Vec<(Point, f64)> {
        let mut out = Vec::new();
        for r in 0..self.rows {
            let turned = match self.facing {
                Facing::Forwards => false,
                Facing::Backwards => true,
                Facing::EachOther => r % 2 == 0,
            };
            let x = at[0] - r as f64 * self.pitch;
            // From the left wall to the right one, the aisle after the left seats.
            let aisle = match self.left > 0 && self.right > 0 {
                true => self.aisle,
                false => 0.0,
            };
            let n = self.left + self.right;
            let left = (n as f64 * self.width + aisle) / 2.0;
            for i in 0..n {
                let past = if i < self.left { 0.0 } else { aisle };
                let y = left - self.width * (i as f64 + 0.5) - past;
                let heading = if turned { 180.0 } else { 0.0 };
                out.push(([x, at[1] + y, at[2]], heading));
            }
        }
        out
    }
}

/// A doorway found from the parts that move when the doors open: how far it reaches
/// along the vehicle, its side (+1 left, -1 right) and its lower edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Doorway {
    pub from: f64,
    pub to: f64,
    pub side: f64,
    pub sill: f64,
}

/// Put door leaves that belong to one opening together. Each leaf is its box.
pub fn doorways(leaves: &[(Point, Point)]) -> Vec<Doorway> {
    let mut out: Vec<Doorway> = Vec::new();
    for side in [1.0, -1.0] {
        let mut l: Vec<&(Point, Point)> = leaves
            .iter()
            .filter(|(lo, hi)| (lo[1] + hi[1]) * side > 0.0)
            .collect();
        l.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        let mut last: Option<Doorway> = None;
        for (lo, hi) in l {
            match &mut last {
                // Two leaves meet, or nearly.
                Some(d) if lo[0] - d.to < 0.12 && hi[0].max(d.to) - d.from < 2.6 => {
                    d.to = d.to.max(hi[0]);
                    d.sill = d.sill.min(lo[2]);
                }
                _ => {
                    out.extend(last.take());
                    last = Some(Doorway {
                        from: lo[0],
                        to: hi[0],
                        side,
                        sill: lo[2],
                    });
                }
            }
        }
        out.extend(last);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "function data()\nreturn {\n\tversion = 2,\n\tlods = { { node = { name = \"RootNode\", children = { { name = \"body\", transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 0, 1, 1 }, }, }, }, }, },\n\tmetadata = {\n\t\tlabelList = {\n\t\t\tlabels = {\n\t\t\t\t{\n\t\t\t\t\tchildId = \"body\", -- front\n\t\t\t\t\tsize = { 1.5, 0.25, },\n\t\t\t\t\ttransf = { 1, 0, 0, 0, 0, 0, 1, 0, 0, -1, 0, 0, 3, -1.4, 0.5, 1, },\n\t\t\t\t\ttype = \"NAME\",\n\t\t\t\t},\n\t\t\t},\n\t\t},\n\t\tseatProvider = {\n\t\t\tcrewModels = { },\n\t\t\tdrivingLicense = \"RAIL\",\n\t\t\tseats = {\n\t\t\t\t{ animation = \"driving_upright\", crew = true, group = \"body\", transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 5, 0.5, 0.2, 1, }, },\n\t\t\t\t{ animation = \"sitting\", group = \"body\", transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0.5, 0.2, 1, }, },\n\t\t\t\t{ animation = \"sitting\", group = \"body\", transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0.5, 0.2, 1, }, },\n\t\t\t},\n\t\t},\n\t\ttransportVehicle = {\n\t\t\tcarrier = \"RAIL\",\n\t\t\tcompartments = { { loadConfigs = { { cargoEntry = { capacity = 2, seats = { 1, 2 }, }, }, }, }, },\n\t\t\tentrances = { },\n\t\t},\n\t},\n}\nend\n";

    fn parse(s: &str) -> Mdl {
        Mdl::parse(s).unwrap()
    }

    #[test]
    fn a_driver_only_leads() {
        let m = parse(SRC);
        let mut p = Places::read(&m);
        assert!(p.is_train());
        assert_eq!(p.everywhere_drivers(), [0]);
        // One at the other end, looking the other way.
        let rear = p.seats.items[0].now.mirrored(0);
        p.seats.items.push(Item {
            from: None,
            now: rear,
        });
        p.lead(0);
        p.lead(3);
        let w = p.write(&m).unwrap();
        assert!(w.notes.iter().any(|n| n.contains("reversible")));
        let q = Places::read(&parse(&w.text));
        assert!(q.everywhere_drivers().is_empty());
        let got = |i: usize| {
            let s = &q.seats.items[i].now;
            (q.cab_of(&s.node), s.forward, s.at())
        };
        assert_eq!(got(0), (Some(true), Some(true), [7.0, 0.5, 1.2]));
        assert_eq!(got(3), (Some(false), Some(false), [-7.0, 0.5, 1.2]));
        let above = |n: &str| q.nodes.iter().find(|x| x.name == n).unwrap().above.clone();
        assert_eq!(above(&q.seats.items[0].now.node), "body");
        // A node that does it already is used again, and it can be undone.
        let mut q = q;
        let n = q.nodes.len();
        q.unlead(0);
        assert_eq!(q.seats.items[0].now.node, "body");
        q.lead(0);
        assert_eq!(q.nodes.len(), n);
        assert_eq!(q.write(&parse(&w.text)).unwrap().text, w.text);
    }

    #[test]
    fn reads_in_model_space() {
        let p = Places::read(&parse(SRC));
        assert_eq!(p.labels.items.len(), 1);
        assert_eq!(p.labels.items[0].now.point([0.0, 0.0]), [5.0, -1.4, 1.5]);
        assert_eq!(p.seats.items[0].now.at(), [7.0, 0.5, 1.2]);
        assert!(p.seats.items[0].now.crew && !p.is_changed());
        assert_eq!(p.write(&parse(SRC)).unwrap().text, SRC);
    }

    #[test]
    fn a_moved_label_changes_only_its_transf() {
        let m = parse(SRC);
        let mut p = Places::read(&m);
        let l = &mut p.labels.items[0].now;
        l.place = shifted(&l.place, [0.5, 0.0, 0.0]);
        let t = p.write(&m).unwrap().text;
        assert!(t.contains("0, -1, 0, 0, 3.5, -1.4, 0.5, 1, }"));
        assert!(t.contains("-- front"));
        assert_eq!(t.lines().count(), SRC.lines().count());
        assert!(!t.contains("alignment"));
    }

    #[test]
    fn seat_numbers_follow() {
        let m = parse(SRC);
        let mut p = Places::read(&m);
        p.seats.items.remove(1);
        for x in [0.0, 1.0] {
            let mut s = p.seats.items[1].now.clone();
            s.place = shifted(&s.place, [-1.0 - x, 0.0, 0.0]);
            p.seats.items.push(Item { from: None, now: s });
        }
        let w = p.write(&m).unwrap();
        // Counted from 0: seat 1 went, 2 became 1, and 2 and 3 are new. That it
        // counts from 0 is only a guess here.
        assert!(w.text.contains("seats = { 1, 2, 3, }"), "{}", w.text);
        assert_eq!(w.notes.len(), 1);
        let again = Places::read(&parse(&w.text));
        assert_eq!(again.seats.items.len(), 4);
        assert_eq!(again.seats.items[3].now.at()[0], 0.0);
    }

    #[test]
    fn lists_that_arent_there_are_made() {
        let src = "function data() return { version = 2, lods = { }, metadata = { transportVehicle = { carrier = \"ROAD\" } } } end";
        let m = parse(src);
        let mut p = Places::read(&m);
        assert_eq!(p.licence, "BUS");
        p.seats.items.push(Item {
            from: None,
            now: Seat::default(),
        });
        p.labels.items.push(Item {
            from: None,
            now: Label::default(),
        });
        p.entrances.items.push(Item {
            from: None,
            now: Entrance::straight(2.0, 1.0, 0.3, 0.4),
        });
        let t = p.write(&m).unwrap().text;
        assert!(t.contains("drivingLicense = \"BUS\""), "{t}");
        assert!(t.contains("path = { { 2, 3, 0.3, }, { 2, 0, 0.4, }, }"));
        let mut p = Places::read(&parse(&t));
        p.seats.items.clear();
        p.labels.items.clear();
        p.entrances.items.clear();
        let t = p.write(&parse(&t)).unwrap().text;
        assert!(!Places::read(&parse(&t)).is_changed());
        assert_eq!(Places::read(&parse(&t)).seats.items.len(), 0);
    }

    #[test]
    fn replacing_the_last_of_a_list_without_a_comma() {
        let src = "return { version = 2, metadata = { labelList = { labels = { { type = \"NAME\", size = { 1, 1 } } } } } }";
        let m = parse(src);
        let mut p = Places::read(&m);
        p.labels.items = vec![Item {
            from: None,
            now: Label::default(),
        }];
        let t = p.write(&m).unwrap().text;
        assert_eq!(
            Places::read(&parse(&t)).labels.items[0].now.kind,
            "LINE_NAME"
        );
    }

    #[test]
    fn computed_entries_stay() {
        let src = SRC.replace("{ animation = \"sitting\", group = \"body\", transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1,", "{ animation = \"sitting\", group = \"body\", transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1 + 1,");
        let m = parse(&src);
        let mut p = Places::read(&m);
        assert_eq!((p.seats.items.len(), p.seats.unread()), (2, 1));
        p.seats.items.remove(1);
        let t = p.write(&m).unwrap().text;
        assert!(t.contains("1 + 1"));
        let s = src.replace("labels = {", "labels = make() or {");
        assert!(Places::read(&parse(&s)).labels.closed.is_some());
    }

    #[test]
    fn labels_lie_flat_and_mirror() {
        let mut l = Label::default();
        // On the right side of the vehicle, seen from there, the front is right.
        l.lay([4.0, -1.4, 2.0], [0.0, -1.0, 0.0]);
        assert_eq!(column(&l.place, 0), [1.0, 0.0, 0.0]);
        assert_eq!(l.faces(), [0.0, -1.0, 0.0]);
        let m = l.mirrored(1);
        assert_eq!(column(&m.place, 0), [-1.0, 0.0, 0.0]);
        assert_eq!(m.faces(), [0.0, 1.0, 0.0]);
        let (a, b) = (l.middle(), m.middle());
        assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] + b[1]).abs() < 1e-9);
        let far = l.point([0.0, 1.0]);
        l.stretch([true, false], [4.5, -1.405, 1.8]);
        assert_eq!(l.point([0.0, 1.0]), far);
        assert!((l.point([1.0, 0.0])[0] - 4.5).abs() < 1e-3);
    }

    #[test]
    fn blocks_and_headings() {
        let b = Block {
            rows: 2,
            facing: Facing::EachOther,
            ..Default::default()
        };
        let s = b.seats([5.0, 0.0, 1.0]);
        assert_eq!(s.len(), 8);
        assert_eq!((s[0].1, s[4].1), (180.0, 0.0));
        let mut seat = Seat::default();
        seat.set_heading(180.0);
        assert_eq!(seat.place[..2], [-1.0, 0.0]);
        assert!((seat.mirrored(0).heading()).abs() < 1e-9);
    }

    #[test]
    fn two_leaves_make_one_doorway() {
        let leaf = |x: f64, y: f64| ([x, y - 0.05, 1.0], [x + 0.6, y + 0.05, 3.0]);
        let d = doorways(&[
            leaf(5.0, 1.4),
            leaf(5.62, 1.4),
            leaf(-4.0, 1.4),
            leaf(5.0, -1.4),
        ]);
        assert_eq!(d.len(), 3);
        assert_eq!((d[0].from, d[1].from, d[1].to), (-4.0, 5.0, 6.22));
        assert_eq!(d[2].side, -1.0);
    }
}
