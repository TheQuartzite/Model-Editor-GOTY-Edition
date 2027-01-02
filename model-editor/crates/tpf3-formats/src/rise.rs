//! Making a pantograph fold and rise to the overhead wire.
//!
//! A pantograph modelled as one stiff shape is split at its joints ([`linkage`])
//! into new meshes beside the model, and either
//!
//! - moves in game: each part gets an `.ani` file, and the model a script
//!   ([`script`]) that plays it by the height of the wire, or
//! - is set, still stiff, to the height of the wire.
//!
//! A pantograph that has the `pantograph` animation already keeps its parts and only
//! gets the script. [`Survey`] reads the model, [`plan`] works everything out, and
//! nothing is written until the [`Change`] is committed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::anim::{parse_ani, AnimSource, Track};
use crate::archive;
use crate::lua::{quote, Edits, LuaFile, Node, Table};
use crate::mdl::{mat_mul, Mdl, NodeInfo, IDENTITY};
use crate::mdl_edit::{
    insert_entry, key_span, lod_node_tables, num, remove_entry, remove_field, set_bounding_box,
    set_field, world_of,
};
use crate::msh::{self, RawMesh, RawSubMesh};
use crate::panto;
use crate::panwell::{drawn, CutModel, DrawnPart, NodeMesh};
use crate::parts::{apply, geometry, leaf, loose_pieces, subtree, twin, Change, SourceModel};
use crate::path::Resolved;
use crate::scene::{find_ref, invert, ModelLocation};
use crate::workspace::Workspace;

pub mod level;
pub mod linkage;
pub mod script;
mod sparks;

pub use linkage::{guess, Bone, Kind, Linkage};

/// Height of the contact wire above the rails on the game's own track:
/// `catenaryBase` less `railBase` and `railHeight`, 6.457 - 0.37 - 0.17.
const WIRE: f64 = 5.917;
/// The head touches the wire from below: half its thickness lower. With the usual
/// wire that is 5.9 m, which is also `pantographMax` in the wiki's example.
const HALF_WIRE: f64 = 0.017;

/// Seconds from folded to fully up, unless another time is chosen.
pub const SECONDS: f64 = 1.5;
/// The same for those saved before it could be chosen.
const OLD_SECONDS: f64 = 4.0;
/// How many metres past the wire over the game's own track the arms may go on, for
/// tracks with a higher one.
const REACH: f64 = 0.6;
const FRAMES: usize = 32;

/// Where the head of a raised pantograph touches the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wire {
    /// Metres above the rails.
    pub contact: f64,
    /// Read from the game's own track rather than assumed.
    pub from_game: bool,
}

/// The height of the wire over the game's standard track.
pub fn wire(ws: &Workspace) -> Wire {
    const TRACK: &str = "infrastructure/track/standard/standard.street.lua";
    let read = || -> Option<f64> {
        let root = ws.base_content.as_ref()?;
        let text = std::fs::read(root.join(TRACK))
            .ok()
            .or_else(|| archive::read_entry(root, TRACK))?;
        let f = LuaFile::parse(String::from_utf8_lossy(&text).into_owned()).ok()?;
        let t = f.table();
        let base = t.get_table("catenary")?.get_number("catenaryBase")?;
        Some(base - t.get_number("railBase")? - t.get_number("railHeight")?)
    };
    let found = read().filter(|h| (3.0..9.0).contains(h));
    Wire {
        contact: round(found.unwrap_or(WIRE) - HALF_WIRE),
        from_game: found.is_some(),
    }
}

fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// When it is raised, under a wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum When {
    #[default]
    Always,
    Forward,
    Backward,
}

impl When {
    pub const ALL: [When; 3] = [When::Always, When::Forward, When::Backward];

    fn word(self) -> &'static str {
        match self {
            When::Always => "ALWAYS",
            When::Forward => "FORWARD",
            When::Backward => "BACKWARD",
        }
    }
}

/// How a pantograph of the model works as it is.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// One stiff shape, to be split at its joints.
    Stiff,
    /// Its parts have the `pantograph` animation: height of the head in the first and
    /// last frame, and how long it is in milliseconds.
    Animated { low: f64, high: f64, time: f64 },
    /// This tool split it already.
    Rigged,
}

/// What the tool did to a pantograph before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rig {
    /// Its number in the names of its parts and settings.
    pub number: usize,
    /// It moves in game; otherwise it was set to one height.
    pub moves: bool,
    pub when: When,
    pub low: f64,
    pub high: f64,
    /// Its joints are among its settings; 0.5.44 didn't write them, and left the
    /// shape at rest as it was modelled.
    pub complete: bool,
    /// Seconds from folded to fully up.
    pub seconds: f64,
    /// How readily it sparks. `None` if it was saved before there were any, and before
    /// it followed higher wires.
    pub sparks: Option<f64>,
    /// The model's script is the one written now.
    pub newest: bool,
}

impl Rig {
    /// Saving it again makes it work better in the game.
    pub fn is_old(&self) -> bool {
        self.moves && !self.newest
    }
}

/// One pantograph of the model.
#[derive(Debug, Clone)]
pub struct Found {
    /// Its top nodes, in LOD 0.
    pub nodes: Vec<usize>,
    /// Copies the vehicle swaps for it by direction; they go.
    pub spare: Vec<usize>,
    pub state: State,
    pub linkage: Option<Linkage>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// It is part of a larger mesh: only the loose pieces inside this box are it.
    pub area: Option<Area>,
    pub rig: Option<Rig>,
}

/// Lowest and highest corner of a box in the model.
pub type Area = ([f64; 3], [f64; 3]);

/// The model's pantographs, with every mesh of the model read.
#[derive(Debug, Clone)]
pub struct Survey {
    pub model: Arc<CutModel>,
    pub found: Vec<Found>,
    pub wire: Wire,
}

/// What to do with one.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub nodes: Vec<usize>,
    pub spare: Vec<usize>,
    pub area: Option<Area>,
    pub state: State,
    pub rig: Option<Rig>,
    pub linkage: Linkage,
    /// Loose pieces put on a part by hand, by the box each fills.
    pub fixed: Vec<(Area, Bone)>,
    /// Top of its head when it is down and when it is up.
    pub low: f64,
    pub high: f64,
    pub when: When,
    /// It moves in game; otherwise it is set to `high` for good.
    pub moves: bool,
    /// Seconds from folded to fully up, when the vehicle changes direction.
    pub seconds: f64,
    /// How readily it sparks on the wire: 0 is never, 1 is now and then.
    pub sparks: f64,
}

/// Events of the animations made here begin with this.
const EVENT: &str = "raise_pantograph_";

/// The number in the name of a part made here: `pantograph2_lower` is 2.
fn part_number(name: &str) -> Option<usize> {
    let (n, rest) = name.strip_prefix("pantograph")?.split_once('_')?;
    let bone = rest.split('_').next()?;
    Bone::MOVING
        .iter()
        .any(|b| b.name() == bone)
        .then(|| n.parse().ok())?
}

/// The top node of every pantograph this tool has split, in one LOD: it holds the
/// base, and the arms and the head are below it. What moves and what was only set to
/// a height are the same in this.
pub fn rigs(mdl: &Mdl, lod: usize) -> Vec<usize> {
    let nodes = mdl.nodes(lod);
    let tops: BTreeSet<usize> = nodes
        .iter()
        .filter(|n| part_number(leaf(&n.node_path)).is_some())
        .filter_map(|n| {
            // On a body that leans, the arms hang on a node to swing on.
            let p = n.parent?;
            if level::is_swing(leaf(&nodes[p].node_path)) {
                nodes[p].parent
            } else {
                Some(p)
            }
        })
        .collect();
    tops.into_iter().collect()
}

/// What was done before to the pantograph made of `below`, if anything.
fn rig_of(mdl: &Mdl, nodes: &[NodeInfo], below: &[usize]) -> Option<Rig> {
    let number = below
        .iter()
        .find_map(|i| part_number(leaf(&nodes[*i].node_path)))
        .or_else(|| {
            // One with its own animation only has settings.
            let names: Vec<&str> = below.iter().map(|i| leaf(&nodes[*i].node_path)).collect();
            let p = settings(mdl)?;
            (1..=script::MOST).find(|n| {
                p.get_str(&format!("pantograph{n}Event")) == Some(panto::ANIMATION)
                    && p.get_str(&format!("pantograph{n}Node"))
                        .is_none_or(|t| names.contains(&t))
            })
        })?;
    let get = |k: &str| settings(mdl)?.get(&format!("pantograph{number}{k}"));
    let n = |k: &str| get(k).and_then(Node::as_number).unwrap_or(0.0);
    let when = get("When").and_then(Node::as_str);
    Some(Rig {
        number,
        moves: get("Event").is_some(),
        when: When::ALL
            .into_iter()
            .find(|w| Some(w.word()) == when)
            .unwrap_or_default(),
        low: n("Low"),
        high: n("High"),
        complete: get("Joints").is_some(),
        seconds: get("Time")
            .and_then(Node::as_number)
            .map_or(OLD_SECONDS, |t| t / 1000.0),
        sparks: get("Sparks").and_then(Node::as_number),
        newest: script::is_newest(&script::current(mdl)),
    })
}

impl Survey {
    pub fn new(ws: &Workspace, file: &Path, at: &Resolved, mdl: &Mdl) -> Survey {
        let loc = crate::scene::ModelLocation::find(ws, file);
        let model = Arc::new(CutModel::load(ws, &loc, mdl));
        let src = SourceModel { file, at, mdl };
        let nodes = mdl.nodes(0);
        let found = panto::each(ws, &src)
            .into_iter()
            .map(|all| {
                let keep = panto::always_up(ws, &src, &all).unwrap_or_else(|| all.clone());
                let spare = all.iter().copied().filter(|i| !keep.contains(i)).collect();
                let below: Vec<usize> = keep.iter().flat_map(|i| subtree(&nodes, *i)).collect();
                let rig = rig_of(mdl, &nodes, &below);
                let split = below
                    .iter()
                    .any(|i| part_number(leaf(&nodes[*i].node_path)).is_some());
                let state = if split {
                    State::Rigged
                } else if below.iter().any(|i| panto::moves(&nodes[*i])) {
                    animated(ws, &src, &model, &below).unwrap_or(State::Stiff)
                } else {
                    State::Stiff
                };
                let g = geometry(ws, &src, 0, &keep, true);
                let tris: Vec<[[f64; 3]; 3]> = g
                    .triangles
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| t.map(|p| p.map(f64::from)))
                    .collect();
                let joints = rig.filter(|_| split).and_then(|r| {
                    let t = settings(mdl)?.get_str(&format!("pantograph{}Joints", r.number))?;
                    Linkage::from_text(t, r.high)
                });
                Found {
                    linkage: joints.or_else(|| guess(&tris)),
                    rig,
                    nodes: keep,
                    spare,
                    state,
                    lo: g.lo,
                    hi: g.hi,
                    area: None,
                }
            })
            .collect();
        Survey {
            model,
            found,
            wire: wire(ws),
        }
    }

    /// The pantograph at a spot that was clicked on `node` of LOD 0: the whole part if
    /// it is about the size of one, else the loose pieces round the spot. Returns its
    /// place in `found`, added there if it's new.
    pub fn at_spot(&mut self, mdl: &Mdl, node: usize, spot: [f64; 3]) -> Result<usize, String> {
        let nodes = mdl.nodes(0);
        let known = self
            .found
            .iter()
            .position(|f| f.nodes.iter().any(|i| subtree(&nodes, *i).contains(&node)));
        if let Some(i) = known {
            return Ok(i);
        }
        let m = self
            .model
            .lods
            .first()
            .and_then(|l| l.iter().find(|m| m.node == node))
            .ok_or("That part's mesh can't be read.")?;
        let (tris, ids) = pieces(m);
        let boxes = piece_boxes(&tris, &ids);
        let size = |b: &Area| [0, 1, 2].map(|k| b.1[k] - b.0[k]);
        let fits = |b: &Area| {
            let s = size(b);
            s[0] < 4.5 && s[1] < 2.8 && s[2] < 3.0
        };
        let whole = boxes
            .values()
            .copied()
            .reduce(joined)
            .ok_or("That part is empty.")?;
        let area = if fits(&whole) {
            None
        } else {
            let away = |b: &Area| {
                (0..3)
                    .map(|k| (b.0[k] - spot[k]).max(spot[k] - b.1[k]).max(0.0))
                    .fold(0.0, f64::max)
            };
            let small: Vec<Area> = boxes.values().copied().filter(|b| fits(b)).collect();
            let mut all = small
                .iter()
                .copied()
                .filter(|b| away(b) < 0.02)
                .min_by(|a, b| size(a)[0].total_cmp(&size(b)[0]))
                .ok_or("That is one piece with the body, which can't be told from it. Click an arm or the head of the pantograph.")?;
            // Whatever touches it and is no lower than the clicked piece's surroundings.
            let floor = spot[2] - 2.2;
            loop {
                let next = small
                    .iter()
                    .copied()
                    .filter(|b| b.0[2] > floor)
                    .fold(all, |a, b| {
                        let touch =
                            (0..3).all(|k| b.0[k] < a.1[k] + 0.03 && b.1[k] > a.0[k] - 0.03);
                        let j = joined(a, b);
                        if touch && fits(&j) {
                            j
                        } else {
                            a
                        }
                    });
                if next == all {
                    break;
                }
                all = next;
            }
            Some(all)
        };
        let inside: Vec<[V3; 3]> = tris
            .iter()
            .zip(&ids)
            .filter(|(_, i)| area.is_none_or(|a| holds(&a, &boxes[i])))
            .map(|(t, _)| *t)
            .collect();
        let (lo, hi) = area.unwrap_or(whole);
        if hi[2] - lo[2] < 0.25 {
            return Err(
                "That is too flat to be a pantograph. Click an arm of one that is modelled raised."
                    .into(),
            );
        }
        self.found.push(Found {
            nodes: vec![node],
            spare: Vec::new(),
            state: State::Stiff,
            linkage: guess(&inside),
            lo,
            hi,
            area,
            rig: None,
        });
        Ok(self.found.len() - 1)
    }

    /// Start from this for `found[which]`.
    pub fn suggest(&self, which: usize) -> Option<Spec> {
        let f = self.found.get(which)?;
        let l = f.linkage.or_else(|| {
            // What moves already needs no joints.
            matches!(f.state, State::Animated { .. }).then_some(Linkage {
                kind: Kind::OneArm,
                hinge: [0.0; 2],
                elbow: [0.0; 2],
                head: [(f.lo[0] + f.hi[0]) / 2.0, f.hi[2]],
                contact: f.hi[2],
                rods: [None; 2],
            })
        })?;
        let mut s = Spec {
            nodes: f.nodes.clone(),
            spare: f.spare.clone(),
            area: f.area,
            state: f.state.clone(),
            rig: f.rig,
            linkage: l,
            fixed: Vec::new(),
            low: l.contact,
            high: self.wire.contact,
            when: When::Always,
            moves: true,
            seconds: match f.state {
                State::Animated { time, .. } => time / 1000.0,
                _ => SECONDS,
            },
            sparks: 1.0,
        };
        s.fit(self.wire);
        if let Some(r) = f.rig {
            (s.moves, s.when) = (r.moves, r.when);
            if let Some(sparks) = r.sparks {
                (s.seconds, s.sparks) = (r.seconds, sparks);
            }
            if r.moves && r.complete && l.pose(r.low).is_some() && l.pose(r.high).is_some() {
                (s.low, s.high) = (r.low, r.high);
            }
        }
        Some(s)
    }

    /// The box round the loose piece of the pantograph at a spot on `node`, as LOD 0
    /// has it.
    pub fn piece_at(&self, node: usize, spot: V3) -> Option<Area> {
        let m = self.model.lods.first()?.iter().find(|m| m.node == node)?;
        let (tris, ids) = pieces(m);
        let boxes = piece_boxes(&tris, &ids);
        tris.iter()
            .zip(&ids)
            .map(|(t, i)| (distance(t, spot), i))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(d, _)| *d < 0.05)
            .map(|(_, i)| boxes[i])
    }

    /// Where a joint goes when this spot is clicked, seen from the side: the middle of
    /// the pin or tube there, or the spot itself.
    pub fn joint_at(&self, node: usize, spot: V3) -> [f64; 2] {
        let pin = self.piece_at(node, spot).and_then(|(lo, hi)| {
            let (w, h) = (hi[0] - lo[0], hi[2] - lo[2]);
            (w < 0.25 && (w - h).abs() < w * 0.15)
                .then(|| [(lo[0] + hi[0]) / 2.0, (lo[2] + hi[2]) / 2.0])
        });
        pin.unwrap_or([spot[0], spot[2]]).map(round)
    }
}

/// How far a point is from a triangle.
fn distance(t: &[V3; 3], p: V3) -> f64 {
    let sub = |a: V3, b: V3| [0, 1, 2].map(|k| a[k] - b[k]);
    let dot = |a: V3, b: V3| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    let cross = |a: V3, b: V3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let l = dot(n, n).sqrt();
    let side = |i: usize| dot(cross(sub(t[(i + 1) % 3], t[i]), sub(p, t[i])), n) >= 0.0;
    if l > 1e-12 && (0..3).all(side) {
        return (dot(sub(p, t[0]), n) / l).abs();
    }
    (0..3)
        .map(|i| {
            let e = sub(t[(i + 1) % 3], t[i]);
            let v = sub(p, t[i]);
            let s = (dot(v, e) / dot(e, e).max(1e-12)).clamp(0.0, 1.0);
            let d = sub(v, e.map(|c| c * s));
            dot(d, d).sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

impl Spec {
    /// Set both heights from what the arms reach: folded, and up at the wire.
    pub fn fit(&mut self, wire: Wire) {
        if let State::Animated { low, high, .. } = self.state {
            (self.low, self.high) = (low, high);
        } else if let Some((lo, hi)) = self.linkage.reach() {
            self.low = (lo.max(self.linkage.folded()) * 1000.0).ceil() / 1000.0;
            self.high = wire.contact.clamp(self.low, (hi * 1000.0).floor() / 1000.0);
        }
    }

    /// How many metres its arms go on past `high`, for tracks with a higher wire. Not if
    /// it was told to stay below the usual one.
    fn reach(&self, wire: Wire) -> f64 {
        if matches!(self.state, State::Animated { .. }) || self.high < wire.contact - 0.005 {
            return 0.0;
        }
        let top = self.linkage.reach().map_or(self.high, |(_, top)| top);
        ((top - self.high).clamp(0.0, REACH) * 1000.0).floor() / 1000.0
    }

    /// Why it can't be made to work like this, if it can't.
    pub fn trouble(&self) -> Option<String> {
        if let State::Animated { .. } = self.state {
            return (self.high - self.low < 0.01)
                .then(|| "Its animation doesn't move its head up.".into());
        }
        if self.linkage.reach().is_none() {
            return Some("The arms don't reach from the hinge to the head this way. Move the joints onto the arms.".into());
        }
        if self.linkage.pose(self.high).is_none() {
            return Some("Its arms don't reach that high.".into());
        }
        if self.moves && self.linkage.pose(self.low).is_none() {
            return Some("Its arms don't fold that low.".into());
        }
        (self.moves && self.high - self.low < 0.05)
            .then(|| "There is no way to go between down and up.".into())
    }
}

/// How the head moves in an animation the model has already.
fn animated(ws: &Workspace, src: &SourceModel, model: &CutModel, below: &[usize]) -> Option<State> {
    let nodes = src.mdl.nodes(0);
    let mut tracks: BTreeMap<usize, Track> = BTreeMap::new();
    for &i in below {
        for (e, a) in &nodes[i].animations {
            if e != panto::ANIMATION {
                continue;
            }
            let keys = match a {
                AnimSource::File { id, .. } => {
                    let f = find_ref(ws, src.file, Some(src.at), id).ok()?;
                    Some(parse_ani(&std::fs::read_to_string(f).ok()?).ok()?)
                }
                _ => None,
            };
            tracks.insert(i, Track::new(a, keys)?);
        }
    }
    let time = tracks.values().map(Track::duration).fold(0.0, f64::max);
    if time <= 0.0 {
        return None;
    }
    let top = |t: f64| -> f64 {
        model.lods[0]
            .iter()
            .filter(|m| below.contains(&m.node))
            .map(|m| {
                let mut chain = Vec::new();
                let mut at = Some(m.node);
                while let Some(i) = at {
                    let here = tracks
                        .get(&i)
                        .map_or(nodes[i].local, |a| mat_mul(&nodes[i].local, &a.sample(t)));
                    chain.push(here);
                    at = nodes[i].parent;
                }
                let world = chain.iter().rev().fold(IDENTITY, |a, b| mat_mul(&a, b));
                let back = invert(&m.world).unwrap_or(IDENTITY);
                let mv = mat_mul(&world, &back);
                m.corners()
                    .iter()
                    .flatten()
                    .map(|p| apply(&mv, *p)[2])
                    .fold(f64::NEG_INFINITY, f64::max)
            })
            .fold(f64::NEG_INFINITY, f64::max)
    };
    Some(State::Animated {
        low: round(top(0.0)),
        high: round(top(time)),
        time,
    })
}

/// The same nodes in another LOD, those below them included.
fn there(mdl: &Mdl, nodes: &[usize], lod: usize) -> BTreeSet<usize> {
    let infos = mdl.nodes(lod);
    nodes
        .iter()
        .filter_map(|i| twin(mdl, 0, *i, lod))
        .flat_map(|i| subtree(&infos, i))
        .collect()
}

type V3 = [f64; 3];

fn joined(a: Area, b: Area) -> Area {
    (
        [0, 1, 2].map(|k| a.0[k].min(b.0[k])),
        [0, 1, 2].map(|k| a.1[k].max(b.1[k])),
    )
}

fn holds(a: &Area, b: &Area) -> bool {
    (0..3).all(|k| b.0[k] > a.0[k] - 0.02 && b.1[k] < a.1[k] + 0.02)
}

/// About the same place and size.
fn same(a: &Area, b: &Area) -> bool {
    (0..3).all(|k| (a.0[k] - b.0[k]).abs() < 0.03 && (a.1[k] - b.1[k]).abs() < 0.03)
}

/// A mesh's triangles in the model, and the loose piece each is in. Pieces run
/// across sub-meshes.
fn pieces(m: &NodeMesh) -> (Vec<[V3; 3]>, Vec<u32>) {
    let flat: Vec<[f32; 3]> = m
        .corners()
        .iter()
        .flatten()
        .map(|p| p.map(|v| v as f32))
        .collect();
    let tris = m
        .corners()
        .iter()
        .flat_map(|c| c.as_chunks::<3>().0)
        .copied()
        .collect();
    (tris, loose_pieces(&flat))
}

fn piece_boxes(tris: &[[V3; 3]], ids: &[u32]) -> BTreeMap<u32, Area> {
    let mut out: BTreeMap<u32, Area> = BTreeMap::new();
    for (t, i) in tris.iter().zip(ids) {
        for p in t {
            let b = out.entry(*i).or_insert((*p, *p));
            *b = joined(*b, (*p, *p));
        }
    }
    out
}

/// Which part every triangle of the pantograph belongs to, for one LOD: by index
/// into the LOD's meshes, then by sub-mesh.
pub type Sorted = BTreeMap<usize, Vec<Vec<Bone>>>;

pub fn sorted(model: &CutModel, mdl: &Mdl, spec: &Spec, lod: usize) -> Sorted {
    let want = there(mdl, &spec.nodes, lod);
    let mut out = BTreeMap::new();
    for (i, m) in model.lods.get(lod).into_iter().flatten().enumerate() {
        if !want.contains(&m.node) {
            continue;
        }
        let (tris, ids) = pieces(m);
        let mut bones = spec.linkage.sort(&tris, &ids);
        if spec.area.is_some() || !spec.fixed.is_empty() {
            let boxes = piece_boxes(&tris, &ids);
            for (b, i) in bones.iter_mut().zip(&ids) {
                // The last word on a piece counts, and another LOD's may be a bit off.
                if let Some((_, to)) = spec.fixed.iter().rev().find(|f| same(&f.0, &boxes[i])) {
                    *b = *to;
                }
                if spec.area.is_some_and(|a| !holds(&a, &boxes[i])) {
                    *b = Bone::Other;
                }
            }
        }
        let mut bones = bones.into_iter();
        out.insert(
            i,
            m.corners()
                .iter()
                .map(|c| bones.by_ref().take(c.len() / 3).collect())
                .collect(),
        );
    }
    out
}

/// How the preview draws the pantograph with its head at `z`: what replaces each
/// sub-mesh of the loaded LOD, and its triangles by part.
#[allow(clippy::type_complexity)]
pub fn posed(
    model: &CutModel,
    mdl: &Mdl,
    spec: &Spec,
    sorted: &Sorted,
    lod: usize,
    z: f64,
) -> Option<(
    Vec<(usize, usize, DrawnPart)>,
    BTreeMap<Bone, Vec<[f32; 3]>>,
)> {
    let moves: BTreeMap<Bone, [f64; 16]> = spec.linkage.pose(z)?.into_iter().collect();
    let mut parts = Vec::new();
    let mut by_bone: BTreeMap<Bone, Vec<[f32; 3]>> = BTreeMap::new();
    for (i, bones) in sorted {
        let m = model.lods.get(lod)?.get(*i)?;
        for (s, bones) in bones.iter().enumerate() {
            let mut d = drawn(m, &m.raw, s);
            for (t, bone) in bones.iter().enumerate() {
                let range = t * 3..t * 3 + 3;
                if let Some(mv) = moves.get(bone) {
                    for p in &mut d.positions[range.clone()] {
                        *p = apply(mv, p.map(f64::from)).map(|v| v as f32);
                    }
                    for n in d.normals.get_mut(range.clone()).into_iter().flatten() {
                        let v = n.map(f64::from);
                        *n = [0, 1, 2]
                            .map(|r| (mv[r] * v[0] + mv[4 + r] * v[1] + mv[8 + r] * v[2]) as f32);
                    }
                }
                if *bone != Bone::Other {
                    by_bone
                        .entry(*bone)
                        .or_default()
                        .extend_from_slice(&d.positions[range]);
                }
            }
            parts.push((m.node, s, d));
        }
    }
    let spare = there(mdl, &spec.spare, lod);
    for m in model
        .lods
        .get(lod)?
        .iter()
        .filter(|m| spare.contains(&m.node))
    {
        for s in 0..m.raw.submeshes.len() {
            parts.push((m.node, s, DrawnPart::default()));
        }
    }
    Some((parts, by_bone))
}

/// A mesh of only some triangles, without the vertices it doesn't need, and which
/// sub-meshes are left.
fn take(raw: &RawMesh, keep: impl Fn(usize, usize) -> bool) -> (RawMesh, Vec<usize>) {
    let mut out = RawMesh {
        attrs: raw
            .attrs
            .iter()
            .map(|a| msh::RawAttr::new(&a.name, a.num_comp))
            .collect(),
        submeshes: Vec::new(),
        extra: raw.extra.clone(),
    };
    let mut left = Vec::new();
    let mut new: BTreeMap<(usize, u32), u32> = BTreeMap::new();
    for (s, sub) in raw.submeshes.iter().enumerate() {
        let n = sub.get("position").map_or(0, |l| l.len() / 3);
        let tris: Vec<usize> = (0..n).filter(|t| keep(s, *t)).collect();
        if tris.is_empty() {
            continue;
        }
        left.push(s);
        let mut indices = Vec::new();
        for (name, list) in &sub.indices {
            let Some(a) = raw.attrs.iter().position(|a| a.name == *name) else {
                continue;
            };
            let l = tris
                .iter()
                .flat_map(|t| &list[t * 3..t * 3 + 3])
                .map(|v| {
                    *new.entry((a, *v)).or_insert_with(|| {
                        out.attrs[a].push(raw.attrs[a].get(*v as usize).unwrap_or_default())
                    })
                })
                .collect();
            indices.push((name.clone(), l));
        }
        out.submeshes.push(RawSubMesh {
            indices,
            extra: sub.extra.clone(),
        });
    }
    out.attrs.retain(|a| !a.is_empty());
    (out, left)
}

/// Move a mesh's vertices for good.
fn bake(raw: &mut RawMesh, m: &[f64; 16]) {
    let back = invert(m).unwrap_or(IDENTITY);
    for a in &mut raw.attrs {
        let n = a.num_comp;
        if n < 3 {
            continue;
        }
        for item in a.data.chunks_exact_mut(n) {
            let v = [0, 1, 2].map(|k| f64::from(item[k]));
            let new = match a.name.as_str() {
                "position" => apply(m, v),
                "normal" => unit([0, 1, 2].map(|r| (0..3).map(|c| back[r * 4 + c] * v[c]).sum())),
                "tangent" => unit([0, 1, 2].map(|r| (0..3).map(|c| m[c * 4 + r] * v[c]).sum())),
                _ => continue,
            };
            for k in 0..3 {
                item[k] = new[k] as f32;
            }
        }
    }
}

fn unit(v: V3) -> V3 {
    let l = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    if l > 1e-12 {
        v.map(|c| c / l)
    } else {
        v
    }
}

/// Put meshes together, each with the materials of its sub-meshes. Sub-meshes of the
/// same material become one, and what not all of them have (a second UV set) goes.
fn join(all: Vec<(RawMesh, Vec<String>)>) -> (RawMesh, Vec<String>) {
    let mut all = all.into_iter();
    let Some((mut out, mut mats)) = all.next() else {
        return Default::default();
    };
    for (raw, theirs) in all {
        let both = |o: &RawMesh, a: &msh::RawAttr| {
            o.attrs
                .iter()
                .any(|b| b.name == a.name && b.num_comp == a.num_comp)
        };
        let keep: Vec<String> = out
            .attrs
            .iter()
            .filter(|a| both(&raw, a))
            .map(|a| a.name.clone())
            .collect();
        out.attrs.retain(|a| keep.contains(&a.name));
        for s in &mut out.submeshes {
            s.indices.retain(|(n, _)| keep.contains(n));
        }
        let mut start = BTreeMap::new();
        for a in &mut out.attrs {
            start.insert(a.name.clone(), a.len() as u32);
            if let Some(b) = raw.attrs.iter().find(|b| b.name == a.name) {
                a.data.extend_from_slice(&b.data);
            }
        }
        for (mut s, mat) in raw.submeshes.into_iter().zip(theirs) {
            s.indices.retain(|(n, _)| keep.contains(n));
            for (n, l) in &mut s.indices {
                for v in l {
                    *v += start[n];
                }
            }
            let names = |s: &RawSubMesh| -> BTreeSet<String> {
                s.indices.iter().map(|(n, _)| n.clone()).collect()
            };
            let there = out
                .submeshes
                .iter_mut()
                .zip(&mats)
                .find(|(o, m)| **m == mat && o.extra == s.extra && names(o) == names(&s));
            if let Some((o, _)) = there {
                for (n, l) in s.indices {
                    if let Some(to) = o.get_mut(&n) {
                        to.extend(l);
                    }
                }
            } else {
                out.submeshes.push(s);
                mats.push(mat);
            }
        }
    }
    (out, mats)
}

fn matrix(m: &[f64; 16]) -> String {
    let v: Vec<String> = m
        .iter()
        // Nothing smaller matters, and it would only read as -0.
        .map(|v| num(if v.abs() < 5e-7 { 0.0 } else { *v }))
        .collect();
    format!("{{ {}, }}", v.join(", "))
}

/// The text of an `.ani` with these matrices at these times.
fn ani_text(frames: &[(f64, [f64; 16])]) -> String {
    let times: Vec<String> = frames.iter().map(|(t, _)| num(*t)).collect();
    let rows: Vec<String> = frames
        .iter()
        .map(|(_, m)| format!("\t\t{},\n", matrix(m)))
        .collect();
    format!(
        "function data()\nreturn {{\n\ttimes = {{ {}, }},\n\ttransfs = {{\n{}\t}},\n}}\nend\n",
        times.join(", "),
        rows.concat()
    )
}

/// Files to write beside the model, each text once.
struct Files<'a> {
    dir: &'a Path,
    stem: String,
    made: Vec<(String, Vec<Vec<u8>>)>,
}

impl Files<'_> {
    /// `kind` is the folder and ending (`msh`, `ani`); the extra blob goes with a mesh.
    fn add(&mut self, kind: &str, what: &str, content: Vec<Vec<u8>>) -> String {
        if let Some((n, _)) = self.made.iter().find(|(_, c)| *c == content) {
            return n.clone();
        }
        let name = (1..)
            .map(|i| {
                let i = if i == 1 {
                    String::new()
                } else {
                    format!("_{i}")
                };
                format!("{kind}/{}_{what}{i}.{kind}", self.stem)
            })
            .find(|n| !self.dir.join(n).exists() && !self.made.iter().any(|(o, _)| o == n))
            .expect("there is always a free number");
        self.made.push((name.clone(), content));
        name
    }

    fn mesh(&mut self, what: &str, m: &RawMesh) -> Result<String, String> {
        m.check()
            .map_err(|e| format!("the split mesh came out wrong ({e})"))?;
        let (text, blob) = m.write();
        Ok(self.add("msh", what, vec![text.into_bytes(), blob]))
    }

    fn finish(self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        for (name, content) in self.made {
            let f = self.dir.join(name);
            for (i, c) in content.into_iter().enumerate() {
                let f = if i == 0 {
                    f.clone()
                } else {
                    PathBuf::from(msh::blob_path(&f.to_string_lossy()))
                };
                out.push((f, c));
            }
        }
        out
    }
}

fn material_list(list: &[String]) -> String {
    let m: Vec<String> = list.iter().map(|m| quote(m)).collect();
    format!("{{ {}, }}", m.join(", "))
}

/// Work out the whole edit.
pub fn plan(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    model: &CutModel,
    spec: &Spec,
    wire: Wire,
) -> Result<Change, String> {
    if let Some(t) = spec.trouble() {
        return Err(t.trim_end_matches('.').to_string());
    }
    let dir = file.parent().ok_or("the model has no folder")?;
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let mut change = Change::default();
    let mut files = Files {
        dir,
        stem: file
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
        made: Vec::new(),
    };
    let settings = settings(mdl);
    // Neither its settings nor its parts may be there already.
    let names: BTreeSet<String> = (0..mdl.lods().len())
        .flat_map(|l| mdl.nodes(l))
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let free = (1..100)
        .find(|n| {
            settings
                .and_then(|p| p.get(&format!("pantograph{n}Event")))
                .is_none()
                && !names
                    .iter()
                    .any(|s| s.starts_with(&format!("pantograph{n}_")))
        })
        .unwrap_or(100);
    let number = spec.rig.map_or(free, |r| r.number);
    if spec.moves && number > script::MOST {
        return Err(format!(
            "this model has {} moving pantographs, and its script moves no more",
            script::MOST
        ));
    }
    let lods = mdl.lods().len();
    let animated = matches!(spec.state, State::Animated { .. });
    let event = if animated {
        panto::ANIMATION.to_string()
    } else {
        format!("{EVENT}{number}")
    };
    // The game runs no scripts from this LOD on.
    let still = panto::config(mdl)
        .and_then(|c| c.as_table()?.get_number("skipFromLod"))
        .map_or(1, |v| v.max(0.0) as usize)
        .max(lods.min(2));

    if !animated {
        let mut split = 0;
        for lod in 0..lods {
            let moves = spec.moves && lod < still;
            split += split_lod(
                mdl,
                model,
                spec,
                wire,
                lod,
                moves,
                number,
                &event,
                &mut e,
                &mut files,
                &mut change,
            )?;
        }
        if split == 0 {
            return Err("none of the pantograph's triangles are on its arms or head".into());
        }
    }
    let mut spares = 0;
    for lod in 0..lods {
        let tables = lod_node_tables(mdl, lod);
        let nodes = mdl.nodes(lod);
        for i in there(mdl, &spec.spare, lod) {
            for f in ["mesh", "materials", "animations"] {
                remove_field(&mut e, src, tables[i], f);
            }
            spares += usize::from(lod == 0);
        }
        // It no longer comes and goes by direction.
        for i in there(mdl, &spec.nodes, lod) {
            if spec.rig.is_some() {
                continue;
            }
            let mine: Vec<_> = nodes[i]
                .animations
                .iter()
                .filter(|(e, _)| panto::by_direction(e))
                .collect();
            if mine.is_empty() {
                continue;
            }
            let t = tables[i].as_table();
            if mine.len() == nodes[i].animations.len() {
                remove_field(&mut e, src, tables[i], "animations");
            } else if let Some(a) = t.and_then(|t| t.get("animations")) {
                for (event, n) in a.as_table().into_iter().flat_map(Table::named) {
                    if let Some(k) = key_span(src, n.span).filter(|_| panto::by_direction(event)) {
                        remove_entry(&mut e, src, k.start, n.span.end);
                    }
                }
            }
        }
    }
    if spares > 0 {
        change.notes.push("Its vehicle swapped it for others by direction. One is left, and the others' parts are empty.".into());
    }

    if spec.moves {
        let was = script::current(mdl);
        let name = if script::is_newest(&was) && script::is_there(dir, &was) {
            was
        } else {
            let before = script::runs(dir, &was).unwrap_or(was);
            let s = script::over(ws, at, &before)?;
            change.files.extend(s.new_files(dir)?);
            s.name
        };
        let top = if spec.area.is_some() {
            format!("pantograph{number}")
        } else {
            let nodes = mdl.nodes(0);
            spec.nodes
                .first()
                .map(|i| leaf(&nodes[*i].node_path).to_string())
                .unwrap_or_default()
        };
        configure(mdl, spec, wire, number, &event, &name, &top, still, &mut e);
    } else if let (Some(p), true) = (
        panto::config(mdl).and_then(|c| c.as_table()?.get("params")),
        spec.rig.is_some_and(|r| r.moves),
    ) {
        for k in SETTINGS.into_iter().chain(level::SETTINGS) {
            remove_field(&mut e, src, p, &format!("pantograph{number}{k}"));
        }
    }
    if spec.state == State::Rigged {
        change.notes.push(
            "Its earlier meshes and animations stay in the mod, unused. Validate lists them."
                .into(),
        );
    }
    let made = files.finish();
    change.files.extend(made);
    let mut text = e.apply(src).map_err(|e| e.to_string())?;
    let broken = |e| format!("the edit would have broken the model file ({e})");
    let m = Mdl::parse(text.clone()).map_err(broken)?;

    // The box has to hold it raised, or it vanishes at the edge of the screen.
    if let Some((lo, mut hi)) = mdl.bounding_box() {
        let top = spec.high + 0.05;
        if hi[2] < top {
            hi[2] = round(top);
            text = set_bounding_box(&m, lo, hi).map_err(|e| e.to_string())?;
            Mdl::parse(text.clone()).map_err(broken)?;
            change
                .notes
                .push("The bounding box was enlarged to hold it raised.".into());
        }
    }
    // Sparks fly where its head touches the wire.
    let head = spec
        .linkage
        .moved_to(spec.high)
        .map_or(spec.linkage.head[0], |l| l.head[0]);
    let sparks = spec.moves && spec.sparks > 0.0;
    let touch = sparks.then_some([head, 0.0, spec.high.min(wire.contact)]);
    let m = Mdl::parse(text.clone()).map_err(broken)?;
    text = sparks::fit(&m, number, spec.nodes.first().copied().unwrap_or(0), touch)?;
    if sparks {
        change.files.extend(sparks::picture(dir));
    }
    // Under a body that leans, its head has to stay level on the wire.
    let loc = ModelLocation {
        file: file.to_path_buf(),
        at: Some(at.clone()),
    };
    let m = Mdl::parse(text.clone()).map_err(broken)?;
    let new = posed(model, mdl, spec, &sorted(model, mdl, spec, 0), 0, spec.high)
        .and_then(|(_, by_bone)| {
            by_bone
                .get(&Bone::Head)
                .and(level::planned(spec, wire, number))
        })
        .filter(|_| !animated);
    if let Some(t) = crate::tilt::keep_on_wire(ws, &loc, &m, new, &mut change)? {
        text = t;
    }
    change.text = text;
    change.what = if spec.moves {
        format!(
            "The pantograph now rises from {} to {} m",
            num(round(spec.low)),
            num(round(spec.high.min(wire.contact)))
        )
    } else {
        format!(
            "The pantograph now stands {} m above the rails",
            num(round(spec.high))
        )
    };
    let top = spec.high.min(wire.contact);
    if wire.contact - top > 0.01 {
        change.notes.push(format!(
            "It stays {} m below the wire: its arms don't reach further.",
            num(round(wire.contact - top))
        ));
    }
    Ok(change)
}

/// `transformatorConfig.params`.
fn settings(mdl: &Mdl) -> Option<&Table> {
    panto::config(mdl)?.as_table()?.get_table("params")
}

/// Split the pantograph's meshes in one LOD, and put them together again part by
/// part under one node, so that the whole of it can be moved as one. Its shape at
/// rest becomes the raised one. Returns how many parts besides the base came out.
#[allow(clippy::too_many_arguments)]
fn split_lod(
    mdl: &Mdl,
    model: &CutModel,
    spec: &Spec,
    wire: Wire,
    lod: usize,
    moves: bool,
    number: usize,
    event: &str,
    e: &mut Edits,
    files: &mut Files,
    change: &mut Change,
) -> Result<usize, String> {
    let src = &mdl.file.src;
    let tables = lod_node_tables(mdl, lod);
    let nodes = mdl.nodes(lod);
    let sorted = sorted(model, mdl, spec, lod);
    let none = |change: &mut Change| {
        if lod > 0 {
            change.notes.push(format!(
                "LOD {lod} has no pantograph the editor can tell, so it's as it was."
            ));
        }
        Ok(0)
    };
    let Some(top) = spec.nodes.iter().find_map(|i| twin(mdl, 0, *i, lod)) else {
        return none(change);
    };
    if !sorted
        .values()
        .flatten()
        .flatten()
        .any(|b| Bone::MOVING.contains(b))
    {
        return none(change);
    }
    let world = world_of(mdl, lod, top);
    let back = invert(&world)
        .ok_or_else(|| format!("\"{}\" is scaled to nothing", leaf(&nodes[top].node_path)))?;
    let pose = |z: f64, bone: Bone| {
        if bone == Bone::Base {
            return Ok(IDENTITY);
        }
        spec.linkage
            .pose(z)
            .and_then(|p| p.into_iter().find(|(b, _)| *b == bone))
            .map(|(_, mv)| mv)
            .ok_or("its arms don't reach every height between down and up")
    };
    // One part of it, raised, in the space of its top node.
    let part = |bone: Bone| -> Result<(RawMesh, Vec<String>), String> {
        if !sorted.values().flatten().flatten().any(|b| *b == bone) {
            return Ok(Default::default());
        }
        let rest = pose(spec.high, bone)?;
        let mut all = Vec::new();
        for (i, bones) in &sorted {
            let m: &NodeMesh = &model.lods[lod][*i];
            let (mut raw, subs) = take(&m.raw, |s, t| bones[s][t] == bone);
            if subs.is_empty() {
                continue;
            }
            bake(&mut raw, &mat_mul(&back, &mat_mul(&rest, &m.world)));
            let mats = subs
                .iter()
                .map(|s| m.materials.get(*s).cloned().unwrap_or_default())
                .collect();
            all.push((raw, mats));
        }
        Ok(join(all))
    };
    for i in sorted.keys() {
        let m = &model.lods[lod][*i];
        let t = tables[m.node]
            .as_table()
            .ok_or("the pantograph's part isn't readable")?;
        if t.get("skin").is_some() || t.get("skinMaterials").is_some() {
            return Err(format!(
                "\"{}\" is a skinned mesh (it bends with bones), which can't be split",
                leaf(&m.node_path)
            ));
        }
    }

    let mut children = Vec::new();
    for bone in Bone::MOVING {
        let (raw, mats) = part(bone)?;
        if raw.submeshes.is_empty() {
            continue;
        }
        let what = format!("pantograph{number}_{}", bone.name());
        let mesh = files.mesh(&format!("{what}_lod{lod}"), &raw)?;
        let animations = if moves {
            // From the raised shape, as the top node's space has it.
            let from = invert(&mat_mul(&back, &mat_mul(&pose(spec.high, bone)?, &world)))
                .ok_or("a part is scaled to nothing")?;
            let mut frames = Vec::new();
            for (share, z) in heights(spec.low, spec.high, spec.reach(wire)) {
                let to = mat_mul(&back, &mat_mul(&pose(z, bone)?, &world));
                frames.push((share * spec.seconds * 1000.0, mat_mul(&to, &from)));
            }
            let ani = files.add("ani", &what, vec![ani_text(&frames).into_bytes()]);
            format!(
                ", animations = {{ {event} = {{ params = {{ id = {}, }}, type = \"FILE_REF\", }}, }}",
                quote(&ani)
            )
        } else {
            String::new()
        };
        children.push(format!(
            "{{ name = {}, mesh = {}, materials = {}, transf = {}{animations}, }}",
            quote(&what),
            quote(&mesh),
            material_list(&mats),
            matrix(&IDENTITY)
        ));
    }
    let made = children.len();
    let (raw, mats) = part(Bone::Base)?;
    let base = if raw.submeshes.is_empty() {
        None
    } else {
        let mesh = files.mesh(&format!("pantograph{number}_base_lod{lod}"), &raw)?;
        Some((quote(&mesh), material_list(&mats)))
    };

    // A mesh that is only partly the pantograph keeps the rest of it.
    if spec.area.is_some() {
        for (i, bones) in &sorted {
            let m = &model.lods[lod][*i];
            if bones.iter().flatten().all(|b| *b == Bone::Other) {
                continue;
            }
            let (raw, subs) = take(&m.raw, |s, t| bones[s][t] == Bone::Other);
            if subs.is_empty() {
                for f in ["mesh", "materials"] {
                    remove_field(e, src, tables[m.node], f);
                }
                continue;
            }
            let mesh = files.mesh(&format!("without_pantograph{number}_lod{lod}"), &raw)?;
            let mats: Vec<String> = subs
                .iter()
                .map(|s| m.materials.get(*s).cloned().unwrap_or_default())
                .collect();
            set_field(e, src, tables[m.node], "mesh", &quote(&mesh));
            set_field(e, src, tables[m.node], "materials", &material_list(&mats));
        }
        let own = base.map_or_else(String::new, |(mesh, mats)| {
            format!("mesh = {mesh}, materials = {mats}, ")
        });
        children = vec![format!(
            "{{ name = \"pantograph{number}\", {own}transf = {}, children = {{ {}, }}, }}",
            matrix(&IDENTITY),
            children.join(", ")
        )];
    } else {
        for i in sorted.keys() {
            let n = model.lods[lod][*i].node;
            if n != top && !level::is_part(leaf(&nodes[n].node_path)) {
                for f in ["mesh", "materials"] {
                    remove_field(e, src, tables[n], f);
                }
            }
        }
        match base {
            Some((mesh, mats)) => {
                set_field(e, src, tables[top], "mesh", &mesh);
                set_field(e, src, tables[top], "materials", &mats);
            }
            None => {
                for f in ["mesh", "materials"] {
                    remove_field(e, src, tables[top], f);
                }
            }
        }
    }

    // The parts made the last time make way for these.
    let old: Vec<usize> = there(mdl, &spec.nodes, lod)
        .into_iter()
        .filter(|i| level::is_part(leaf(&nodes[*i].node_path)))
        // What hangs on another of them goes with it.
        .filter(|i| {
            nodes[*i]
                .parent
                .is_none_or(|p| !level::is_part(leaf(&nodes[p].node_path)))
        })
        .collect();
    let mut in_place = false;
    for i in old {
        let span = tables[i].span;
        if !in_place && nodes[i].parent == Some(top) {
            e.replace(span, children.join(", "));
            in_place = true;
        } else {
            remove_entry(e, src, span.start, span.end);
        }
    }
    if !in_place {
        let t = tables[top]
            .as_table()
            .ok_or("the pantograph's part isn't readable")?;
        match t.get("children") {
            Some(c) if c.as_table().is_some() => {
                for t in &children {
                    insert_entry(e, src, c, t);
                }
            }
            Some(_) => {
                return Err("the pantograph's part lists its children in a script, which the editor can't change".into())
            }
            None => insert_entry(
                e,
                src,
                tables[top],
                &format!("children = {{ {}, }}", children.join(", ")),
            ),
        }
    }
    Ok(made)
}

/// The heights of the head in the frames of the way up, which goes on past `high` by
/// `beyond`, and how far along each is: 1 is at `high`.
fn heights(low: f64, high: f64, beyond: f64) -> Vec<(f64, f64)> {
    let way = high - low;
    let more = if beyond > 1e-4 { 6 } else { 0 };
    let on = (0..=FRAMES).map(|i| low + way * i as f64 / FRAMES as f64);
    on.chain((1..=more).map(|i| high + beyond * f64::from(i) / f64::from(more)))
        .map(|z| ((z - low) / way, z))
        .collect()
}

/// The settings of one pantograph, each after `pantograph1` and so on.
const SETTINGS: [&str; 11] = [
    "Event", "High", "Joints", "Low", "Node", "Offset", "Reach", "Sparks", "Time", "When", "Wire",
];

/// Name the script and its settings in the model.
#[allow(clippy::too_many_arguments)]
fn configure(
    mdl: &Mdl,
    spec: &Spec,
    wire: Wire,
    number: usize,
    event: &str,
    script: &str,
    top: &str,
    still: usize,
    e: &mut Edits,
) {
    let src = &mdl.file.src;
    let joints = spec
        .linkage
        .moved_to(spec.high)
        .filter(|_| !matches!(spec.state, State::Animated { .. }))
        .map_or_else(String::new, |l| l.text());
    let values = [
        ("Event", quote(event)),
        ("High", num(round(spec.high))),
        ("Joints", quote(&joints)),
        ("Low", num(round(spec.low))),
        ("Node", quote(top)),
        ("Offset", num(round(spec.linkage.head[0]))),
        ("Reach", num(spec.reach(wire))),
        ("Sparks", num(spec.sparks)),
        ("Time", num((spec.seconds * 1000.0).round())),
        ("When", quote(spec.when.word())),
        ("Wire", num(wire.contact)),
    ]
    .map(|(k, v)| (format!("pantograph{number}{k}"), v));
    let list = values
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let named = format!("{{ name = {}, }}", quote(script));
    let whole =
        format!("{{ params = {{ {list}, }}, skipFromLod = {still}, transformator = {named}, }}");
    if let Some(c) = panto::config(mdl) {
        let t = c.as_table();
        match t.and_then(|t| t.get("params")) {
            Some(p) if p.as_table().is_some() => {
                for (k, v) in &values {
                    if p.as_table().is_some_and(|t| t.get(k).is_some()) {
                        set_field(e, src, p, k, v);
                    } else {
                        insert_entry(e, src, p, &format!("{k} = {v}"));
                    }
                }
            }
            _ => set_field(e, src, c, "params", &format!("{{ {list}, }}")),
        }
        if t.and_then(|t| t.get_number("skipFromLod")) != Some(still as f64) {
            set_field(e, src, c, "skipFromLod", &still.to_string());
        }
        match t.and_then(|t| t.get("transformator")) {
            Some(n) if n.as_table().is_some() => {
                set_field(e, src, n, "name", &quote(script));
            }
            _ => set_field(e, src, c, "transformator", &named),
        }
        return;
    }
    match mdl.table().get("metadata") {
        Some(m) if m.as_table().is_some() => {
            set_field(e, src, m, "transformatorConfig", &whole);
        }
        _ => set_field(
            e,
            src,
            &mdl.file.root,
            "metadata",
            &format!("{{ transformatorConfig = {whole}, }}"),
        ),
    }
}

/// For a tool that changes the model's script (`base` is the one it wants): what to
/// write instead when the model has moving pantographs, so they go on moving.
/// `None` when it has none and `base` can be written as it is.
pub fn keep_moving(
    ws: &Workspace,
    at: &Resolved,
    mdl: &Mdl,
    base: &str,
) -> Result<Option<script::Script>, String> {
    if settings(mdl).is_none_or(|p| p.get("pantograph1Event").is_none()) {
        return Ok(None);
    }
    script::over(ws, at, base).map(Some)
}

/// The LOD 0 nodes a pantograph just added ended up as: the ones named so.
pub fn find_named(survey: &Survey, mdl: &Mdl, names: &[String]) -> Option<usize> {
    let nodes = mdl.nodes(0);
    survey.found.iter().position(|f| {
        f.nodes
            .iter()
            .any(|i| names.iter().any(|n| n == leaf(&nodes[*i].node_path)))
    })
}
