//! Cutting a piece out of a model with a box, keeping it as a [`Clip`], and
//! pasting it onto a model: the same one, or another.
//!
//! - [`survey`]: which parts the box reaches, and what it would take.
//! - [`copy`]: the piece as a [`Clip`]. Meshes the box cuts through are divided
//!   exactly at its sides. Parts wholly inside it stay parts, with their
//!   animations and light sources.
//! - [`cut`]: take that same piece out of the model.
//! - [`paste`]: put a clip onto a model, moved, turned and scaled, and if wanted
//!   first cut away what is in its place.
//! - [`kinds`]: what the parts are in plain words, for showing them in groups.
//! - [`place`]: take one door, window or bogie and put it elsewhere on the model.
//! - [`shorten`]: take a section out along the vehicle and close the gap.
//! - [`wall`]: a wall across the body, to close it behind a cab that was pasted on.
//!
//! No mesh file is ever changed: cut meshes are new files beside the model, as
//! for [`crate::panwell`], whose cutting this uses. `cut` and `paste` return a
//! [`Change`]; nothing is written until that is committed.

pub mod kinds;
pub mod place;
pub mod shorten;
pub mod wall;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::lua::{quote, Edits, Node, Table, Value};
use crate::mdl::{mat_mul, Mdl, IDENTITY};
use crate::mdl_edit::{
    self, lod_node_tables, set_bounding_box, set_field, world_of, NodeMeshEdit, Trs,
};
use crate::msh::{self, RawAttr, RawMesh, RawSubMesh};
use crate::panwell::{
    carve, cross, dot, free_name, push_value, short_stem, stitch, sub, triangulate, unit,
    used_attrs, with_seams, CutModel, CutTriangle, NewValues, NodeMesh, PartKey, Seams, Values,
    Vert,
};
use crate::parts::{
    self, apply, dependencies, edited, insert_children, insert_lights, is_scripted, leaf, mat_lua,
    plural, subtree, twin, without_lod, AddSpec, Change, RemoveOptions, Repath, SourceModel,
    Target, DOORS_NOTE,
};
use crate::path::{reference_to, Resolved, Scope};
use crate::ride;
use crate::running;
use crate::scene::{invert, ModelLocation};
use crate::workspace::Workspace;

/// A box in model space (metres; X along the vehicle, Y across, Z up).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

impl Region {
    pub fn center(&self) -> [f64; 3] {
        [0, 1, 2].map(|k| (self.lo[k] + self.hi[k]) / 2.0)
    }

    /// The box round both.
    fn with(&self, o: &Region) -> Region {
        Region {
            lo: [0, 1, 2].map(|k| self.lo[k].min(o.lo[k])),
            hi: [0, 1, 2].map(|k| self.hi[k].max(o.hi[k])),
        }
    }

    fn holds(&self, p: [f64; 3], room: f64) -> bool {
        (0..3).all(|k| p[k] >= self.lo[k] - room && p[k] <= self.hi[k] + room)
    }

    /// The box round some points; `None` if there are none.
    pub fn round<'a>(points: impl IntoIterator<Item = &'a [f64; 3]>) -> Option<Region> {
        let mut r = Region {
            lo: [f64::INFINITY; 3],
            hi: [f64::NEG_INFINITY; 3],
        };
        for p in points {
            for (k, v) in p.iter().enumerate() {
                r.lo[k] = r.lo[k].min(*v);
                r.hi[k] = r.hi[k].max(*v);
            }
        }
        r.lo[0].is_finite().then_some(r)
    }

    /// With any side that runs exactly along corners of the meshes moved in by a
    /// hair: a triangle that only touches a side isn't cut there, so its
    /// neighbour's new corners would find no partner.
    fn off_corners(mut self, list: &[NodeMesh]) -> Region {
        const HAIR: f64 = 5e-5;
        for k in 0..3 {
            for (up, at) in [(true, &mut self.lo[k]), (false, &mut self.hi[k])] {
                for _ in 0..20 {
                    let touches = list
                        .iter()
                        .flat_map(|m| m.corners())
                        .flatten()
                        .any(|p| (p[k] - *at).abs() <= HAIR / 5.0);
                    if !touches {
                        break;
                    }
                    *at += if up { HAIR } else { -HAIR };
                }
            }
        }
        self
    }
}

/// Parts the user ticked or unticked. Those that aren't in it count as ticked.
pub type Choices = BTreeMap<PartKey, bool>;

fn ticked(choices: &Choices, key: &PartKey) -> bool {
    choices.get(key).copied().unwrap_or(true)
}

/// A part the box reaches.
#[derive(Debug, Clone, PartialEq)]
pub struct Reached {
    pub key: PartKey,
    /// All of it is inside.
    pub whole: bool,
    pub ticked: bool,
}

/// What the box takes from one LOD.
#[derive(Debug, Clone, Default)]
pub struct Survey {
    pub parts: Vec<Reached>,
    /// The ticked parts' surface inside the box, in model space.
    pub triangles: Vec<[f32; 3]>,
}

/// A triangle that earlier cuts left without area, so that a part isn't empty.
fn is_point(t: &[[f64; 3]; 3]) -> bool {
    t[0] == t[1] && t[1] == t[2]
}

/// Look at what `region` holds in one LOD's meshes.
pub fn survey(list: &[NodeMesh], region: &Region, choices: &Choices) -> Survey {
    let mut out = Survey::default();
    let mut at: HashMap<PartKey, usize> = HashMap::new();
    for m in list {
        for (si, corners) in m.corners().iter().enumerate() {
            let tris = corners.as_chunks::<3>().0;
            let real = || tris.iter().filter(|t| !is_point(t));
            let whole = real().flatten().all(|p| region.holds(*p, 1e-6));
            if real().next().is_none() {
                continue;
            }
            let key = m.key(si);
            let on = ticked(choices, &key);
            let before = out.triangles.len();
            let mut any = whole;
            if whole {
                if on {
                    out.triangles
                        .extend(real().flatten().map(|p| p.map(|v| v as f32)));
                }
            } else {
                let mut seams = Seams::default();
                let cut = carve(&m.raw, si, corners, region.lo, region.hi, &mut seams);
                any = !cut.is_empty();
                for t in cut.values() {
                    let p = |i: usize| t.inside[i].p.map(|v| v as f32);
                    for i in 1..t.inside.len() - 1 {
                        out.triangles.extend([p(0), p(i), p(i + 1)]);
                    }
                }
                if !on {
                    out.triangles.truncate(before);
                }
            }
            if !any {
                continue;
            }
            match at.get(&key) {
                Some(i) => out.parts[*i].whole &= whole,
                None => {
                    at.insert(key.clone(), out.parts.len());
                    out.parts.push(Reached {
                        key,
                        whole,
                        ticked: on,
                    });
                }
            }
        }
    }
    out
}

/// Which nodes of a LOD are inside the box with everything attached to them. The
/// root never counts: the rest of the model hangs from it.
fn whole_nodes(
    mdl: &Mdl,
    lod: usize,
    list: &[NodeMesh],
    region: &Region,
    choices: &Choices,
) -> Vec<bool> {
    let nodes = mdl.nodes(lod);
    let mut outside = vec![false; nodes.len()];
    let mut draws = vec![false; nodes.len()];
    let readable: HashMap<usize, &NodeMesh> = list.iter().map(|m| (m.node, m)).collect();
    for n in mdl.placed_nodes(lod) {
        draws[n.node] = true;
        outside[n.node] = readable.get(&n.node).is_none_or(|m| {
            m.corners().iter().enumerate().any(|(si, c)| {
                let mut real = c
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|t| !is_point(t))
                    .peekable();
                real.peek().is_some()
                    && (!ticked(choices, &m.key(si))
                        || real.flatten().any(|p| !region.holds(*p, 1e-6)))
            })
        });
    }
    // Children come after their parent, so going backwards sees them first.
    for i in (0..nodes.len()).rev() {
        if let Some(p) = nodes[i].parent {
            outside[p] |= outside[i];
            draws[p] |= draws[i];
        }
    }
    (0..nodes.len())
        .map(|i| nodes[i].parent.is_some() && draws[i] && !outside[i])
        .collect()
}

/// The nodes of `whole` that aren't attached to another one of them.
fn topmost(mdl: &Mdl, lod: usize, whole: &[bool]) -> Vec<usize> {
    let nodes = mdl.nodes(lod);
    (0..nodes.len())
        .filter(|i| whole[*i] && !nodes[*i].parent.is_some_and(|p| whole[p]))
        .collect()
}

/// The triangles a box cuts of one sub-mesh, by their number.
type Carved = BTreeMap<usize, CutTriangle>;

/// Nodes the metadata names as wheels, axles or bogies.
fn rolling_names(mdl: &Mdl) -> BTreeSet<String> {
    fn strings(n: &Node, out: &mut BTreeSet<String>) {
        match &n.value {
            Value::Str(s) => {
                out.insert(s.clone());
            }
            Value::Table(t) => t.entries.iter().for_each(|e| strings(&e.value, out)),
            _ => {}
        }
    }
    fn look(t: &Table, out: &mut BTreeSet<String>) {
        for (k, v) in t.named() {
            let k = k.to_ascii_lowercase();
            if ["axle", "wheel", "bogie"].iter().any(|w| k.contains(w)) {
                strings(v, out);
            } else if let Some(t) = v.as_table() {
                look(t, out);
            }
        }
        t.array()
            .filter_map(Node::as_table)
            .for_each(|t| look(t, out));
    }
    let mut out = BTreeSet::new();
    let meta = mdl.table().get_table("metadata");
    for (k, v) in meta.into_iter().flat_map(Table::named) {
        if let Some(t) = v.as_table().filter(|_| k.ends_with("Vehicle")) {
            look(t, &mut out);
        }
    }
    out
}

/// The nodes of one LOD that make up its bogies and wheels: those the metadata
/// names, what is attached to them, and short groups they hang in.
fn running_gear(mdl: &Mdl, lod: usize, list: &[NodeMesh]) -> Vec<bool> {
    const LONGEST: f64 = 6.0;
    let names: BTreeSet<String> = rolling_names(mdl).iter().map(|n| without_lod(n)).collect();
    let nodes = mdl.nodes(lod);
    let mut span = vec![[f64::INFINITY, f64::NEG_INFINITY]; nodes.len()];
    for m in list {
        for p in m.corners().iter().flatten() {
            let s = &mut span[m.node];
            *s = [s[0].min(p[0]), s[1].max(p[0])];
        }
    }
    let named: Vec<bool> = nodes
        .iter()
        .map(|n| names.contains(&without_lod(leaf(&n.node_path))))
        .collect();
    let mut holds = named.clone();
    for i in (0..nodes.len()).rev() {
        if let Some(p) = nodes[i].parent {
            holds[p] |= holds[i];
            span[p] = [span[p][0].min(span[i][0]), span[p][1].max(span[i][1])];
        }
    }
    let mut out = vec![false; nodes.len()];
    for i in 0..nodes.len() {
        out[i] = nodes[i]
            .parent
            .is_some_and(|p| out[p] || named[i] || (holds[i] && span[i][1] - span[i][0] < LONGEST));
    }
    out
}

/// The parts that are this model's bogies and wheels, in every LOD.
pub fn gear_parts(mdl: &Mdl, model: &CutModel) -> BTreeSet<PartKey> {
    let mut out = BTreeSet::new();
    for (lod, list) in model.lods.iter().enumerate() {
        let gear = running_gear(mdl, lod, list);
        for m in list.iter().filter(|m| gear[m.node]) {
            out.extend((0..m.raw.submeshes.len()).map(|s| m.key(s)));
        }
    }
    out
}

/// Every triangle the box reaches, by mesh and sub-mesh, and the new corners.
fn carve_all(
    list: &[NodeMesh],
    region: &Region,
    takes: impl Fn(&NodeMesh, usize) -> bool,
) -> (Vec<(usize, usize, Carved)>, Seams) {
    let mut seams = Seams::default();
    let mut out = Vec::new();
    for (mi, m) in list.iter().enumerate() {
        for (si, corners) in m.corners().iter().enumerate() {
            if takes(m, si) {
                let c = carve(&m.raw, si, corners, region.lo, region.hi, &mut seams);
                if !c.is_empty() {
                    out.push((mi, si, c));
                }
            }
        }
    }
    (out, seams)
}

// ---- The clip ----

/// The part of one mesh that was inside the box, as a mesh of its own. Its corners
/// are placed from the clip's middle, with its node's placing worked in.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// The node it comes from.
    pub name: String,
    pub mesh: RawMesh,
    /// As written in the model it comes from.
    pub materials: Vec<String>,
    /// It is part of a bogie or wheel.
    pub gear: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipLod {
    pub pieces: Vec<Piece>,
}

/// A piece of a model, kept for pasting.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub name: String,
    /// The model it was taken from, and that model's text at the time: whole parts
    /// are read from this, so cutting them out of the model doesn't matter.
    pub file: PathBuf,
    pub source: String,
    pub region: Region,
    /// Sides of the box (-x, +x, -y, +y, -z, +z) that cut through something. The
    /// piece ends by itself before the others.
    pub cut_sides: [bool; 6],
    /// The middle of what was taken, in the model it was taken from.
    pub center: [f64; 3],
    /// The box round what was taken, from its middle.
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// Nodes of LOD 0 that were inside with everything attached to them.
    pub whole: Vec<usize>,
    /// Those of `whole` that are bogies and wheels.
    pub gear: Vec<usize>,
    pub lods: Vec<ClipLod>,
    /// What it looks like in LOD 0, from its middle, without its bogies and wheels.
    pub shape: Vec<[f32; 3]>,
    pub gear_shape: Vec<[f32; 3]>,
    pub notes: Vec<String>,
}

/// Copy what is inside `region`.
pub fn copy(
    file: &Path,
    mdl: &Mdl,
    model: &CutModel,
    region: &Region,
    choices: &Choices,
) -> Result<Clip, String> {
    let list0 = model.lods.first().ok_or("this model has no meshes")?;
    let seen = survey(list0, region, choices);
    let points: Vec<[f64; 3]> = seen.triangles.iter().map(|p| p.map(f64::from)).collect();
    let around = Region::round(&points)
        .ok_or("nothing that's ticked is inside the box in LOD 0, the closest view")?;
    let center = around.center();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let cut_sides = [0, 1, 2, 3, 4, 5].map(|i| {
        let k = i / 2;
        if i % 2 == 0 {
            near(region.lo[k], around.lo[k])
        } else {
            near(region.hi[k], around.hi[k])
        }
    });
    let mut notes = BTreeSet::new();
    let is_gear = running_gear(mdl, 0, list0);
    let mut whole = topmost(mdl, 0, &whole_nodes(mdl, 0, list0, region, choices));
    // A plain group that has bogies in it isn't one itself: take what it holds, so
    // that they can be told apart.
    let nodes0 = mdl.nodes(0);
    let drawn: BTreeSet<usize> = mdl.placed_nodes(0).iter().map(|n| n.node).collect();
    while let Some(at) = whole.iter().position(|&i| {
        !is_gear[i]
            && !drawn.contains(&i)
            && nodes0[i].animations.is_empty()
            && subtree(&nodes0, i).iter().any(|k| is_gear[*k])
    }) {
        let group = whole.remove(at);
        let below = (0..nodes0.len()).filter(|i| nodes0[*i].parent == Some(group));
        whole.extend(below.filter(|i| subtree(&nodes0, *i).iter().any(|k| drawn.contains(k))));
    }
    whole.sort_unstable();
    let mut lods = Vec::new();
    for (lod, list) in model.lods.iter().enumerate() {
        // What comes along as whole parts isn't needed as pieces.
        let nodes = mdl.nodes(lod);
        let covered: BTreeSet<usize> = whole
            .iter()
            .filter_map(|w| twin(mdl, 0, *w, lod))
            .flat_map(|i| subtree(&nodes, i))
            .collect();
        let region = region.off_corners(list);
        let (cuts, seams) = carve_all(list, &region, |m, si| {
            !covered.contains(&m.node) && ticked(choices, &m.key(si))
        });
        let mut by_mesh: BTreeMap<usize, Vec<(usize, Carved)>> = BTreeMap::new();
        for (mi, si, c) in cuts {
            by_mesh.entry(mi).or_default().push((si, c));
        }
        let is_gear = running_gear(mdl, lod, list);
        let mut pieces = Vec::new();
        for (mi, cuts) in by_mesh {
            let m = &list[mi];
            if lod == 0 && !nodes[m.node].animations.is_empty() {
                notes.insert(format!(
                    "\"{}\" moves or is switched on and off by the game. Only part of it is in the box, so that part stands still and always shows.",
                    leaf(&m.node_path)
                ));
            }
            match piece(m, &cuts, &seams, center) {
                Ok(p) => pieces.push(Piece {
                    gear: is_gear[m.node],
                    ..p
                }),
                Err(e) => {
                    notes.insert(format!("LOD {lod}, \"{}\": {e}", leaf(&m.node_path)));
                }
            }
        }
        lods.push(ClipLod { pieces });
    }
    let from = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let shape_of = |gear: bool| {
        let mut only = choices.clone();
        for m in list0.iter().filter(|m| is_gear[m.node] != gear) {
            for s in 0..m.raw.submeshes.len() {
                only.insert(m.key(s), false);
            }
        }
        let t = survey(list0, region, &only).triangles;
        t.iter()
            .map(|p| sub(p.map(f64::from), center).map(|v| v as f32))
            .collect::<Vec<_>>()
    };
    Ok(Clip {
        name: from,
        file: file.to_path_buf(),
        source: mdl.file.src.clone(),
        region: *region,
        cut_sides,
        center,
        lo: sub(around.lo, center),
        hi: sub(around.hi, center),
        gear: whole.iter().copied().filter(|i| is_gear[*i]).collect(),
        whole,
        lods,
        shape: shape_of(false),
        gear_shape: shape_of(true),
        notes: notes.into_iter().collect(),
    })
}

/// What was carved out of a mesh, as a mesh of its own round `center`.
fn piece(
    m: &NodeMesh,
    cuts: &[(usize, Carved)],
    seams: &Seams,
    center: [f64; 3],
) -> Result<Piece, String> {
    let raw = &m.raw;
    let mut out = RawMesh {
        attrs: raw
            .attrs
            .iter()
            .map(|a| RawAttr::new(&a.name, a.num_comp))
            .collect(),
        submeshes: Vec::new(),
        extra: raw.extra.clone(),
    };
    let inv = invert(&m.world).ok_or("its node is scaled to nothing")?;
    let w = &m.world;
    // Normals go by the inverse transpose, so that a stretched node's come right.
    let turn_normal = |n: [f64; 3]| {
        unit([0, 1, 2].map(|r| inv[r * 4] * n[0] + inv[r * 4 + 1] * n[1] + inv[r * 4 + 2] * n[2]))
    };
    let turn =
        |t: [f64; 3]| unit([0, 1, 2].map(|r| w[r] * t[0] + w[4 + r] * t[1] + w[8 + r] * t[2]));
    // A mirrored node turns its triangles round; without the node they have to be.
    let mirrored = dot(
        [w[0], w[1], w[2]],
        cross([w[4], w[5], w[6]], [w[8], w[9], w[10]]),
    ) < 0.0;
    let mut values = Values::default();
    let mut materials = Vec::new();
    for (si, cut) in cuts {
        let Some(material) = m.materials.get(*si) else {
            return Err("it has no material for one of its surfaces, so it was left out".into());
        };
        let (used, _) = used_attrs(raw, *si);
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); used.len()];
        for t in cut.values() {
            let others: Vec<&Vert> = t.kept.iter().flatten().chain(&t.inside).collect();
            let poly = with_seams(&t.inside, &t.whole, &others, seams);
            let points: Vec<[f64; 3]> = poly.iter().map(|v| v.p).collect();
            let normal = cross(
                sub(t.whole[1].p, t.whole[0].p),
                sub(t.whole[2].p, t.whole[0].p),
            );
            let faces = triangulate(&points, normal)
                .unwrap_or_else(|| (1..poly.len() - 1).map(|i| [0, i, i + 1]).collect());
            let mut ids: Vec<Vec<u32>> = Vec::with_capacity(poly.len());
            for v in &poly {
                let mut off = 0;
                let mut mine = Vec::with_capacity(used.len());
                for (ai, a) in out.attrs.iter_mut().enumerate() {
                    let mut vals = v.a[off..off + a.num_comp].to_vec();
                    off += a.num_comp;
                    if !used.contains(&ai) {
                        continue;
                    }
                    let mut put = |p: [f64; 3]| {
                        for (d, s) in vals.iter_mut().zip(p) {
                            *d = s as f32;
                        }
                    };
                    let of = |i: usize| f64::from(v.a[off - a.num_comp + i]);
                    match a.name.as_str() {
                        "position" => put(sub(v.p, center)),
                        "normal" if a.num_comp == 3 => put(turn_normal([of(0), of(1), of(2)])),
                        "tangent" if a.num_comp >= 3 => {
                            put(turn([of(0), of(1), of(2)]));
                            if let Some(w) = vals.get_mut(3) {
                                let side = if *w < 0.0 { -1.0 } else { 1.0 };
                                *w = if mirrored { -side } else { side };
                            }
                        }
                        _ => {}
                    }
                    mine.push(push_value(a, ai, &vals, &mut values));
                }
                ids.push(mine);
            }
            for f in faces {
                let f = if mirrored { [f[0], f[2], f[1]] } else { f };
                for i in f {
                    for (l, v) in lists.iter_mut().zip(&ids[i]) {
                        l.push(*v);
                    }
                }
            }
        }
        if lists.iter().all(|l| l.is_empty()) {
            continue;
        }
        out.submeshes.push(RawSubMesh {
            indices: used
                .iter()
                .map(|u| raw.attrs[*u].name.clone())
                .zip(lists)
                .collect(),
            extra: raw.submeshes[*si].extra.clone(),
        });
        materials.push(material.clone());
    }
    if out.submeshes.is_empty() {
        return Err("only slivers of it are inside, so it was left out".into());
    }
    out.attrs.retain(|a| !a.is_empty());
    out.check()?;
    Ok(Piece {
        name: leaf(&m.node_path).to_string(),
        mesh: out,
        materials,
        gear: false,
    })
}

// ---- Keeping clips on disk ----

#[derive(Serialize, Deserialize)]
struct StoredPiece {
    name: String,
    mesh: String,
    materials: Vec<String>,
    gear: bool,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    name: String,
    file: PathBuf,
    region: Region,
    cut_sides: [bool; 6],
    center: [f64; 3],
    lo: [f64; 3],
    hi: [f64; 3],
    whole: Vec<usize>,
    gear: Vec<usize>,
    lods: Vec<Vec<StoredPiece>>,
    notes: Vec<String>,
}

impl Clip {
    /// Write it into the new folder `dir`.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut lods = Vec::new();
        for (l, lod) in self.lods.iter().enumerate() {
            let mut list = Vec::new();
            for (i, p) in lod.pieces.iter().enumerate() {
                let mesh = format!("{l}_{i}.msh");
                let (text, blob) = p.mesh.write();
                std::fs::write(dir.join(&mesh), text)?;
                std::fs::write(dir.join(format!("{mesh}.blob")), blob)?;
                list.push(StoredPiece {
                    name: p.name.clone(),
                    mesh,
                    materials: p.materials.clone(),
                    gear: p.gear,
                });
            }
            lods.push(list);
        }
        std::fs::write(dir.join("source.mdl"), &self.source)?;
        for (name, shape) in [("shape", &self.shape), ("gear", &self.gear_shape)] {
            let b: Vec<u8> = shape
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            std::fs::write(dir.join(format!("{name}.bin")), b)?;
        }
        // Last: a folder without it is one that wasn't finished.
        let json = serde_json::to_string_pretty(&Stored {
            name: self.name.clone(),
            file: self.file.clone(),
            region: self.region,
            cut_sides: self.cut_sides,
            center: self.center,
            lo: self.lo,
            hi: self.hi,
            whole: self.whole.clone(),
            gear: self.gear.clone(),
            lods,
            notes: self.notes.clone(),
        })?;
        std::fs::write(dir.join("clip.json"), json)
    }

    pub fn load(dir: &Path) -> Result<Clip, String> {
        let read = |f: &str| std::fs::read(dir.join(f)).map_err(|e| format!("{f}: {e}"));
        let text =
            |f: &str| read(f).and_then(|b| String::from_utf8(b).map_err(|e| format!("{f}: {e}")));
        let s: Stored = serde_json::from_str(&text("clip.json")?).map_err(|e| e.to_string())?;
        let mut lods = Vec::new();
        for l in s.lods {
            let mut pieces = Vec::new();
            for p in l {
                let mesh = RawMesh::read(&text(&p.mesh)?, &read(&format!("{}.blob", p.mesh))?)?;
                pieces.push(Piece {
                    name: p.name,
                    mesh,
                    materials: p.materials,
                    gear: p.gear,
                });
            }
            lods.push(ClipLod { pieces });
        }
        let shape = |f: &str| -> Result<Vec<[f32; 3]>, String> {
            let floats: Vec<f32> = read(f)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            Ok(floats.as_chunks::<3>().0.to_vec())
        };
        Ok(Clip {
            name: s.name,
            file: s.file,
            source: text("source.mdl")?,
            region: s.region,
            cut_sides: s.cut_sides,
            center: s.center,
            lo: s.lo,
            hi: s.hi,
            whole: s.whole,
            gear: s.gear,
            lods,
            shape: shape("shape.bin")?,
            gear_shape: shape("gear.bin")?,
            notes: s.notes,
        })
    }
}

// ---- Cutting ----

/// A mesh without the values that no triangle uses any more.
fn compact(raw: &RawMesh) -> RawMesh {
    let mut out = raw.clone();
    for a in &mut out.attrs {
        // Lists that aren't there go by the positions' numbers, so those stay.
        if raw.submeshes.iter().any(|s| s.get(&a.name).is_none()) {
            return raw.clone();
        }
        let mut new = vec![u32::MAX; a.len()];
        let mut data = Vec::new();
        for i in out
            .submeshes
            .iter_mut()
            .filter_map(|s| s.get_mut(&a.name))
            .flatten()
        {
            let old = *i as usize;
            if new[old] == u32::MAX {
                new[old] = (data.len() / a.num_comp) as u32;
                data.extend_from_slice(&a.data[old * a.num_comp..(old + 1) * a.num_comp]);
            }
            *i = new[old];
        }
        a.data = data;
    }
    out
}

/// The meshes of one LOD with everything inside `region` gone, by their place in
/// `list`. `skip` are nodes that go as a whole.
fn hollow(
    list: &[NodeMesh],
    region: &Region,
    choices: &Choices,
    skip: &[bool],
) -> Result<Vec<(usize, RawMesh)>, String> {
    let region = region.off_corners(list);
    let (cuts, seams) = carve_all(list, &region, |m, si| {
        !skip[m.node] && ticked(choices, &m.key(si))
    });
    let mut out: BTreeMap<usize, RawMesh> = BTreeMap::new();
    let mut new = NewValues::default();
    for (mi, si, c) in &cuts {
        let m = &list[*mi];
        let inv = invert(&m.world).ok_or("a node is scaled to nothing")?;
        let raw = out.entry(*mi).or_insert_with(|| m.raw.as_ref().clone());
        stitch(raw, *si, &m.corners()[*si], &inv, c, &seams, new.of(*mi));
        // The game may not like a part without triangles: leave one with no area.
        for (_, ix) in &mut raw.submeshes[*si].indices {
            if ix.is_empty() {
                ix.extend([0, 0, 0]);
            }
        }
    }
    Ok(out.into_iter().map(|(i, r)| (i, compact(&r))).collect())
}

/// One LOD's meshes as seen from a frame of its own: `frame` moves model space
/// into it.
fn framed(list: &[NodeMesh], frame: &[f64; 16]) -> Result<Vec<NodeMesh>, String> {
    list.iter()
        .map(|m| {
            NodeMesh::new(
                m.node,
                m.node_path.clone(),
                m.mesh.clone(),
                m.file.clone(),
                mat_mul(frame, &m.world),
                m.raw.clone(),
                m.materials.clone(),
            )
        })
        .collect()
}

/// What a cut does to the LOD on screen.
#[derive(Debug, Clone, Default)]
pub struct Hollowed {
    /// Changed meshes, by their place in the LOD's list.
    pub meshes: Vec<(usize, RawMesh)>,
    /// Nodes that go as a whole.
    pub gone: Vec<bool>,
}

/// Where a box to cut away sits: a region in a frame of its own, and the matrix
/// from there into model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub region: Region,
    pub place: [f64; 16],
}

/// Work out one LOD with the box cut out of it, for the preview or for writing.
pub fn hollowed(
    mdl: &Mdl,
    lod: usize,
    list: &[NodeMesh],
    cut: &Placed,
    choices: &Choices,
) -> Result<Hollowed, String> {
    let moved;
    let list = if cut.place == IDENTITY {
        list
    } else {
        let frame = invert(&cut.place).ok_or("the piece is scaled to nothing")?;
        moved = framed(list, &frame)?;
        &moved
    };
    let gone = whole_nodes(mdl, lod, list, &cut.region, choices);
    Ok(Hollowed {
        meshes: hollow(list, &cut.region, choices, &gone)?,
        gone,
    })
}

/// The parts a placed box reaches in one LOD.
pub fn reached(list: &[NodeMesh], cut: &Placed, choices: &Choices) -> Result<Vec<Reached>, String> {
    let frame = invert(&cut.place).ok_or("the piece is scaled to nothing")?;
    Ok(survey(&framed(list, &frame)?, &cut.region, choices).parts)
}

/// Light sources that sit inside the box but not on one of the `whole` nodes: their
/// place in the list, and where they are.
fn loose_lights(mdl: &Mdl, cut: &Placed, whole: &BTreeSet<String>) -> Vec<(usize, [f64; 16])> {
    let Some(frame) = invert(&cut.place) else {
        return Vec::new();
    };
    let Some(block) = lights_of(mdl) else {
        return Vec::new();
    };
    let nodes = mdl.nodes(0);
    let mut out = Vec::new();
    for (i, l) in block
        .get_table("lights")
        .into_iter()
        .flat_map(Table::array)
        .enumerate()
    {
        let Some(t) = l.as_table() else { continue };
        let on = t
            .get_str("meshId")
            .filter(|s| !s.is_empty())
            .or(block.get_str("meshId"))
            .unwrap_or_default();
        if whole.contains(on) || is_scripted(l) {
            continue;
        }
        let node = nodes
            .iter()
            .position(|n| leaf(&n.node_path) == on)
            .map_or(IDENTITY, |n| world_of(mdl, 0, n));
        let own: [f64; 16] = t
            .get_table("transf")
            .and_then(|t| t.array().map(|n| n.as_number()).collect::<Option<Vec<_>>>())
            .and_then(|v| v.try_into().ok())
            .unwrap_or(IDENTITY);
        let world = mat_mul(&node, &own);
        if cut
            .region
            .holds(apply(&frame, [world[12], world[13], world[14]]), 0.0)
        {
            out.push((i, world));
        }
    }
    out
}

fn lights_of(mdl: &Mdl) -> Option<&Table> {
    mdl.table()
        .get_table("metadata")?
        .get_table("lightSourceList")
}

/// The model's text and files being worked on, before they become a [`Change`].
struct Work<'a> {
    dir: &'a Path,
    /// Folder of the model in the mod, and the model itself.
    folder: String,
    at: Resolved,
    stem: String,
    mdl: Mdl,
    files: Vec<(PathBuf, Vec<u8>)>,
    notes: BTreeSet<String>,
}

impl<'a> Work<'a> {
    fn new(ws: &Workspace, file: &'a Path, at: &Resolved, mdl: &Mdl) -> Result<Work<'a>, String> {
        if !ws.is_current(&at.scope) {
            return Err("this model isn't in the open mod".into());
        }
        Ok(Work {
            dir: file.parent().ok_or("the model has no folder")?,
            folder: at
                .content_path
                .rsplit_once('/')
                .map_or(String::new(), |(d, _)| format!("{d}/")),
            at: Resolved {
                scope: Scope::Current,
                content_path: at.content_path.clone(),
            },
            stem: short_stem(
                &file
                    .file_stem()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
            ),
            mdl: mdl.clone(),
            files: Vec::new(),
            notes: BTreeSet::new(),
        })
    }

    fn take(&mut self, text: String) -> Result<(), String> {
        self.mdl = Mdl::parse(text).map_err(|e| {
            format!("the edit would have broken the model file, so nothing was changed ({e})")
        })?;
        Ok(())
    }

    /// New mesh files called `<short model name>_<word><n>_<i>.msh`; returns what the
    /// model calls each.
    fn add_meshes(&mut self, word: &str, meshes: &[RawMesh]) -> Result<Vec<String>, String> {
        let name = |n: usize, i: usize| format!("msh/{}_{word}{n}_{i}.msh", self.stem);
        let n = free_name(self.dir, |n| {
            (0..meshes.len().max(1)).map(|i| name(n, i)).collect()
        });
        let mut refs = Vec::new();
        for (i, m) in meshes.iter().enumerate() {
            m.check().map_err(|e| {
                format!("a cut mesh came out wrong ({e}), so nothing was written. Please send me the crash log")
            })?;
            let (text, blob) = m.write();
            let f = self.dir.join(name(n, i));
            self.files
                .push((PathBuf::from(msh::blob_path(&f.to_string_lossy())), blob));
            self.files.push((f, text.into_bytes()));
            let to = Resolved {
                scope: Scope::Current,
                content_path: format!("{}{}", self.folder, name(n, i)),
            };
            refs.push(reference_to(&self.at, &to));
        }
        Ok(refs)
    }

    /// Cut the box out of these LODs. Returns how many of them it changed.
    fn hollow(
        &mut self,
        model: &CutModel,
        lods: &[usize],
        cut: &Placed,
        choices: &Choices,
    ) -> Result<usize, String> {
        let mut meshes: Vec<RawMesh> = Vec::new();
        let mut uses = Vec::new();
        let mut targets = Vec::new();
        let mut changed = BTreeSet::new();
        let mut gone0 = BTreeSet::new();
        for &lod in lods {
            let Some(list) = model.lods.get(lod) else {
                continue;
            };
            let h = hollowed(&self.mdl, lod, list, cut, choices)?;
            if lod == 0 {
                let nodes = self.mdl.nodes(0);
                gone0 = (0..nodes.len())
                    .filter(|i| h.gone[*i])
                    .map(|i| leaf(&nodes[i].node_path).to_string())
                    .collect();
            }
            for node in topmost(&self.mdl, lod, &h.gone) {
                targets.push(Target { lod, node });
                changed.insert(lod);
            }
            for (mi, raw) in h.meshes {
                // LODs often share a mesh.
                let id = meshes.iter().position(|m| *m == raw).unwrap_or_else(|| {
                    meshes.push(raw);
                    meshes.len() - 1
                });
                uses.push((lod, list[mi].node, id));
                changed.insert(lod);
            }
        }
        // By their place in the list, so before anything else moves it.
        let lights: Vec<usize> = if lods.contains(&0) {
            loose_lights(&self.mdl, cut, &gone0)
                .into_iter()
                .map(|(i, _)| i)
                .collect()
        } else {
            Vec::new()
        };
        if !lights.is_empty() {
            let src = &self.mdl.file.src;
            let mut e = Edits::new();
            let list = lights_of(&self.mdl).and_then(|b| b.get_table("lights"));
            for (i, l) in list.into_iter().flat_map(Table::array).enumerate() {
                if lights.contains(&i) {
                    mdl_edit::remove_entry(&mut e, src, l.span.start, l.span.end);
                }
            }
            let text = e.apply(src).map_err(|e| e.to_string())?;
            self.take(text)?;
            self.notes.insert(format!(
                "Took out {} inside the box.",
                plural(lights.len(), "light source")
            ));
        }
        if !uses.is_empty() {
            let refs = self.add_meshes("c", &meshes)?;
            let edits: Vec<NodeMeshEdit> = uses
                .into_iter()
                .map(|(lod, node, id)| NodeMeshEdit {
                    lod,
                    node,
                    mesh: refs[id].clone(),
                    add_material: None,
                })
                .collect();
            let text = mdl_edit::set_node_meshes(&self.mdl, &edits).map_err(|e| e.to_string())?;
            self.take(text)?;
        }
        if !targets.is_empty() {
            let c = parts::remove_parts(
                &self.mdl,
                &targets,
                RemoveOptions {
                    with_children: true,
                    lights_and_labels: true,
                },
            )?;
            self.notes.extend(c.notes);
            self.take(c.text)?;
        }
        Ok(changed.len())
    }

    fn done(mut self, what: String) -> Result<Change, String> {
        if let Some(mdl) = running::free_doors(&self.mdl)? {
            self.mdl = mdl;
            self.notes.insert(DOORS_NOTE.into());
        }
        Ok(Change {
            text: self.mdl.file.src.clone(),
            files: self.files,
            what,
            notes: self.notes.into_iter().collect(),
            ..Default::default()
        })
    }
}

/// Take what is inside `region` out of these LODs.
#[allow(clippy::too_many_arguments)]
pub fn cut(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    model: &CutModel,
    lods: &[usize],
    region: &Region,
    choices: &Choices,
) -> Result<Change, String> {
    let mut w = Work::new(ws, file, at, mdl)?;
    let cut = Placed {
        region: *region,
        place: IDENTITY,
    };
    let n = w.hollow(model, lods, &cut, choices)?;
    if n == 0 {
        return Err("nothing that's ticked is inside the box".into());
    }
    let what = format!("Cut a piece out of {} ({})", w.stem, plural(n, "LOD"));
    w.done(what)
}

// ---- Pasting ----

/// Where a clip goes: its middle, how it is turned, and its size along its own axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub to: [f64; 3],
    pub turn_deg: [f64; 3],
    pub scale: [f64; 3],
}

impl Spot {
    /// Where the clip was taken from.
    pub fn of(clip: &Clip) -> Spot {
        Spot {
            to: clip.center,
            turn_deg: [0.0; 3],
            scale: [1.0; 3],
        }
    }

    /// From the clip's own middle into model space.
    pub fn matrix(&self) -> [f64; 16] {
        Trs {
            translate: self.to,
            rotate_deg: self.turn_deg,
            scale: self.scale,
        }
        .to_matrix()
    }

    /// Its front points to the back of the vehicle.
    fn turned_round(&self) -> bool {
        self.matrix()[0] < -0.7 * self.scale[0]
    }
}

/// From where to where a clip at `spot` reaches along the vehicle.
pub fn reach(clip: &Clip, spot: &Spot) -> (f64, f64) {
    let m = spot.matrix();
    let half: f64 = (0..3).map(|c| (m[c * 4] * clip.hi[c]).abs()).sum();
    (m[12] - half, m[12] + half)
}

/// The box to cut away for a clip at `spot`. It ends exactly where the clip was cut
/// off, and goes `room` metres further where the clip ended by itself, so that a
/// slightly larger body leaves no rim.
pub fn cut_out_box(clip: &Clip, spot: &Spot, room: f64) -> Placed {
    let mut r = Region {
        lo: clip.lo,
        hi: clip.hi,
    };
    for k in 0..3 {
        let room = room / spot.scale[k].abs().max(1e-6);
        if !clip.cut_sides[k * 2] {
            r.lo[k] -= room;
        }
        if !clip.cut_sides[k * 2 + 1] {
            r.hi[k] += room;
        }
    }
    Placed {
        region: r,
        place: spot.matrix(),
    }
}

pub struct PasteSpec<'a> {
    pub clip: &'a Clip,
    pub spot: Spot,
    /// Name of the node to attach it to; empty for the LOD's root.
    pub parent: String,
    pub lods: Vec<usize>,
    /// Cut away what is in its place first: how far past its own ends, and which
    /// parts to cut through.
    pub cut_out: Option<(f64, Choices)>,
    pub lights: bool,
    /// The model keeps its own bogies and wheels, so leave the clip's out. Those that
    /// were cut out of this model come back all the same.
    pub own_gear: bool,
}

/// The parts of the clip (nodes of its LOD 0) whose empty node is still in a LOD of
/// the model, as when they were cut out of it: metadata names them. By that node's
/// index in the model.
fn husks(source: &Mdl, wanted: &[usize], mdl: &Mdl, lod: usize) -> Vec<(usize, usize)> {
    fn draws(mdl: &Mdl, lod: usize, i: usize) -> bool {
        let below: BTreeSet<usize> = subtree(&mdl.nodes(lod), i).into_iter().collect();
        mdl.placed_nodes(lod)
            .iter()
            .any(|n| below.contains(&n.node))
    }
    let from = source.nodes(0);
    let there = mdl.nodes(lod);
    wanted
        .iter()
        .filter_map(|&w| {
            let name = leaf(&from[w].node_path);
            let want = without_lod(name);
            let i = there
                .iter()
                .position(|n| n.parent.is_some() && without_lod(leaf(&n.node_path)) == want)?;
            (draws(source, 0, w) && !draws(mdl, lod, i)).then_some((w, i))
        })
        .collect()
}

/// Whether the clip's bogies and wheels would take the place of ones that were cut
/// out of this model.
pub fn gear_returns(clip: &Clip, mdl: &Mdl) -> bool {
    Mdl::parse(clip.source.clone()).is_ok_and(|s| !husks(&s, &clip.gear, mdl, 0).is_empty())
}

/// Put a clip onto the model.
pub fn paste(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    model: &CutModel,
    spec: &PasteSpec,
) -> Result<Change, String> {
    let clip = spec.clip;
    if spec.lods.is_empty() {
        return Err("pick at least one LOD to paste it into".into());
    }
    if spec.spot.scale.iter().any(|s| *s <= 0.0) {
        return Err("the size has to be more than nothing".into());
    }
    let source = Mdl::parse(clip.source.clone()).map_err(|e| e.to_string())?;
    let source_at = ModelLocation::find(ws, &clip.file).at.ok_or_else(|| {
        format!(
            "the model it was copied from, {}, isn't in the game or in a mod the editor knows. Add its folder in Settings",
            clip.file.display()
        )
    })?;
    let from = SourceModel {
        file: &clip.file,
        at: &source_at,
        mdl: &source,
    };
    let mut w = Work::new(ws, file, at, mdl)?;
    if let Some((room, choices)) = &spec.cut_out {
        let b = cut_out_box(clip, &spec.spot, *room);
        if w.hollow(model, &spec.lods, &b, choices)? == 0 {
            w.notes
                .insert("There was nothing in its place to cut away.".into());
        }
    }

    // A bogie that was cut out left an empty node that the metadata still names. The
    // new one takes that node's place and name, so its wheels turn again.
    let mut back: BTreeMap<usize, String> = BTreeMap::new();
    let mut left: BTreeSet<usize> = BTreeSet::new();
    let mut e = Edits::new();
    for &lod in &spec.lods {
        let nodes = w.mdl.nodes(lod);
        let tables = lod_node_tables(&w.mdl, lod);
        for (wanted, i) in husks(&source, &clip.whole, &w.mdl, lod) {
            let up = nodes[i].parent.unwrap_or(0);
            let parent = if nodes[up].parent.is_some() {
                leaf(&nodes[up].node_path).to_string()
            } else {
                String::new()
            };
            back.entry(wanted).or_insert(parent);
            let span = tables[i].span;
            mdl_edit::remove_entry(&mut e, &w.mdl.file.src, span.start, span.end);
            if lod == 0 {
                left.extend(subtree(&nodes, i));
            }
        }
    }
    if !back.is_empty() {
        crate::tilt::renumber(&w.mdl, &mut e, &|i| {
            (!left.contains(&i)).then(|| i - left.range(..i).count())
        });
        let text = e.apply(&w.mdl.file.src).map_err(|e| e.to_string())?;
        w.take(text)?;
    }
    let leave = |gear: bool| gear && spec.own_gear;
    let whole: Vec<usize> = clip
        .whole
        .iter()
        .copied()
        .filter(|i| back.contains_key(i) || !leave(clip.gear.contains(i)))
        .collect();

    // One group node holds all of it, so it can be moved or removed as one.
    let mut taken: BTreeSet<String> = (0..w.mdl.lods().len())
        .flat_map(|l| w.mdl.nodes(l))
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let mut fresh = |base: &str| -> String {
        let n = (1..)
            .map(|i| match i {
                1 => base.to_string(),
                i => format!("{base}_{i}"),
            })
            .find(|n| !taken.contains(n))
            .expect("there is always a free number");
        taken.insert(n.clone());
        n
    };
    let group = fresh(&format!("{}_piece", clip.name));
    let mut re = Repath {
        ws,
        from: &from,
        to: w.at.clone(),
        mods: BTreeSet::new(),
        missing: BTreeSet::new(),
    };
    let last = clip.lods.len().saturating_sub(1);
    let no_scale = Spot {
        scale: [1.0; 3],
        ..spec.spot
    }
    .matrix();

    let mut meshes: Vec<RawMesh> = Vec::new();
    // Which mesh each piece of the clip's LODs became.
    let mut ids: HashMap<(usize, usize), usize> = HashMap::new();
    for &lod in &spec.lods {
        let cl = lod.min(last);
        for (i, p) in clip.lods[cl].pieces.iter().enumerate() {
            if leave(p.gear) {
                continue;
            }
            ids.entry((cl, i)).or_insert_with(|| {
                let m = scaled(&p.mesh, spec.spot.scale);
                meshes.iter().position(|o| *o == m).unwrap_or_else(|| {
                    meshes.push(m);
                    meshes.len() - 1
                })
            });
        }
    }
    let refs = if meshes.is_empty() {
        Vec::new()
    } else {
        w.add_meshes("p", &meshes)?
    };

    let mut names: HashMap<(String, usize), String> = HashMap::new();
    let mut new: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    let mut here = Vec::new();
    for &lod in &spec.lods {
        let cl = lod.min(last);
        let there = w.mdl.nodes(lod);
        let whole = whole.iter().any(|i| twin(&source, 0, *i, cl).is_some());
        let pieces = || {
            let all = clip.lods[cl].pieces.iter().enumerate();
            all.filter(|(_, p)| !leave(p.gear))
        };
        if there.is_empty() || (pieces().next().is_none() && !whole) {
            w.notes.insert(format!("LOD {lod} got nothing."));
            continue;
        }
        let parent = if spec.parent.is_empty() {
            0
        } else {
            let want = without_lod(&spec.parent);
            let find = |f: &dyn Fn(&str) -> bool| there.iter().position(|n| f(leaf(&n.node_path)));
            find(&|n| n == spec.parent)
                .or_else(|| find(&|n| without_lod(n) == want))
                .unwrap_or_else(|| {
                    w.notes.insert(format!(
                        "LOD {lod} has no \"{}\", so there the piece is attached to the root.",
                        spec.parent
                    ));
                    0
                })
        };
        let inv = invert(&world_of(&w.mdl, lod, parent))
            .ok_or_else(|| format!("\"{}\" is scaled to nothing", spec.parent))?;
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut children = Vec::new();
        for (i, p) in pieces() {
            let base = if p.name.starts_with('#') || p.name.is_empty() {
                "body".to_string()
            } else {
                p.name.clone()
            };
            // The same part has the same name in every LOD.
            let key = without_lod(&base);
            let n = seen.entry(key.clone()).or_default();
            *n += 1;
            let name = names
                .entry((key, *n))
                .or_insert_with(|| fresh(&format!("{base}_piece")))
                .clone();
            let mats: Vec<String> = p
                .materials
                .iter()
                .map(|m| re.path(m).map(|m| quote(&m)))
                .collect::<Result<_, _>>()?;
            children.push(format!(
                "{{ name = {}, mesh = {}, materials = {{ {} }} }}",
                quote(&name),
                quote(&refs[ids[&(cl, i)]]),
                mats.join(", ")
            ));
        }
        new.entry((lod, parent)).or_default().push(format!(
            "{{ name = {}, transf = {}, children = {{ {} }} }}",
            quote(&group),
            mat_lua(&mat_mul(&inv, &no_scale)),
            children.join(", ")
        ));
        here.push(lod);
    }
    if here.is_empty() {
        return Err("there's nothing in the clipboard's piece for these LODs".into());
    }
    let mut e = Edits::new();
    insert_children(&mut e, &w.mdl, new)?;
    let text = e.apply(&w.mdl.file.src).map_err(|e| e.to_string())?;
    w.take(text)?;

    // Whole parts, each into the LODs that have it.
    let mut place = spec.spot.matrix();
    let c = apply(&place, clip.center.map(|v| -v));
    place[12..15].copy_from_slice(&c);
    let mut by_lods: BTreeMap<(Vec<usize>, String), Vec<usize>> = BTreeMap::new();
    for &i in &whole {
        let lods: Vec<usize> = here
            .iter()
            .copied()
            .filter(|l| twin(&source, 0, i, (*l).min(last)).is_some())
            .collect();
        if !lods.is_empty() {
            let parent = back.get(&i).unwrap_or(&group).clone();
            by_lods.entry((lods, parent)).or_default().push(i);
        }
    }
    let mut mods = std::mem::take(&mut re.mods);
    for ((lods, parent), nodes) in by_lods {
        let c = parts::add_parts(
            ws,
            &w.at,
            &w.mdl,
            &AddSpec {
                from: SourceModel { ..from },
                nodes,
                with_children: true,
                lods,
                copies: vec![parts::Copy {
                    place,
                    parent,
                    other_end: spec.spot.turned_round(),
                    other_side: false,
                    always_shown: false,
                }],
                lights: spec.lights,
            },
        )?;
        // It words this for the parts alone; it's said below for everything.
        w.notes.extend(
            c.notes
                .into_iter()
                .filter(|n| !n.contains("(added to mod.json)") && !n.contains("bounding box")),
        );
        mods.extend(c.mods);
        w.take(c.text)?;
    }

    if let Some(mdl) = running::out_of_pieces(&w.mdl)? {
        w.mdl = mdl;
    }

    // Lights on the meshes that were cut through.
    if spec.lights {
        let nodes = source.nodes(0);
        let whole: BTreeSet<String> = clip
            .whole
            .iter()
            .flat_map(|i| subtree(&nodes, *i))
            .map(|i| leaf(&nodes[i].node_path).to_string())
            .collect();
        let cut = Placed {
            region: clip.region,
            place: IDENTITY,
        };
        let found = loose_lights(&source, &cut, &whole);
        let src = &source.file.src;
        let mut texts = Vec::new();
        let list = lights_of(&source).and_then(|b| b.get_table("lights"));
        for (i, l) in list.into_iter().flat_map(Table::array).enumerate() {
            let Some((_, world)) = found.iter().find(|(n, _)| *n == i) else {
                continue;
            };
            let mut m = *world;
            for k in 0..3 {
                m[12 + k] = (m[12 + k] - clip.center[k]) * spec.spot.scale[k];
            }
            let mut e = Edits::new();
            re.strings(l, &mut e)?;
            set_field(&mut e, src, l, "meshId", &quote(&group));
            set_field(&mut e, src, l, "transf", &mat_lua(&m));
            texts.push(edited(src, l.span, &e)?);
        }
        if !texts.is_empty() {
            let mut e = Edits::new();
            insert_lights(&mut e, &w.mdl, &texts);
            let text = e.apply(&w.mdl.file.src).map_err(|e| e.to_string())?;
            w.take(text)?;
            w.notes.insert(format!(
                "Brought {} along with the body.",
                plural(texts.len(), "light source")
            ));
        }
    }
    mods.extend(std::mem::take(&mut re.mods));
    for m in &re.missing {
        // Without the game folder its own files can't be looked up, which is no news.
        if ws.base_content.is_none() && m.starts_with("::/") {
            continue;
        }
        w.notes
            .insert(format!("\"{m}\" wasn't found, so check that path."));
    }

    // Keep the bounding box around it, or it vanishes at the screen edge.
    if let Some((mut lo, mut hi)) = w.mdl.bounding_box() {
        let was = (lo, hi);
        let m = spec.spot.matrix();
        for i in 0..8 {
            let c = [0, 1, 2].map(|k| {
                if i >> k & 1 == 0 {
                    clip.lo[k]
                } else {
                    clip.hi[k]
                }
            });
            let p = apply(&m, c);
            for k in 0..3 {
                lo[k] = lo[k].min((p[k] * 1000.0).floor() / 1000.0);
                hi[k] = hi[k].max((p[k] * 1000.0).ceil() / 1000.0);
            }
        }
        if (lo, hi) != was {
            let text = set_bounding_box(&w.mdl, lo, hi).map_err(|e| e.to_string())?;
            w.take(text)?;
        }
    }
    let mod_files = dependencies(ws, &mods, &mut w.notes)?;
    let what = format!("Pasted a piece of {} into {}", clip.name, w.stem);
    let mut change = w.done(what)?;
    change.mod_files = mod_files;
    change.mods = mods;
    change.tops = vec![group];
    Ok(change)
}

/// A mesh made larger or smaller along each axis.
fn scaled(m: &RawMesh, s: [f64; 3]) -> RawMesh {
    let mut out = m.clone();
    if s == [1.0; 3] {
        return out;
    }
    for a in &mut out.attrs {
        // Surfaces lean the other way from how they are stretched.
        let by = match a.name.as_str() {
            "position" => s,
            "normal" => s.map(|v| 1.0 / v),
            "tangent" => s,
            _ => continue,
        };
        let n = a.num_comp;
        if n < 3 {
            continue;
        }
        for v in a.data.chunks_exact_mut(n) {
            let mut p = [0, 1, 2].map(|k| f64::from(v[k]) * by[k]);
            if a.name != "position" {
                p = unit(p);
            }
            for k in 0..3 {
                v[k] = p[k] as f32;
            }
        }
    }
    out
}
