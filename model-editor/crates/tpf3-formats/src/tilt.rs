//! Tilting trains: making a vehicle's body lean into curves.
//!
//! TPF3 has no "tilt" setting. Its own tilting trains do it with two things:
//!
//! - `metadata.transformatorConfig` names the script `tilting_train.trf` in place of
//!   `default_train.trf`. It does what the default one does and also plays an
//!   animation called `tilt`, by the speed and the bend of the track. The middle of
//!   the animation is upright, its two ends are the full lean to either side.
//! - The part that leans carries that animation, from the game's shared `tilt.ani`.
//!
//! So [`plan`] puts everything that should lean into two new nodes: a pivot at the
//! chosen height, which carries the animation, and a body below it that undoes the
//! pivot's offset, so nothing moves while the train is upright. Wheels, bogies and
//! nodes the game places on the track (`fakeBogies`) stay where they are.
//!
//! A pantograph has to stay on the overhead wire. The base and the arms of one that the
//! Pantographs tool has split go with the roof, and its head stays level (see
//! [`crate::rise::level`]). One that is still a single piece can only stay upright as a
//! whole: its node goes beside the leaning ones, however deep in the body it was, and
//! the roof moves under it.
//!
//! The game's `tilt.ani` leans about 8 degrees at most. For another angle, a copy
//! with its rotations scaled is written beside the model. It is always made from the
//! game's file, so that which end leans to which side never has to be guessed.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use crate::anim::{parse_ani, AnimSource, MatrixKeys};
use crate::lua::{quote, Edits, Node, Span, Table, Value};
use crate::mdl::{mat_mul, Mdl, NodeInfo, IDENTITY};
use crate::mdl_edit::{
    key_span, lod_node_tables, num, remove_entry, remove_field, set_field, world_of,
};
use crate::panto;
use crate::parts::{checked, edited, leaf, subtree, without_lod, Change};
use crate::rise::{self, level, script};
use crate::scene::{find_ref, invert, ModelLocation};
use crate::workspace::Workspace;

/// The animation the game's tilting script plays.
pub const ANIMATION: &str = "tilt";
/// The game's lean, shared by its tilting trains.
pub const GAME_ANI: &str = "::/vehicle/shared/ani/tilt.ani";
pub const TILTING_SCRIPT: &str = "::/vehicle/train/shared/tilting_train.trf";
const DEFAULT_SCRIPT: &str = "::/vehicle/train/shared/default_train.trf";
/// Where the name of a script other than the game's default is kept, to put back.
const SCRIPT_BEFORE: &str = "scriptBeforeTilt";
/// What the game's own faster tilting trains use for `curveSpeedScale`.
pub const FAST_CURVES: f64 = 1.25;
/// The game's own lean, for when its file can't be read.
pub const GAME_ANGLE: f64 = 8.0;

const PIVOT: &str = "tilt_pivot";
const BODY: &str = "tilt_body";

/// The lists in `metadata` whose entries sit on a node, and the key that names it.
pub(crate) const ATTACHED: [(&str, &str, &str); 6] = [
    ("seatProvider", "seats", "group"),
    ("transportVehicle", "seats", "group"),
    ("labelList", "labels", "childId"),
    ("lightSourceList", "lights", "meshId"),
    ("particleSystem", "emitters", "child"),
    ("cameraConfig", "positions", "group"),
];

fn metadata<'a>(mdl: &'a Mdl, block: &str) -> Option<&'a Table> {
    mdl.table().get_table("metadata")?.get_table(block)
}

/// Why this model can't be made to tilt, if it can't.
pub fn unsuitable(mdl: &Mdl) -> Option<String> {
    let carrier = metadata(mdl, "transportVehicle").and_then(|t| t.get_str("carrier"));
    match carrier {
        Some("RAIL") => None,
        None if metadata(mdl, "railVehicle").is_some() => None,
        Some(c) => Some(format!(
            "The game's tilting script is for trains, and this vehicle's carrier is {c}."
        )),
        None => Some("The game's tilting script is for trains, and this model isn't one.".into()),
    }
}

// ---- What a model does now ----

/// How a model leans now.
#[derive(Debug, Clone, PartialEq)]
pub enum Now {
    Upright,
    /// By nodes that [`plan`] made.
    Ours {
        /// Path of the `.ani` as written.
        ani: String,
        height: f64,
    },
    /// By an animation its author made: the parts that carry it.
    Authored(Vec<String>),
}

fn is_ours(nodes: &[NodeInfo], i: usize) -> bool {
    leaf(&nodes[i].node_path).starts_with(PIVOT)
        && nodes[i].animations.iter().any(|(e, _)| e == ANIMATION)
        && children(nodes, i).any(|k| leaf(&nodes[k].node_path).starts_with(BODY))
}

fn children(nodes: &[NodeInfo], i: usize) -> impl Iterator<Item = usize> + '_ {
    (0..nodes.len()).filter(move |k| nodes[*k].parent == Some(i))
}

pub fn now(mdl: &Mdl) -> Now {
    let mut authored = BTreeSet::new();
    let mut ours = None;
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        for (i, n) in nodes.iter().enumerate() {
            let Some((_, a)) = n.animations.iter().find(|(e, _)| e == ANIMATION) else {
                continue;
            };
            // A pantograph on our body, that plays along with it.
            if level::is_part(leaf(&n.node_path)) && on_our_body(&nodes, i) {
                continue;
            }
            if !is_ours(&nodes, i) {
                authored.insert(leaf(&n.node_path).to_string());
            } else if ours.is_none() {
                let ani = match a {
                    AnimSource::File { id, .. } => id.clone(),
                    _ => String::new(),
                };
                let height = world_of(mdl, lod, i)[14];
                ours = Some(Now::Ours { ani, height });
            }
        }
    }
    match ours {
        _ if !authored.is_empty() => Now::Authored(authored.into_iter().collect()),
        Some(o) => o,
        None => Now::Upright,
    }
}

/// `metadata.landVehicle.curveSpeedScale`, if set.
pub fn curve_speed(mdl: &Mdl) -> Option<f64> {
    metadata(mdl, "landVehicle")?.get_number("curveSpeedScale")
}

/// Whether the model has the block that [`curve_speed`] goes in.
pub fn takes_curve_speed(mdl: &Mdl) -> bool {
    metadata(mdl, "landVehicle").is_some()
}

fn script(mdl: &Mdl) -> Option<&str> {
    metadata(mdl, "transformatorConfig")?
        .get_table("transformator")?
        .get_str("name")
}

/// The file name at the end of a script's path.
fn file_name(s: &str) -> &str {
    s.rsplit(['/', ':']).next().unwrap_or(s)
}

/// The script to put in place of `mdl`'s, where `base` is the one wanted: one that
/// also moves the model's pantographs if it has any that move.
fn with_pantographs(
    ws: &Workspace,
    loc: &ModelLocation,
    mdl: &Mdl,
    base: &str,
) -> Result<(String, Vec<NewFile>), String> {
    let kept = match &loc.at {
        Some(at) => rise::keep_moving(ws, at, mdl, base)?,
        None => None,
    };
    Ok(match kept {
        None => (base.to_string(), Vec::new()),
        Some(s) => {
            let files = s.new_files(loc.file.parent().unwrap_or(Path::new("")))?;
            (s.name, files)
        }
    })
}

/// The model's script, if tilting would take its place and it isn't the game's
/// default for trains. A pantograph script that runs the tilting one can stay.
pub fn other_script<'a>(loc: &ModelLocation, mdl: &'a Mdl) -> Option<&'a str> {
    let s = script(mdl)?;
    let name = file_name(s);
    if ["default_train.trf", "tilting_train.trf"].contains(&name) {
        return None;
    }
    if script::is_ours(name) {
        let beside = loc.file.with_file_name(format!("{name}.lua"));
        let runs = std::fs::read_to_string(beside).unwrap_or_default();
        if name.contains("tilting") || runs.contains("tilting_train.trf") {
            return None;
        }
    }
    Some(s)
}

// ---- What can lean ----

/// A part (with everything on it) that can lean or stay upright.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Its name. Parts of the same name lean together.
    pub name: String,
    /// How many parts of LOD 0 have it.
    pub count: usize,
    /// Whether it leans unless told otherwise.
    pub lean: bool,
}

/// Which nodes of one LOD can lean.
#[derive(Debug, Clone, Default, PartialEq)]
struct Layout {
    /// Nodes that hold parts that lean beside ones that don't.
    containers: Vec<usize>,
    /// Children of those: (node, leans unless told otherwise).
    free: Vec<(usize, bool)>,
    /// The pantographs among those, which are not chosen one by one.
    pantographs: Vec<usize>,
    /// Containers that draw something themselves, which can't lean.
    drawing: Vec<usize>,
}

fn strings(t: Option<&Table>) -> impl Iterator<Item = String> + '_ {
    t.into_iter()
        .flat_map(|t| t.array())
        .filter_map(|n| n.as_str().map(str::to_string))
}

/// Every `key` below `n`, at any depth.
fn deep<'a>(n: &'a Node, key: &str, out: &mut Vec<&'a Node>) {
    for e in n.as_table().into_iter().flat_map(|t| t.entries.iter()) {
        deep(&e.value, key, out);
    }
    if let Some(v) = n.as_table().and_then(|t| t.get(key)) {
        out.push(v);
    }
}

/// The wheels' nodes, and the nodes the game places on the track itself.
fn running_gear(mdl: &Mdl) -> (HashSet<String>, HashSet<String>) {
    let rail = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get("railVehicle"));
    let (mut axles, mut groups) = (Vec::new(), Vec::new());
    if let Some(r) = rail {
        deep(r, "axles", &mut axles);
        deep(r, "wheels", &mut axles);
        deep(r, "group", &mut groups);
    }
    (
        axles.iter().flat_map(|n| strings(n.as_table())).collect(),
        groups
            .iter()
            .filter_map(|n| n.as_str().map(str::to_string))
            .collect(),
    )
}

fn sounds_like_running_gear(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "bogie",
        "bogey",
        "boogie",
        "drehgestell",
        "axle",
        "wheel",
        "radsatz",
    ]
    .iter()
    .any(|w| n.contains(w))
}

fn layout(mdl: &Mdl, lod: usize) -> Layout {
    let nodes = mdl.nodes(lod);
    if nodes.is_empty() {
        return Layout::default();
    }
    let tables = lod_node_tables(mdl, lod);
    let (axles, placed) = running_gear(mdl);
    let name = |i: usize| leaf(&nodes[i].node_path);
    let axle: Vec<bool> = (0..nodes.len()).map(|i| axles.contains(name(i))).collect();
    let total = axle.iter().filter(|a| **a).count();
    let pantographs = pantographs_in(mdl, lod).0;
    let draws = |i: usize| {
        tables[i]
            .as_table()
            .is_some_and(|t| t.get("mesh").is_some() || t.get("skin").is_some())
    };
    let mut out = Layout::default();
    let mut todo = vec![0];
    while let Some(c) = todo.pop() {
        out.containers.push(c);
        if draws(c) {
            out.drawing.push(c);
        }
        for k in children(&nodes, c) {
            let all = subtree(&nodes, k);
            let wheels = all.iter().filter(|i| axle[**i]).count();
            let holds_placed = all.iter().any(|i| placed.contains(name(*i)));
            if wheels == 0 && !holds_placed {
                let skinned = all.iter().any(|i| {
                    tables[*i]
                        .as_table()
                        .is_some_and(|t| t.get("skin").is_some())
                });
                if pantographs.contains(&k) {
                    out.pantographs.push(k);
                }
                out.free
                    .push((k, !skinned && !sounds_like_running_gear(name(k))));
                continue;
            }
            let bogie = sounds_like_running_gear(name(k))
                || (wheels < total && children(&nodes, k).any(|i| axle[i]));
            if !axle[k] && !bogie && all.len() > 1 {
                todo.push(k);
            }
        }
    }
    out.containers.sort_unstable();
    out.free.sort_unstable();
    out
}

/// The pantographs of one LOD, wherever they hang, each by the node that holds all of
/// it. And the nodes that hold a split pantograph but aren't one: 0.5.44 left the arms
/// on the body when it cut a pantograph out of the body's mesh.
fn pantographs_in(mdl: &Mdl, lod: usize) -> (Vec<usize>, Vec<usize>) {
    let nodes = mdl.nodes(lod);
    let name = |i: usize| leaf(&nodes[i].node_path).to_lowercase();
    // The Pantographs tool writes down which part each of its moving ones is.
    let params = metadata(mdl, "transformatorConfig").and_then(|c| c.get_table("params"));
    let told: Vec<String> = (1..=script::MOST)
        .filter_map(|n| params?.get_str(&format!("pantograph{n}Node")))
        .map(without_lod)
        .collect();
    let told = |i: usize| told.contains(&without_lod(&name(i)));
    let looks_like_body = |i: usize| {
        let other = children(&nodes, i).any(|k| !name(k).starts_with("pantograph"));
        let n = name(i);
        other
            || ["body", "kasten", "shell", "hull", "roof"]
                .iter()
                .any(|w| n.contains(w))
    };
    let (rigs, bodies): (Vec<usize>, Vec<usize>) = rise::rigs(mdl, lod)
        .into_iter()
        .partition(|i| told(*i) || name(*i).contains("panto") || !looks_like_body(*i));
    let mut all: BTreeSet<usize> = (0..nodes.len()).filter(|i| told(*i)).collect();
    all.extend(rigs);
    let on_body = |i: usize| nodes[i].parent.is_some_and(|p| bodies.contains(&p));
    all.extend(
        panto::find_in(mdl, lod)
            .into_iter()
            .filter(|i| !on_body(*i)),
    );
    let under = |mut i: usize| {
        std::iter::from_fn(|| {
            i = nodes[i].parent?;
            Some(i)
        })
        .any(|p| all.contains(&p))
    };
    let tops = all.iter().copied().filter(|i| !under(*i)).collect();
    (tops, bodies)
}

/// Whether a pantograph is still partly in the body's mesh, so that it can't stay
/// level until the Pantographs tool has set it up again.
pub fn pantograph_in_body(mdl: &Mdl) -> bool {
    !pantographs_in(mdl, 0).1.is_empty()
}

/// The names of the model's pantographs, wherever they hang. They are kept out of
/// [`candidates`], as they lean or stay level all together.
pub fn pantographs(mdl: &Mdl) -> Vec<String> {
    let nodes = mdl.nodes(0);
    pantographs_in(mdl, 0)
        .0
        .into_iter()
        .map(|i| leaf(&nodes[i].node_path).to_string())
        .collect()
}

/// Whether any pantograph of the model as it is leans with the body.
pub fn pantographs_lean(mdl: &Mdl) -> bool {
    let nodes = mdl.nodes(0);
    pantographs_in(mdl, 0)
        .0
        .into_iter()
        .any(|p| on_our_body(&nodes, p) && !level::is_level(&nodes, p))
}

/// Whether `i` hangs on a body that leans by our nodes.
pub(crate) fn on_our_body(nodes: &[NodeInfo], i: usize) -> bool {
    pivot_above(nodes, i).is_some()
}

/// The nearest of our pivots that `i` hangs on.
fn pivot_above(nodes: &[NodeInfo], mut i: usize) -> Option<usize> {
    while let Some(p) = nodes[i].parent {
        if is_ours(nodes, p) {
            return Some(p);
        }
        i = p;
    }
    None
}

/// The parts of an upright model that can lean, in file order.
pub fn candidates(upright: &Mdl) -> Vec<Candidate> {
    let nodes = upright.nodes(0);
    let mut out: Vec<Candidate> = Vec::new();
    let l = layout(upright, 0);
    for (i, lean) in l.free {
        if l.pantographs.contains(&i) {
            continue;
        }
        let name = leaf(&nodes[i].node_path);
        match out.iter_mut().find(|c| c.name == name) {
            Some(c) => c.count += 1,
            None => out.push(Candidate {
                name: name.to_string(),
                count: 1,
                lean,
            }),
        }
    }
    out
}

/// What was chosen for parts by name; the rest go by [`Candidate::lean`].
pub type Choices = BTreeMap<String, bool>;

fn chosen(choices: &Choices, name: &str) -> Option<bool> {
    if let Some(v) = choices.get(name) {
        return Some(*v);
    }
    // The same part in another LOD.
    let want = without_lod(name);
    let mut same = choices
        .iter()
        .filter(|(k, _)| !k.starts_with('#') && without_lod(k) == want);
    same.next().map(|(_, v)| *v)
}

/// The numbers of the pantographs whose heads alone stay level.
type Heads = BTreeSet<usize>;

fn head_stays(nodes: &[NodeInfo], pantograph: usize, heads: &Heads) -> bool {
    level::number_of(nodes, pantograph).is_some_and(|n| heads.contains(&n))
}

/// The nodes of `lod` that lean, each with everything on it.
fn leaning_tops(upright: &Mdl, lod: usize, s: &Settings, heads: &Heads) -> Vec<usize> {
    let nodes = upright.nodes(lod);
    let l = layout(upright, lod);
    l.free
        .into_iter()
        .filter(|(i, lean)| {
            if l.pantographs.contains(i) {
                return !s.level_pantographs || head_stays(&nodes, *i, heads);
            }
            let name = leaf(&nodes[*i].node_path);
            let told = chosen(&s.choices, name).filter(|_| lod == 0 || !name.starts_with('#'));
            told.unwrap_or(*lean)
        })
        .map(|(i, _)| i)
        .collect()
}

/// Every node of `lod` that leans, where `heads` are the pantographs whose heads alone
/// stay level.
pub fn leaning(upright: &Mdl, lod: usize, s: &Settings, heads: &Heads) -> Vec<bool> {
    let nodes = upright.nodes(lod);
    let mut out = vec![false; nodes.len()];
    for t in leaning_tops(upright, lod, s, heads) {
        for i in subtree(&nodes, t) {
            out[i] = true;
        }
    }
    if s.level_pantographs {
        for (p, _) in to_lift(upright, lod, heads).0 {
            for i in subtree(&nodes, p) {
                out[i] = false;
            }
        }
    }
    out
}

/// How the 3D view draws a leaning model.
pub struct Preview<'a> {
    /// The model without our tilt, and which node of the shown one each node was.
    pub upright: &'a Upright,
    pub shown: &'a Mdl,
    pub settings: &'a Settings,
    /// The pantographs of the upright model whose heads can stay level.
    pub pantographs: &'a [level::Pantograph],
    /// The furthest lean, and the one to show, in degrees.
    pub furthest: f64,
    pub degrees: f64,
}

impl Preview<'_> {
    /// Per node of the shown model's `lod`: where it goes from rest.
    pub fn nodes(&self, lod: usize) -> Vec<[f64; 16]> {
        let nodes = self.shown.nodes(lod);
        let mut out = vec![IDENTITY; nodes.len()];
        let was = self.upright.was.get(lod).map_or(&[][..], Vec::as_slice);
        let s = self.settings;
        let heads: Heads = if s.level_pantographs {
            self.pantographs.iter().map(|p| p.number).collect()
        } else {
            Heads::new()
        };
        let up = &self.upright.mdl;
        let lean = lean_matrix(s.height, self.degrees);
        let on = leaning(up, lod, s, &heads);
        for (i, k) in was.iter().enumerate() {
            if on.get(i) == Some(&true) && *k < out.len() {
                out[*k] = lean;
            }
        }
        if !heads.is_empty() {
            let (h, max, now) = (s.height, self.furthest, self.degrees);
            for (i, m) in level::posed(up, lod, self.pantographs, h, max, now) {
                if let Some(k) = was.get(i).filter(|_| on[i]) {
                    out[*k] = m;
                }
            }
        }
        // A levelled head's shape is on a node of its own in the shown model.
        for (i, n) in nodes.iter().enumerate() {
            if let (Some(_), Some(head)) = (level::number(leaf(&n.node_path)), n.parent) {
                out[i] = out[head];
            }
        }
        out
    }
}

// ---- The lean itself ----

/// The model-space matrix that leans the body by `degrees` about a line along the
/// vehicle at `height`. Positive leans to the right, seen in the direction of travel.
pub fn lean_matrix(height: f64, degrees: f64) -> [f64; 16] {
    let (s, c) = degrees.to_radians().sin_cos();
    let mut m = IDENTITY;
    (m[5], m[6], m[9], m[10]) = (c, s, -s, c);
    (m[13], m[14]) = (s * height, height - c * height);
    m
}

/// A matrix's turn about the X axis, in degrees.
pub(crate) fn turn(m: &[f64; 16]) -> f64 {
    m[6].atan2(m[10]).to_degrees()
}

/// The furthest an animation leans, in degrees.
pub fn furthest(keys: &MatrixKeys) -> f64 {
    keys.iter().map(|(_, m)| turn(m).abs()).fold(0.0, f64::max)
}

/// The keys of an `.ani` the model at `loc` names, if it can be found and read.
pub fn read_ani(ws: &Workspace, loc: &ModelLocation, written: &str) -> Option<MatrixKeys> {
    let f = find_ref(ws, &loc.file, loc.at.as_ref(), written).ok()?;
    parse_ani(&std::fs::read_to_string(f).ok()?).ok()
}

/// An `.ani` that leans like the game's, but by `angle` degrees at most.
fn scaled_ani(game: &MatrixKeys, angle: f64) -> String {
    let k = angle / furthest(game);
    let times: Vec<String> = game.iter().map(|(t, _)| num(*t)).collect();
    let rows: Vec<String> = game
        .iter()
        .map(|(_, m)| {
            let (s, c) = (turn(m) * k).to_radians().sin_cos();
            // Nine decimals: `num` rounds to six, too coarse for a rotation.
            let n = |v: f64| match format!("{v:.9}")
                .trim_end_matches('0')
                .trim_end_matches('.')
            {
                "-0" => "0".to_string(),
                s => s.to_string(),
            };
            format!(
                "\t\t{{ 1, 0, 0, 0, 0, {}, {}, 0, 0, {}, {}, 0, 0, 0, 0, 1 }},\n",
                n(c),
                n(s),
                n(-s),
                n(c)
            )
        })
        .collect();
    format!(
        "function data()\nreturn {{\n\ttimes = {{ {} }},\n\ttransfs = {{\n{}\t}},\n}}\nend\n",
        times.join(", "),
        rows.concat()
    )
}

// ---- Pantographs ----

/// The pantographs that hang on a part that leans or may lean: each with the node to
/// hang it on instead, which stays upright. And those that can't be moved there, as a
/// part they hang on has an animation of its own.
fn to_lift(mdl: &Mdl, lod: usize, heads: &Heads) -> (Vec<(usize, usize)>, Vec<usize>) {
    let nodes = mdl.nodes(lod);
    let l = layout(mdl, lod);
    let (mut lift, mut stuck) = (Vec::new(), Vec::new());
    for p in pantographs_in(mdl, lod).0 {
        if head_stays(&nodes, p, heads) {
            continue;
        }
        // In a model that leans, the parts below the pivot; else the top part it is on.
        let pivot = pivot_above(&nodes, p);
        let mut i = p;
        let mut animated = false;
        let target = loop {
            let Some(up) = nodes[i].parent else {
                break None;
            };
            if pivot == Some(up) || (pivot.is_none() && l.containers.contains(&up)) {
                break if pivot.is_some() {
                    nodes[up].parent
                } else {
                    Some(up)
                };
            }
            animated |= !nodes[up].animations.is_empty();
            i = up;
        };
        match target {
            // Beside the parts that lean already, or on a bogie.
            Some(_) if i == p && pivot.is_none() => {}
            Some(_) if pivot.is_none() && !l.free.iter().any(|(f, _)| *f == i) => {}
            Some(_) if animated => stuck.push(p),
            Some(t) => lift.push((p, t)),
            None => {}
        }
    }
    (lift, stuck)
}

/// Hang the pantographs on nodes that don't lean, where they are in the model now.
/// `None` if there is nothing to move.
fn lifted(mdl: &Mdl, heads: &Heads, notes: &mut Vec<String>) -> Result<Option<Mdl>, String> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let mut numbers: BTreeMap<usize, usize> = BTreeMap::new();
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let (lift, stuck) = to_lift(mdl, lod, heads);
        if lod == 0 {
            for p in stuck {
                notes.push(format!(
                    "\"{}\" hangs on a part with an animation of its own, so it leans with the body.",
                    leaf(&nodes[p].node_path)
                ));
            }
        }
        if lift.is_empty() {
            continue;
        }
        let tables = lod_node_tables(mdl, lod);
        for (p, target) in &lift {
            let back = invert(&world_of(mdl, lod, *target)).ok_or_else(|| {
                format!(
                    "\"{}\" is squashed flat, so nothing can hang on it",
                    leaf(&nodes[*target].node_path)
                )
            })?;
            let span = tables[*p].span;
            let mut own = Edits::new();
            let place = mat_mul(&back, &world_of(mdl, lod, *p));
            set_field(&mut own, src, tables[*p], "transf", &matrix(&place));
            let text = edited(src, span, &own)?;
            remove_entry(&mut e, src, span.start, span.end);
            let list = tables[*target]
                .as_table()
                .and_then(|t| t.get("children"))
                .filter(|c| c.as_table().is_some())
                .ok_or("the model lists its parts in a script, which the editor can't change")?;
            crate::mdl_edit::insert_entry(&mut e, src, list, &text);
        }
        if lod == 0 {
            let mut order = Vec::new();
            let mut todo = vec![0];
            while let Some(i) = todo.pop() {
                order.push(i);
                let mut kids: Vec<usize> = children(&nodes, i)
                    .filter(|k| !lift.iter().any(|(p, _)| p == k))
                    .collect();
                kids.extend(lift.iter().filter(|(_, t)| *t == i).map(|(p, _)| *p));
                todo.extend(kids.into_iter().rev());
            }
            numbers.extend(order.into_iter().enumerate().map(|(new, old)| (old, new)));
        }
    }
    if e.is_empty() {
        return Ok(None);
    }
    reattach(mdl, &mut e, &|_| None, &|i| numbers.get(&i).copied());
    let text = checked(e, src)?;
    Mdl::parse(text).map(Some).map_err(|e| e.to_string())
}

/// For a tool that has put a pantograph on the model: the model's text with its
/// pantographs kept on the wire, if it leans by our nodes and they lean with it.
/// `new` is the one it has put there, if that is split.
pub fn keep_on_wire(
    ws: &Workspace,
    loc: &ModelLocation,
    mdl: &Mdl,
    new: Option<level::Pantograph>,
    change: &mut Change,
) -> Result<Option<String>, String> {
    let Now::Ours { ani, height } = now(mdl) else {
        return Ok(None);
    };
    if !pantographs_lean(mdl) {
        return Ok(None);
    }
    let keys = read_ani(ws, loc, &ani).filter(|k| furthest(k) > 0.1);
    let mut found = found(ws, loc, mdl, keys.is_some());
    if let Some(new) = new.filter(|_| keys.is_some()) {
        found.retain(|p| p.number != new.number);
        found.push(new);
    }
    let heads = found.iter().map(|p| p.number).collect();
    let up = lifted(mdl, &heads, &mut change.notes)?;
    let m = up.as_ref().unwrap_or(mdl);
    match keys {
        Some(k) if !found.is_empty() => {
            level::fit(ws, loc, m, &found, (height, &k), change).map(Some)
        }
        _ => Ok(up.map(|m| m.file.src)),
    }
}

/// The pantographs whose heads alone can stay level. It takes the animation that
/// leans the body (`known`) to turn them against it.
fn found(ws: &Workspace, loc: &ModelLocation, mdl: &Mdl, known: bool) -> Vec<level::Pantograph> {
    if !known {
        return Vec::new();
    }
    level::find(ws, loc, mdl)
}

// ---- Adding ----

/// How a model should lean.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub choices: Choices,
    /// Furthest lean, in degrees. `None` uses the game's own animation.
    pub angle: Option<f64>,
    /// Height above the rail that the body turns about, in metres.
    pub height: f64,
    /// Keep the pantographs on the wire while the body leans: their heads level if they
    /// are split into parts, or else all of them upright.
    pub level_pantographs: bool,
    /// `curveSpeedScale`; `None` leaves it out of the file.
    pub curve_speed: Option<f64>,
}

/// A node of the new model, by what it was in the old one.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Old(usize),
    Pivot,
    /// The leaning body in this container.
    Body(usize),
}

fn matrix(m: &[f64; 16]) -> String {
    let v: Vec<String> = m.iter().map(|x| num(*x)).collect();
    format!("{{ {}, }}", v.join(", "))
}

/// Writes one LOD's nodes with the leaning ones moved into new nodes.
struct Wrap<'a> {
    mdl: &'a Mdl,
    lod: usize,
    nodes: Vec<NodeInfo>,
    tables: Vec<&'a Node>,
    containers: Vec<usize>,
    tops: HashSet<usize>,
    /// Names of the new nodes per container.
    names: BTreeMap<usize, (String, String)>,
    height: f64,
    ani: &'a str,
}

impl Wrap<'_> {
    fn node(&self, i: usize, order: &mut Vec<Slot>) -> Result<String, String> {
        let src = &self.mdl.file.src;
        let span = self.tables[i].span;
        if !self.containers.contains(&i) {
            order.extend(subtree(&self.nodes, i).into_iter().map(Slot::Old));
            return Ok(src[span.start..span.end].to_string());
        }
        order.push(Slot::Old(i));
        let kids: Vec<usize> = children(&self.nodes, i).collect();
        let mut e = Edits::new();
        let Some((pivot, body)) = self.names.get(&i) else {
            for k in kids {
                e.replace(self.tables[k].span, self.node(k, order)?);
            }
            return edited(src, span, &e);
        };
        let up = world_of(self.mdl, self.lod, i);
        let down = invert(&up).ok_or_else(|| {
            format!(
                "\"{}\" is squashed flat, so nothing on it can lean",
                leaf(&self.nodes[i].node_path)
            )
        })?;
        let shift = |z: f64| {
            let mut m = IDENTITY;
            m[14] = z;
            m
        };
        let open = format!(
            "{{\n\tname = {}, transf = {},\n\tanimations = {{ {ANIMATION} = {{ params = {{ id = {}, }}, type = \"FILE_REF\", }}, }},\n\tchildren = {{ {{ name = {}, transf = {}, children = {{\n",
            quote(pivot),
            matrix(&mat_mul(&down, &shift(self.height))),
            quote(self.ani),
            quote(body),
            matrix(&mat_mul(&shift(-self.height), &up)),
        );
        let close = "\n} }, },\n},";
        let first = kids.iter().position(|k| self.tops.contains(k));
        let last = kids.iter().rposition(|k| self.tops.contains(k));
        let (Some(first), Some(last)) = (first, last) else {
            // Nothing leans here, but what is attached to the body needs it.
            for k in &kids {
                e.replace(self.tables[*k].span, self.node(*k, order)?);
            }
            order.extend([Slot::Pivot, Slot::Body(i)]);
            let entry = format!("{open}{}", close.trim_end_matches(','));
            match self.tables[i].as_table().and_then(|t| t.get("children")) {
                Some(c) => crate::mdl_edit::insert_entry(&mut e, src, c, &entry),
                None => set_field(
                    &mut e,
                    src,
                    self.tables[i],
                    "children",
                    &format!("{{ {entry} }}"),
                ),
            }
            return edited(src, span, &e);
        };
        // The new nodes go around the run of leaning parts as it stands in the file,
        // so comments and indentation stay. What doesn't lean moves out behind it.
        for k in &kids[..first] {
            e.replace(self.tables[*k].span, self.node(*k, order)?);
        }
        order.extend([Slot::Pivot, Slot::Body(i)]);
        let mut out = String::new();
        let mut later = Vec::new();
        for k in &kids[first..=last] {
            let s = self.tables[*k].span;
            if self.tops.contains(k) {
                self.node(*k, order)?;
            } else {
                out += &format!("\n{},", self.node(*k, &mut later)?);
                remove_entry(&mut e, src, s.start, s.end);
            }
        }
        order.extend(later);
        for k in &kids[last + 1..] {
            e.replace(self.tables[*k].span, self.node(*k, order)?);
        }
        let start = self.tables[kids[first]].span.start;
        let end = self.tables[kids[last]].span.end;
        // Written over the parts' first and last brace, as an edit can't share its
        // place with another.
        let head = src[start..].chars().next().map_or(0, char::len_utf8);
        e.replace(
            Span {
                start,
                end: start + head,
            },
            format!("{open}{}", &src[start..start + head]),
        );
        // The comma that followed the last part, if any, now follows the new nodes.
        let tail = if out.is_empty() {
            close.trim_end_matches(',').to_string()
        } else {
            format!("{close}{}", out.trim_end_matches(','))
        };
        e.replace(
            Span {
                start: end - 1,
                end,
            },
            format!("{}{tail}", &src[end - 1..end]),
        );
        edited(src, span, &e)
    }
}

/// Point what sits on nodes (seats, lights, labels, …) at their new names or numbers.
fn reattach(
    mdl: &Mdl,
    e: &mut Edits,
    name: &dyn Fn(&str) -> Option<String>,
    number: &dyn Fn(usize) -> Option<usize>,
) {
    for (block, list, key) in ATTACHED {
        let Some(l) = metadata(mdl, block).and_then(|b| b.get_table(list)) else {
            continue;
        };
        for v in l
            .array()
            .filter_map(Node::as_table)
            .filter_map(|t| t.get(key))
        {
            if let Some(s) = v.as_str() {
                if let Some(n) = name(s).filter(|n| n != s) {
                    e.replace(v.span, quote(&n));
                }
            } else if let Some(i) = v.as_number().filter(|n| *n >= 0.0) {
                if let Some(n) = number(i as usize).filter(|n| *n != i as usize) {
                    e.replace(v.span, n.to_string());
                }
            }
        }
    }
}

/// The same for a tool that only adds or takes out nodes of LOD 0.
pub(crate) fn renumber(mdl: &Mdl, e: &mut Edits, number: &dyn Fn(usize) -> Option<usize>) {
    reattach(mdl, e, &|_| None, number);
}

/// The script and curve speed of a model that leans.
fn metadata_edits(
    ws: &Workspace,
    loc: &ModelLocation,
    mdl: &Mdl,
    s: &Settings,
    change: &mut Change,
) -> Result<Edits, String> {
    let notes = &mut change.notes;
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let meta = mdl
        .table()
        .get("metadata")
        .filter(|m| m.as_table().is_some())
        .ok_or("this model has no metadata, so it isn't a vehicle")?;
    let old = other_script(loc, mdl);
    let mut lost = old.map(|old| {
        format!(
            "The game's tilting script took the place of {}, so whatever only that one animated stands still.",
            file_name(old)
        )
    });
    // The one to put back when the tilt is taken out.
    let mut before = old.map(str::to_string);
    let mut new = TILTING_SCRIPT.to_string();
    if let Some(old) = old.filter(|o| script::is_ours(o)) {
        let runs = loc.file.parent().and_then(|d| script::runs(d, old));
        match with_pantographs(ws, loc, mdl, TILTING_SCRIPT) {
            Ok((name, files)) if name != TILTING_SCRIPT => {
                new = name;
                change.files.extend(files);
                lost = None;
                // The pantographs are added to it again then.
                before = runs.or(before);
            }
            Ok(_) => {
                lost = Some("The tilting script took the place of the one that moves the pantographs. Set the pantographs up again for them to move.".into());
            }
            Err(why) => {
                lost = Some(format!("The tilting script took the place of the one that moves the pantographs, so they stand still: {why}."));
            }
        }
        before = before.filter(|b| file_name(b) != "default_train.trf");
    }
    let fresh = format!("{{ name = {}, }}", quote(&new));
    match meta
        .as_table()
        .and_then(|t| t.get("transformatorConfig"))
        .filter(|c| c.as_table().is_some())
    {
        None => set_field(
            &mut e,
            src,
            meta,
            "transformatorConfig",
            &format!("{{ skipFromLod = 2, transformator = {fresh}, }}"),
        ),
        Some(c) => {
            let t = c.as_table().expect("checked above");
            match t.get("transformator").filter(|n| n.as_table().is_some()) {
                // One that runs the tilting script itself stays.
                Some(_) if old.is_none() && script(mdl).is_some_and(script::is_ours) => {}
                Some(n) => set_field(&mut e, src, n, "name", &quote(&new)),
                None => set_field(&mut e, src, c, "transformator", &fresh),
            }
            notes.extend(lost);
            if let Some(old) = &before {
                match t.get("params").filter(|n| n.as_table().is_some()) {
                    Some(p) => set_field(&mut e, src, p, SCRIPT_BEFORE, &quote(old)),
                    None => set_field(
                        &mut e,
                        src,
                        c,
                        "params",
                        &format!("{{ {SCRIPT_BEFORE} = {}, }}", quote(old)),
                    ),
                }
            }
            if t.get_number("skipFromLod") == Some(0.0) {
                notes.push("skipFromLod is 0 in this model, which switches its script off at every distance. Set it to 1 or more in Model details for it to lean.".into());
            }
        }
    }
    let land = meta
        .as_table()
        .and_then(|t| t.get("landVehicle"))
        .filter(|l| l.as_table().is_some());
    if let Some(l) = land {
        match s.curve_speed {
            Some(v) => set_field(&mut e, src, l, "curveSpeedScale", &num(v)),
            None => remove_field(&mut e, src, l, "curveSpeedScale"),
        }
    }
    Ok(e)
}

/// A file to write, with its contents.
type NewFile = (PathBuf, Vec<u8>);

/// The `.ani` to use: the path to write in the model, and the file if it's a new one.
fn animation_for(
    ws: &Workspace,
    loc: &ModelLocation,
    angle: Option<f64>,
) -> Result<(String, Option<NewFile>), String> {
    let Some(angle) = angle else {
        return Ok((GAME_ANI.to_string(), None));
    };
    let game = read_ani(ws, loc, GAME_ANI)
        .filter(|k| furthest(k) > 0.1)
        .ok_or("the game's own tilt.ani can't be read, and other angles are made from it. Check the game folder in Settings, or use the game's angle")?;
    let text = scaled_ani(&game, angle);
    let dir = loc.file.parent().ok_or("the model isn't in a folder")?;
    let base = format!("tilt_{}", num((angle * 10.0).round() / 10.0));
    for i in 1.. {
        let name = match i {
            1 => format!("ani/{base}.ani"),
            i => format!("ani/{base}_{i}.ani"),
        };
        let file = dir.join(&name);
        if !file.exists() {
            return Ok((name, Some((file, text.into_bytes()))));
        }
        if std::fs::read_to_string(&file).is_ok_and(|t| t == text) {
            return Ok((name, None));
        }
    }
    unreachable!("there is always a free number")
}

/// Make the model lean, or change how it does.
pub fn plan(
    ws: &Workspace,
    loc: &ModelLocation,
    mdl: &Mdl,
    s: &Settings,
) -> Result<Change, String> {
    if let Some(why) = unsuitable(mdl) {
        return Err(why);
    }
    let was = now(mdl);
    if let Now::Authored(n) = &was {
        return Err(format!(
            "this model already leans by an animation of its own, on {}",
            n.join(", ")
        ));
    }
    let (ani, file) = animation_for(ws, loc, s.angle)?;
    let keys = match &file {
        Some((_, text)) => parse_ani(&String::from_utf8_lossy(text)).ok(),
        None => read_ani(ws, loc, &ani),
    }
    .filter(|k| furthest(k) > 0.1);
    let mut change = Change {
        files: file.into_iter().collect(),
        ..Default::default()
    };
    let mut up = upright(mdl)?.mdl;
    let mut heads = Heads::new();
    let mut split = Vec::new();
    if s.level_pantographs {
        split = found(ws, loc, &up, keys.is_some());
        heads = split.iter().map(|p| p.number).collect();
        if let Some(m) = lifted(&up, &heads, &mut change.notes)? {
            up = m;
        }
    }
    let src = &up.file.src;
    let mut e = Edits::new();
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    let mut order0 = Vec::new();
    let mut taken: BTreeSet<String> = (0..up.lods().len())
        .flat_map(|l| up.nodes(l))
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let mut given: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut leans = 0;
    for lod in 0..up.lods().len() {
        let nodes = up.nodes(lod);
        if nodes.is_empty() {
            continue;
        }
        let l = layout(&up, lod);
        let tops: HashSet<usize> = leaning_tops(&up, lod, s, &heads).into_iter().collect();
        if lod == 0 {
            leans = tops.len();
            for d in &l.drawing {
                change.notes.push(format!(
                    "\"{}\" draws something itself and also carries the wheels, so that part of it stays upright.",
                    leaf(&nodes[*d].node_path)
                ));
            }
        }
        let mut names = BTreeMap::new();
        let mut here = HashSet::new();
        for &c in &l.containers {
            // The first is the LOD's root, whose body is there in every LOD, so that
            // what is attached to it is found.
            if c != 0 && !children(&nodes, c).any(|k| tops.contains(&k)) {
                continue;
            }
            let name = leaf(&nodes[c].node_path).to_string();
            let mut key = if c == 0 {
                String::new()
            } else {
                without_lod(&name)
            };
            while !here.insert(key.clone()) {
                key += "_2";
            }
            let pair = given
                .entry(key.clone())
                .or_insert_with(|| {
                    let mut fresh = |base: &str| {
                        let base = if key.is_empty() {
                            base.to_string()
                        } else {
                            format!("{base}_{key}")
                        };
                        let n = (1..)
                            .map(|i| match i {
                                1 => base.clone(),
                                i => format!("{base}_{i}"),
                            })
                            .find(|n| !taken.contains(n))
                            .expect("there is always a free number");
                        taken.insert(n.clone());
                        n
                    };
                    (fresh(PIVOT), fresh(BODY))
                })
                .clone();
            if lod == 0 && !l.drawing.contains(&c) {
                if c == 0 {
                    renamed.insert(String::new(), pair.1.clone());
                }
                if !name.starts_with('#') {
                    renamed.insert(name, pair.1.clone());
                }
            }
            names.insert(c, pair);
        }
        let tables = lod_node_tables(&up, lod);
        let root = tables[0].span;
        let w = Wrap {
            mdl: &up,
            lod,
            nodes,
            tables,
            containers: l.containers,
            tops,
            names,
            height: s.height,
            ani: &ani,
        };
        let mut order = Vec::new();
        e.replace(root, w.node(0, &mut order)?);
        if lod == 0 {
            order0 = order;
        }
    }
    if leans == 0 {
        return Err("no part is ticked, so nothing would lean".into());
    }
    let drawing: HashSet<usize> = layout(&up, 0).drawing.into_iter().collect();
    let place = |s: Slot| order0.iter().position(|o| *o == s);
    reattach(&up, &mut e, &|n| renamed.get(n).cloned(), &|i| {
        let body = place(Slot::Body(i)).filter(|_| !drawing.contains(&i));
        body.or_else(|| place(Slot::Old(i)))
    });
    let text = checked(e, src)?;
    // The rest is read again, as the first edits moved it.
    let moved = Mdl::parse(text).map_err(|e| e.to_string())?;
    let e = metadata_edits(ws, loc, &moved, s, &mut change)?;
    change.text = checked(e, &moved.file.src)?;
    if let Some(keys) = keys.filter(|_| !heads.is_empty()) {
        let m = Mdl::parse(change.text.clone()).map_err(|e| e.to_string())?;
        change.text = level::fit(ws, loc, &m, &split, (s.height, &keys), &mut change)?;
    }
    let angle = s.angle.unwrap_or_else(|| {
        read_ani(ws, loc, GAME_ANI)
            .map(|k| furthest(&k))
            .unwrap_or(GAME_ANGLE)
    });
    let angle = num((angle * 10.0).round() / 10.0);
    change.what = match was {
        Now::Upright => format!("Added tilt: the body leans up to {angle}° in curves"),
        _ => format!("Changed the tilt: the body leans up to {angle}° in curves"),
    };
    Ok(change)
}

// ---- Taking it out ----

/// A model without the nodes [`plan`] makes.
pub struct Upright {
    pub mdl: Mdl,
    /// Per LOD: which node of the leaning model each node was.
    pub was: Vec<Vec<usize>>,
    /// The names of the parts that leaned.
    pub leaned: BTreeSet<String>,
}

/// Take our nodes out and put what was in them back in their place.
pub fn upright(mdl: &Mdl) -> Result<Upright, String> {
    let Some(plain) = level::undo(mdl)? else {
        return without_pivots(mdl);
    };
    let mut up = without_pivots(&plain.mdl)?;
    for (was, before) in up.was.iter_mut().zip(&plain.was) {
        for i in was {
            *i = before[*i];
        }
    }
    Ok(up)
}

fn without_pivots(mdl: &Mdl) -> Result<Upright, String> {
    fn node(
        src: &str,
        nodes: &[NodeInfo],
        tables: &[&Node],
        i: usize,
        order: &mut Vec<usize>,
        found: &mut Vec<(usize, usize, usize)>,
        leaned: &mut BTreeSet<String>,
    ) -> Result<String, String> {
        order.push(i);
        let mut e = Edits::new();
        for k in children(nodes, i) {
            let s = tables[k].span;
            if !is_ours(nodes, k) {
                e.replace(s, node(src, nodes, tables, k, order, found, leaned)?);
                continue;
            }
            let body = children(nodes, k)
                .find(|b| leaf(&nodes[*b].node_path).starts_with(BODY))
                .expect("checked by is_ours");
            found.push((i, k, body));
            // Someone may have hung more on either node by hand: it all comes out.
            let mut inside = String::new();
            for b in std::iter::once(body).chain(children(nodes, k).filter(|x| *x != body)) {
                if b != body {
                    inside += &node(src, nodes, tables, b, order, found, leaned)?;
                    inside += ",\n";
                    continue;
                }
                let Some(list) = tables[b].as_table().and_then(|t| t.get("children")) else {
                    continue;
                };
                let mut le = Edits::new();
                for g in children(nodes, b) {
                    leaned.insert(leaf(&nodes[g].node_path).to_string());
                    le.replace(
                        tables[g].span,
                        node(src, nodes, tables, g, order, found, leaned)?,
                    );
                }
                let text = edited(src, list.span, &le)?;
                let text = text
                    .strip_prefix('{')
                    .and_then(|t| t.strip_suffix('}'))
                    .unwrap_or("")
                    .trim_matches(['\n', '\r']);
                inside += text;
                let ends = list
                    .as_table()
                    .and_then(|t| t.entries.last())
                    .is_none_or(|l| {
                        crate::mdl_edit::after_separator(src, l.value.span.end).is_some()
                    });
                inside += if ends { "\n" } else { ",\n" };
            }
            // Our entry goes with its comma, and what was inside brings its own.
            let end = crate::mdl_edit::after_separator(src, s.end).unwrap_or(s.end);
            let inside = if children(nodes, body).next().is_none() {
                String::new()
            } else {
                inside.trim_end().to_string()
            };
            e.replace(
                Span {
                    start: s.start,
                    end,
                },
                inside,
            );
        }
        edited(src, tables[i].span, &e)
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let mut was = Vec::new();
    let mut leaned = BTreeSet::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut numbers: BTreeMap<usize, usize> = BTreeMap::new();
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let mut order = Vec::new();
        if nodes.is_empty() {
            was.push(order);
            continue;
        }
        let tables = lod_node_tables(mdl, lod);
        let mut found = Vec::new();
        let mut here = BTreeSet::new();
        let text = node(src, &nodes, &tables, 0, &mut order, &mut found, &mut here)?;
        if !found.is_empty() {
            e.replace(tables[0].span, text);
        }
        if lod == 0 {
            leaned = here;
            for (new, old) in order.iter().enumerate() {
                numbers.insert(*old, new);
            }
        }
        for (c, pivot, body) in found {
            let own = leaf(&nodes[c].node_path);
            let own = if own.starts_with('#') { "" } else { own };
            for k in [pivot, body] {
                names
                    .entry(leaf(&nodes[k].node_path).to_string())
                    .or_insert_with(|| own.to_string());
                if lod == 0 {
                    if let Some(n) = numbers.get(&c).copied() {
                        numbers.insert(k, n);
                    }
                }
            }
        }
        was.push(order);
    }
    if e.is_empty() {
        return Ok(Upright {
            mdl: mdl.clone(),
            was,
            leaned,
        });
    }
    reattach(mdl, &mut e, &|n| names.get(n).cloned(), &|i| {
        numbers.get(&i).copied()
    });
    let text = checked(e, src)?;
    Ok(Upright {
        mdl: Mdl::parse(text).map_err(|e| e.to_string())?,
        was,
        leaned,
    })
}

/// Make the model stay upright again: ours come out whole; an author's own keep
/// their nodes and lose the animation.
pub fn remove(ws: &Workspace, loc: &ModelLocation, mdl: &Mdl) -> Result<Change, String> {
    let mut change = Change {
        what: "Removed the tilt".into(),
        ..Default::default()
    };
    let up = upright(mdl)?.mdl;
    let src = &up.file.src;
    let mut e = Edits::new();
    for lod in 0..up.lods().len() {
        for t in lod_node_tables(&up, lod) {
            let Some(a) = t.as_table().and_then(|t| t.get("animations")) else {
                continue;
            };
            let Some(old) = a.as_table().and_then(|a| a.get(ANIMATION)) else {
                continue;
            };
            match key_span(src, old.span) {
                Some(k) => remove_entry(&mut e, src, k.start, old.span.end),
                None => return Err("its animation is written in a way this can't take out".into()),
            }
        }
    }
    let conf = up
        .table()
        .get_table("metadata")
        .and_then(|m| m.get("transformatorConfig"));
    let transf = conf
        .and_then(Node::as_table)
        .and_then(|c| c.get("transformator"));
    let now = script(&up).unwrap_or_default();
    let runs = loc.file.parent().and_then(|d| script::runs(d, now));
    let tilting = file_name(runs.as_deref().unwrap_or(now)) == "tilting_train.trf";
    if let Some(n) = transf.filter(|_| tilting) {
        let params = conf
            .and_then(Node::as_table)
            .and_then(|c| c.get("params"))
            .filter(|p| matches!(p.value, Value::Table(_)));
        let before = params
            .and_then(Node::as_table)
            .and_then(|p| p.get_str(SCRIPT_BEFORE));
        let before = before.unwrap_or(DEFAULT_SCRIPT);
        let back = if script::is_ours(before) {
            Ok((before.to_string(), Vec::new()))
        } else {
            with_pantographs(ws, loc, &up, before)
        };
        match back {
            Ok((name, files)) => {
                set_field(&mut e, src, n, "name", &quote(&name));
                change.files.extend(files);
                if let Some(p) = params {
                    remove_field(&mut e, src, p, SCRIPT_BEFORE);
                }
            }
            // The tilting script has nothing left to tilt, and moves the pantographs.
            Err(why) => change
                .notes
                .push(format!("The model still uses the tilting script: {why}.")),
        }
    }
    let land = up
        .table()
        .get_table("metadata")
        .and_then(|m| m.get("landVehicle"));
    if let (Some(l), Some(v)) = (land, curve_speed(&up)) {
        if v != 1.0 {
            set_field(&mut e, src, l, "curveSpeedScale", "1");
            change.notes.push(format!(
                "Its speed in curves went from {} back to 1.",
                num(v)
            ));
        }
    }
    change.text = checked(e, src)?;
    Ok(change)
}
