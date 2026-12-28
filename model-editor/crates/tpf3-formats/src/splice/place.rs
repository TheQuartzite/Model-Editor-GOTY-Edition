//! Taking hold of one part of a vehicle, such as a door, a window or a bogie, and
//! putting it somewhere else on it, or a copy of it.
//!
//! What was clicked is one of three things ([`Grip`]):
//!
//! - **a part of its own** in the model's file. Its node is moved, so it keeps its
//!   mesh, name, animations, lights, wheels and axles.
//! - **a piece of a larger mesh** that isn't joined to the rest of it, such as one
//!   pane of a mesh that holds them all.
//! - **an area of the body**, where what was clicked is of one piece with it.
//!
//! A door sits in an opening and a window in a frame, and where they go there is
//! neither. So by default the bodyside round them goes along, and what is in the new
//! place comes back to fill the old one ([`Placing::swap`]). Both are cut to the same
//! box, which leaves no hole. The triangles stay in the meshes they are part of, with
//! their material: each mesh this changes becomes a new file.

use super::kinds::{self, Kind};
use super::*;
use crate::mdl::NodeInfo;
use crate::mdl_edit::num;
use crate::parts::loose_pieces;
use crate::tilt::ATTACHED;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    Part,
    Piece,
    Area,
}

/// What was taken hold of, in LOD 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub grip: Grip,
    pub kind: Kind,
    /// In plain words.
    pub name: String,
    /// The node that holds all of it.
    pub node: Option<usize>,
    /// The part it is a piece of.
    pub part: Option<PartKey>,
    /// The box round it.
    pub region: Region,
}

/// How long one of them can be, and how far it can reach across the vehicle, before
/// it has to be more than one.
fn largest(kind: Kind) -> [f64; 2] {
    match kind {
        Kind::Doors => [2.6, 0.7],
        Kind::Windows => [4.0, f64::INFINITY],
        Kind::Bogies => [6.0, f64::INFINITY],
        _ => [4.0, f64::INFINITY],
    }
}

/// Take hold of what the triangle at `point` belongs to.
pub fn hold(
    mdl: &Mdl,
    list: &[NodeMesh],
    node: usize,
    submesh: usize,
    triangle: usize,
    point: [f64; 3],
) -> Option<Held> {
    let nodes = mdl.nodes(0);
    let kinds = kinds::of_nodes(mdl, 0, list);
    let gear = running_gear(mdl, 0, list);
    let bounds = Region::round(list.iter().flat_map(|m| m.corners()).flatten())?;
    let mesh = list.iter().find(|m| m.node == node)?;
    let around = |i: usize| {
        let below: BTreeSet<usize> = subtree(&nodes, i).into_iter().collect();
        let all = list.iter().filter(|m| below.contains(&m.node));
        Region::round(all.flat_map(|m| m.corners()).flatten())
    };
    let kind = kinds[node];
    let single = |r: &Region| {
        let [long, wide] = largest(kind);
        let size = [0, 1].map(|k| r.hi[k] - r.lo[k]);
        size[0] <= long.min((bounds.hi[0] - bounds.lo[0]) * 0.6) && size[1] <= wide
    };
    let held = |grip, name: &str, node, part, region| Held {
        grip,
        kind,
        name: kinds::plain(name),
        node,
        part,
        region,
    };
    // Panes or lamps far apart are several, though one node draws them.
    let spread = |i: usize| {
        let below: BTreeSet<usize> = subtree(&nodes, i).into_iter().collect();
        let all = list.iter().filter(|m| below.contains(&m.node));
        let mut spans: Vec<[f64; 2]> = all
            .flat_map(|m| m.corners())
            .flat_map(|c| c.as_chunks::<3>().0)
            .filter(|t| !is_point(t))
            .map(|t| {
                let x = t.map(|p| p[0]);
                [x[0].min(x[1]).min(x[2]), x[0].max(x[1]).max(x[2])]
            })
            .collect();
        spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut end = f64::INFINITY;
        spans.iter().any(|s| {
            let gap = s[0] - end > 0.25;
            end = if end.is_finite() { end.max(s[1]) } else { s[1] };
            gap
        })
    };
    if nodes[node].parent.is_some() {
        let one = |r: &Region| gear[node] || (single(r) && !spread(node));
        if let Some(mut r) = around(node).filter(one) {
            let (mut top, mut at) = (node, node);
            while let Some(p) = nodes[at].parent.filter(|p| nodes[*p].parent.is_some()) {
                let Some(up) = around(p) else { break };
                at = p;
                if gear[node] {
                    if !gear[p] {
                        break;
                    }
                    (top, r) = (p, up);
                    continue;
                }
                if !single(&up) || spread(p) {
                    break;
                }
                // What the game moves goes as one. A group that only holds this one
                // says nothing about it.
                let same = kinds[p] == kind && kind != Kind::Other && up != r;
                if same || !nodes[p].animations.is_empty() {
                    (top, r) = (p, up);
                }
            }
            let name = leaf(&nodes[top].node_path);
            return Some(held(Grip::Part, name, Some(top), None, r));
        }
    }
    let corners = mesh.corners().get(submesh)?;
    let (ids, mut boxes) = pieces(corners);
    let r = boxes.remove(ids.get(triangle)?)?;
    // A pane and the frame round it are often apart from each other.
    let all = grown(r, &mut boxes, 0.01);
    let r = if single(&all) { all } else { r };
    let name = leaf(&mesh.node_path);
    if single(&r) {
        return Some(held(Grip::Piece, name, None, Some(mesh.key(submesh)), r));
    }
    // A window is often an opening in the body with a frame of its own inside: that
    // says how large it is.
    let mut frames: BTreeMap<u32, Region> = list
        .iter()
        .filter(|m| kinds::is_window(leaf(&m.node_path)) && !moving_node(&nodes, m.node))
        .flat_map(|m| m.corners())
        .flat_map(|c| pieces(c).1.into_values())
        .filter(|b| b.center()[1] * point[1] > 0.0)
        .zip(0..)
        .map(|(b, i)| (i, b))
        .collect();
    let clicked = frames.iter().find(|(_, b)| {
        let at = |k: usize| point[k] > b.lo[k] - 0.05 && point[k] < b.hi[k] + 0.05;
        at(0) && at(2)
    });
    let clicked = clicked.map(|(i, _)| *i);
    let frame = clicked
        .and_then(|i| frames.remove(&i))
        // Panes above each other are one window.
        .map(|r| grown(r, &mut frames, 0.08))
        .filter(|r| r.hi[0] - r.lo[0] < 4.0 && r.hi[1] - r.lo[1] < 0.6);
    if let Some(mut region) = frame {
        region.lo[1] = region.lo[1].min(point[1]);
        region.hi[1] = region.hi[1].max(point[1]);
        return Some(Held {
            kind: Kind::Windows,
            ..held(Grip::Area, "window", None, None, region)
        });
    }
    let half = [0.6, 0.15, 0.5];
    let region = Region {
        lo: [0, 1, 2].map(|k| point[k] - half[k]),
        hi: [0, 1, 2].map(|k| point[k] + half[k]),
    };
    Some(held(Grip::Area, name, None, None, region))
}

/// The loose piece each triangle belongs to, and the box round each.
fn pieces(corners: &[[f64; 3]]) -> (Vec<u32>, BTreeMap<u32, Region>) {
    let as32: Vec<[f32; 3]> = corners.iter().map(|p| p.map(|v| v as f32)).collect();
    let ids = loose_pieces(&as32);
    let mut boxes: BTreeMap<u32, Region> = BTreeMap::new();
    for (t, i) in corners.as_chunks::<3>().0.iter().zip(&ids) {
        let Some(r) = Region::round(t).filter(|_| !is_point(t)) else {
            continue;
        };
        let b = boxes.entry(*i).or_insert(r);
        *b = b.with(&r);
    }
    (ids, boxes)
}

/// The box round this one and all that touch it, one after another, or are at most
/// `above` metres over or under it. Those are taken out of `boxes`.
fn grown(mut all: Region, boxes: &mut BTreeMap<u32, Region>, above: f64) -> Region {
    loop {
        let before = boxes.len();
        boxes.retain(|_, b| {
            let gap = [0.01, 0.01, above];
            let near = |k: usize| b.lo[k] <= all.hi[k] + gap[k] && b.hi[k] >= all.lo[k] - gap[k];
            let touches = (0..3).all(near);
            if touches {
                all = all.with(b);
            }
            !touches
        });
        if boxes.len() == before {
            return all;
        }
    }
}

/// Where the parts go.
#[derive(Debug, Clone, PartialEq)]
pub struct Placing {
    /// How far the middle moves.
    pub by: [f64; 3],
    /// Turned round upright, in degrees. 180 for the other side of the vehicle.
    pub turn: f64,
    /// Leave the original where it is.
    pub copy: bool,
    /// The bodyside round it goes along, and what is in the new place fills the old
    /// one: how far round it.
    pub swap: Option<f64>,
    /// Which parts of the bodyside go along, where they differ from the usual.
    pub along: Choices,
}

impl Placing {
    pub fn stays(&self) -> bool {
        self.by == [0.0; 3] && self.turn == 0.0
    }
}

/// The box round everything that is held.
pub fn round(held: &[Held]) -> Option<Region> {
    Region::round(held.iter().flat_map(|h| [&h.region.lo, &h.region.hi]))
}

/// From where the parts are to where they go.
pub fn matrix(held: &[Held], p: &Placing) -> [f64; 16] {
    let c = round(held).map_or([0.0; 3], |r| r.center());
    let to = Trs {
        translate: [0, 1, 2].map(|k| c[k] + p.by[k]),
        rotate_deg: [0.0, 0.0, p.turn],
        scale: [1.0; 3],
    };
    mat_mul(&to.to_matrix(), &shift(c.map(|v| -v)))
}

fn shift(by: [f64; 3]) -> [f64; 16] {
    let mut m = IDENTITY;
    m[12..15].copy_from_slice(&by);
    m
}

/// It is on one side of the vehicle, so there is a bodyside round it.
pub fn at_side(held: &[Held], list: &[NodeMesh]) -> bool {
    let all = Region::round(list.iter().flat_map(|m| m.corners()).flatten());
    let (Some(all), Some(r)) = (all, round(held)) else {
        return false;
    };
    let half = (all.hi[1] - all.lo[1]) / 2.0;
    r.center()[1].abs() > half * 0.5 && !held.iter().any(|h| h.kind == Kind::Bogies)
}

/// The box that is cut: round what is held, and through the whole bodyside if that
/// goes along.
pub fn cut_box(held: &[Held], swap: Option<f64>, list: &[NodeMesh]) -> Option<Region> {
    let mut r = round(held)?;
    let Some(room) = swap else {
        for k in 0..3 {
            r.lo[k] -= 0.002;
            r.hi[k] += 0.002;
        }
        return Some(r);
    };
    let all = Region::round(list.iter().flat_map(|m| m.corners()).flatten())?;
    for k in [0, 2] {
        r.lo[k] -= room;
        r.hi[k] += room;
    }
    if r.center()[1] > 0.0 {
        r.lo[1] -= 0.06;
        r.hi[1] = all.hi[1].max(r.hi[1]) + 0.05;
    } else {
        r.hi[1] += 0.06;
        r.lo[1] = all.lo[1].min(r.lo[1]) - 0.05;
    }
    Some(r)
}

/// The other half of a swap: a box, seen from `frame`, and what brings what is in it
/// from there to where it fills the gap.
struct Back {
    frame: [f64; 16],
    region: Region,
    to: [f64; 16],
}

/// What comes back when the box `a` moves by `m`.
fn back(a: &Region, p: &Placing, m: &[f64; 16]) -> Result<Back, String> {
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|i| [0, 1, 2].map(|k| if i >> k & 1 == 0 { a.lo[k] } else { a.hi[k] }))
        .map(|c| apply(m, c))
        .collect();
    let b = Region::round(&corners).ok_or("it has no size")?;
    let over = (0..3).all(|k| b.lo[k] < a.hi[k] - 1e-6 && b.hi[k] > a.lo[k] + 1e-6);
    if !over {
        let frame = invert(m).ok_or("it is scaled to nothing")?;
        return Ok(Back {
            frame,
            region: *a,
            to: IDENTITY,
        });
    }
    let level = p.by[1].abs() < 1e-6 && p.by[2].abs() < 1e-6 && p.turn == 0.0;
    if !level || p.copy {
        return Err("its new place overlaps the old one. Move it further away, or only along the vehicle, or don't swap the bodyside".into());
    }
    // Moved by less than its length: the strip it runs into goes to its other end.
    let long = a.hi[0] - a.lo[0];
    let mut r = *a;
    let to = if p.by[0] > 0.0 {
        (r.lo[0], r.hi[0]) = (a.hi[0], a.hi[0] + p.by[0]);
        -long
    } else {
        (r.lo[0], r.hi[0]) = (a.lo[0] + p.by[0], a.lo[0]);
        long
    };
    Ok(Back {
        frame: IDENTITY,
        region: r,
        to: shift([to, 0.0, 0.0]),
    })
}

/// One LOD with the parts in their new place.
#[derive(Debug, Clone, Default)]
pub struct Placed {
    /// Changed meshes, by their place in the LOD's list, in their node's own space.
    pub meshes: Vec<(usize, RawMesh)>,
    /// Nodes that move with all that is on them, and how.
    pub moves: Vec<(usize, [f64; 16])>,
    /// Nodes that a copy takes the place of.
    pub gone: Vec<usize>,
    /// The parts of the bodyside that the box reaches.
    pub along: Vec<Reached>,
    /// What the new place reaches but leaves as it is, such as another door, in plain
    /// words.
    pub in_the_way: BTreeSet<String>,
    /// How much surface came back to the old place.
    pub filled: bool,
}

fn moving_node(nodes: &[NodeInfo], mut i: usize) -> bool {
    while let Some(p) = nodes[i].parent {
        if !nodes[i].animations.is_empty() {
            return true;
        }
        i = p;
    }
    false
}

/// Nodes that are animated, or hang on one that is.
fn moving(mdl: &Mdl, lod: usize) -> Vec<bool> {
    let nodes = mdl.nodes(lod);
    (0..nodes.len()).map(|i| moving_node(&nodes, i)).collect()
}

/// Work out one LOD.
pub fn placed(
    mdl: &Mdl,
    lod: usize,
    list: &[NodeMesh],
    held: &[Held],
    p: &Placing,
) -> Result<Placed, String> {
    let nodes = mdl.nodes(lod);
    let m = matrix(held, p);
    let a = cut_box(held, p.swap, list).ok_or("click the part to move first")?;
    let gear = running_gear(mdl, lod, list);
    let moving = moving(mdl, lod);
    let mut out = Placed::default();
    let mut with = vec![false; nodes.len()];
    for h in held.iter().filter_map(|h| h.node) {
        // A simpler version of the model may not have it.
        if let Some(i) = twin(mdl, 0, h, lod) {
            subtree(&nodes, i).into_iter().for_each(|k| with[k] = true);
        }
    }

    // What of the rest goes along by itself.
    let own: BTreeSet<&PartKey> = held.iter().filter_map(|h| h.part.as_ref()).collect();
    let takes = |n: &NodeMesh, si: usize, inside: bool| {
        let key = n.key(si);
        if with[n.node] || gear[n.node] {
            return false;
        }
        if own.contains(&key) {
            return true;
        }
        if p.swap.is_none() {
            return false;
        }
        // Seats and tables that only reach into it stay whole. Everything else is cut
        // together, as the bodyside with its lining and frames has to be.
        let along = p.along.get(&key).copied();
        along.unwrap_or_else(|| inside || !kinds::is_furniture(leaf(&n.node_path)))
    };
    let choices = |list: &[NodeMesh], r: &Region| -> Choices {
        let mut c = Choices::new();
        for n in list {
            for (si, corners) in n.corners().iter().enumerate() {
                let inside = corners.iter().all(|p| r.holds(*p, 1e-6));
                // Named alike: one that goes along speaks for all.
                *c.entry(n.key(si)).or_default() |= takes(n, si, inside);
            }
        }
        c
    };
    let on_a = choices(list, &a);
    if p.swap.is_some() {
        out.along = survey(list, &a, &on_a)
            .parts
            .into_iter()
            .filter(|r| {
                list.iter().any(|n| {
                    (0..n.raw.submeshes.len()).any(|s| n.key(s) == r.key)
                        && !with[n.node]
                        && !gear[n.node]
                })
            })
            .collect();
    }

    // Whole nodes move as they are.
    let whole = |list: &[NodeMesh], r: &Region, c: &Choices| -> Vec<bool> {
        if p.swap.is_none() {
            return vec![false; nodes.len()];
        }
        whole_nodes(mdl, lod, list, r, c)
    };
    let whole_a = whole(list, &a, &on_a);
    let mut first = with.clone();
    for (f, w) in first.iter_mut().zip(&whole_a) {
        *f |= *w;
    }
    out.moves
        .extend(topmost(mdl, lod, &first).into_iter().map(|i| (i, m)));

    // Both boxes are cut out first, and what was in them is put back after that: one
    // triangle may reach into both.
    let own_of = |n: &NodeMesh, si: usize| own.contains(&n.key(si));
    let mut new = NewValues::default();
    let mut raws: BTreeMap<usize, RawMesh> = BTreeMap::new();
    let mut second = vec![false; nodes.len()];
    let mut returned = None;
    let mut there = Vec::new();
    if let Some(b) = p.swap.map(|_| back(&a, p, &m)).transpose()? {
        there = framed(list, &b.frame)?;
        let r = b.region.off_corners(&there);
        let mut on_b = choices(&there, &r);
        // The same surfaces, or there would be a hole in one of the two places.
        for (k, v) in &on_a {
            if *v {
                on_b.insert(k.clone(), true);
            }
        }
        second = whole(&there, &r, &on_b);
        for (s, f) in second.iter_mut().zip(&first) {
            *s &= !*f;
        }
        for n in &there {
            let loose = !moving[n.node] && kinds::is_furniture(leaf(&n.node_path));
            if loose || gear[n.node] || first[n.node] || second[n.node] {
                continue;
            }
            let left = |si: usize| moving[n.node] || on_b.get(&n.key(si)) != Some(&true);
            let reaches = (0..n.corners().len())
                .filter(|si| left(*si))
                .flat_map(|si| n.corners()[si].as_chunks::<3>().0)
                .any(|t| {
                    let middle = [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
                    !is_point(t) && r.holds(middle, 0.0)
                });
            if reaches {
                out.in_the_way.insert(kinds::plain(leaf(&n.node_path)));
            }
        }
        // It is seen from the frame, where it only has to go `to`.
        let home = mat_mul(&b.to, &b.frame);
        let tops = topmost(mdl, lod, &second);
        if p.copy {
            out.gone = tops;
        } else {
            out.filled = !tops.is_empty();
            out.moves.extend(tops.into_iter().map(|i| (i, home)));
        }
        let (cuts, seams) = carve_all(&there, &r, |n, si| {
            !first[n.node]
                && !second[n.node]
                && !moving[n.node]
                && !own_of(n, si)
                && on_b.get(&n.key(si)) == Some(&true)
        });
        for (mi, si, c) in &cuts {
            let n = &there[*mi];
            let raw = raws.entry(*mi).or_insert_with(|| n.raw.as_ref().clone());
            let inv = invert(&n.world).ok_or("a node is scaled to nothing")?;
            stitch(raw, *si, &n.corners()[*si], &inv, c, &seams, new.of(*mi));
        }
        out.filled |= !cuts.is_empty() && !p.copy;
        returned = (!p.copy).then_some((cuts, seams, home));
    }

    let list: Vec<NodeMesh> = list
        .iter()
        .enumerate()
        .map(|(mi, n)| match raws.get(&mi) {
            None => Ok(n.clone()),
            Some(raw) => NodeMesh::new(
                n.node,
                n.node_path.clone(),
                n.mesh.clone(),
                n.file.clone(),
                n.world,
                Arc::new(raw.clone()),
                n.materials.clone(),
            ),
        })
        .collect::<Result<_, _>>()?;
    let a = a.off_corners(&list);
    let (cuts, seams) = carve_all(&list, &a, |n, si| {
        !first[n.node]
            && !second[n.node]
            && (own_of(n, si) || (!moving[n.node] && on_a.get(&n.key(si)) == Some(&true)))
    });
    if !p.copy {
        for (mi, si, c) in &cuts {
            let n = &list[*mi];
            let raw = raws.entry(*mi).or_insert_with(|| n.raw.as_ref().clone());
            let inv = invert(&n.world).ok_or("a node is scaled to nothing")?;
            stitch(raw, *si, &n.corners()[*si], &inv, c, &seams, new.of(*mi));
        }
    }
    for (list, cuts, seams, to) in returned
        .iter()
        .map(|(c, s, to)| (&there, c, s, to))
        .chain(std::iter::once((&list, &cuts, &seams, &m)))
    {
        for (mi, si, c) in cuts {
            let raw = raws
                .entry(*mi)
                .or_insert_with(|| list[*mi].raw.as_ref().clone());
            // `there` is seen from elsewhere, but the node is where it was.
            let world = world_of(mdl, lod, list[*mi].node);
            graft(raw, *si, &world, c, seams, to, new.of(*mi))?;
        }
    }
    for raw in raws.values_mut() {
        for (_, ix) in raw.submeshes.iter_mut().flat_map(|s| &mut s.indices) {
            // The game may not like a part without triangles.
            if ix.is_empty() {
                ix.extend([0, 0, 0]);
            }
        }
    }
    out.meshes = raws.into_iter().map(|(i, r)| (i, compact(&r))).collect();
    Ok(out)
}

/// Add what was cut out of a sub-mesh to it again, moved by `to` in model space.
fn graft(
    raw: &mut RawMesh,
    si: usize,
    world: &[f64; 16],
    cuts: &Carved,
    seams: &Seams,
    to: &[f64; 16],
    new: &mut Values,
) -> Result<(), String> {
    let flat = || "a node is scaled to nothing".to_string();
    // In the node's own space.
    let m = mat_mul(&invert(world).ok_or_else(flat)?, &mat_mul(to, world));
    let inv = invert(&m).ok_or_else(flat)?;
    let (used, _) = used_attrs(raw, si);
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); used.len()];
    for t in cuts.values() {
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
            for (ai, a) in raw.attrs.iter_mut().enumerate() {
                let mut vals = v.a[off..off + a.num_comp].to_vec();
                off += a.num_comp;
                if !used.contains(&ai) {
                    continue;
                }
                if a.num_comp >= 3 {
                    let p = [0, 1, 2].map(|i| f64::from(vals[i]));
                    let p = match a.name.as_str() {
                        "position" => Some(apply(&m, p)),
                        // Normals go by the inverse transpose.
                        "normal" => Some(unit([0, 1, 2].map(|r| {
                            inv[r * 4] * p[0] + inv[r * 4 + 1] * p[1] + inv[r * 4 + 2] * p[2]
                        }))),
                        "tangent" => Some(unit(
                            [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2]),
                        )),
                        _ => None,
                    };
                    for (d, s) in vals.iter_mut().zip(p.into_iter().flatten()) {
                        *d = s as f32;
                    }
                }
                mine.push(push_value(a, ai, &vals, new));
            }
            ids.push(mine);
        }
        for i in faces.iter().flatten() {
            for (l, v) in lists.iter_mut().zip(&ids[*i]) {
                l.push(*v);
            }
        }
    }
    let names: Vec<String> = used.iter().map(|u| raw.attrs[*u].name.clone()).collect();
    for (name, l) in names.iter().zip(lists) {
        if let Some(ix) = raw.submeshes[si].get_mut(name) {
            ix.extend(l);
        }
    }
    Ok(())
}

/// Put the parts where they go, in every LOD.
#[allow(clippy::too_many_arguments)]
pub fn place(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    model: &CutModel,
    held: &[Held],
    p: &Placing,
) -> Result<Change, String> {
    if p.stays() {
        return Err("it is still in its old place. Move it first".into());
    }
    let mut w = Work::new(ws, file, at, mdl)?;
    let m = matrix(held, p);
    // Half round: what was left is right now.
    let turned = m[0] < -0.7;
    let area = held.iter().all(|h| h.node.is_none());
    let mut e = Edits::new();
    let src = &mdl.file.src;
    let mut meshes: Vec<RawMesh> = Vec::new();
    let mut uses = Vec::new();
    let mut targets = Vec::new();
    let mut lods = Vec::new();
    for (lod, list) in model.lods.iter().enumerate() {
        let l = placed(mdl, lod, list, held, p).map_err(|e| {
            if lod == 0 {
                e
            } else {
                format!("LOD {lod}: {e}")
            }
        })?;
        if l.meshes.is_empty() && l.moves.is_empty() && l.gone.is_empty() {
            if lod == 0 && area {
                return Err("nothing that can be moved is in the box".into());
            }
            w.notes.insert(format!(
                "LOD {lod} doesn't have it as a part of its own, so there nothing moved. Swap the bodyside too to move it there."
            ));
        }
        if lod == 0 && p.swap.is_some() && !p.copy && !l.filled {
            w.notes
                .insert("There was nothing in its new place to fill the old one with.".into());
        }
        for n in &l.in_the_way {
            w.notes
                .insert(format!("\"{n}\" is in its new place too, and stays there."));
        }
        targets.extend(l.gone.iter().map(|n| Target { lod, node: *n }));
        if !p.copy {
            let nodes = mdl.nodes(lod);
            let tables = lod_node_tables(mdl, lod);
            for (i, by) in &l.moves {
                let name = leaf(&nodes[*i].node_path);
                let t = tables[*i].as_table();
                if t.and_then(|t| t.get("transf"))
                    .is_some_and(|m| shorten::numbers(m.as_table()).is_none_or(|m| m.len() != 16))
                {
                    return Err(format!("the transf of \"{name}\" couldn't be read"));
                }
                let up = nodes[*i].parent.map_or(IDENTITY, |p| world_of(mdl, lod, p));
                let inv = invert(&up).ok_or_else(|| format!("\"{name}\" is scaled to nothing"))?;
                let new = mat_mul(&inv, &mat_mul(by, &world_of(mdl, lod, *i)));
                set_field(&mut e, src, tables[*i], "transf", &mat_lua(&new));
                if turned {
                    parts::swap_sides(&mut e, src, tables[*i]);
                }
            }
        }
        for (mi, raw) in l.meshes.iter() {
            // LODs often share a mesh.
            let id = meshes.iter().position(|m| m == raw).unwrap_or_else(|| {
                meshes.push(raw.clone());
                meshes.len() - 1
            });
            uses.push((lod, list[*mi].node, id));
        }
        lods.push(l);
    }
    let first = lods.first().ok_or("this model has no meshes")?;
    if !p.copy {
        let b = p
            .swap
            .map(|_| cut_box(held, p.swap, &model.lods[0]).map(|a| (a, back(&a, p, &m))));
        let mut boxes = Vec::new();
        if let Some(Some((a, b))) = b {
            let b = b?;
            boxes.push((a, IDENTITY, m));
            boxes.push((b.region, b.frame, mat_mul(&b.to, &b.frame)));
        } else if let Some(a) = held.iter().any(|h| h.part.is_some()).then(|| round(held)) {
            boxes.extend(a.map(|a| (a, IDENTITY, m)));
        }
        fixed_places(mdl, &mut e, first, &boxes, &mut w.notes);
        if held.iter().any(|h| h.kind == Kind::Bogies) {
            bogie_points(mdl, &mut e, held, p, &mut w.notes);
        }
    }
    let text = e.apply(src).map_err(|e| e.to_string())?;
    w.take(text)?;

    if !uses.is_empty() {
        let refs = w.add_meshes("m", &meshes)?;
        let edits: Vec<NodeMeshEdit> = uses
            .into_iter()
            .map(|(lod, node, id)| NodeMeshEdit {
                lod,
                node,
                mesh: refs[id].clone(),
                add_material: None,
            })
            .collect();
        let text = mdl_edit::set_node_meshes(&w.mdl, &edits).map_err(|e| e.to_string())?;
        w.take(text)?;
    }
    if !targets.is_empty() {
        let opts = RemoveOptions {
            with_children: true,
            lights_and_labels: true,
        };
        let c = parts::remove_parts(&w.mdl, &targets, opts)?;
        w.notes.extend(c.notes);
        w.take(c.text)?;
    }
    let mut mod_files = Vec::new();
    if p.copy {
        for (i, by) in &first.moves {
            let c = copy_node(ws, file, at, mdl, &w, *i, by, turned)?;
            w.notes
                .extend(c.notes.into_iter().filter(|n| !n.contains("bounding box")));
            if !c.mod_files.is_empty() {
                mod_files = c.mod_files;
            }
            let top = c.tops.first().cloned().unwrap_or_default();
            w.take(c.text)?;
            let text = roll_too(mdl, &w.mdl, *i, &top, &mut w.notes)?;
            w.take(text)?;
        }
    }

    // Keep the bounding box round it, or it vanishes at the screen edge.
    if let (Some((lo, hi)), Some(r)) = (w.mdl.bounding_box(), round(held)) {
        let mut all = Region { lo, hi };
        for i in 0..8 {
            let c = [0, 1, 2].map(|k| if i >> k & 1 == 0 { r.lo[k] } else { r.hi[k] });
            let c = apply(&m, c);
            for (k, v) in c.iter().enumerate() {
                all.lo[k] = all.lo[k].min((v * 1000.0).floor() / 1000.0);
                all.hi[k] = all.hi[k].max((v * 1000.0).ceil() / 1000.0);
            }
        }
        if all != (Region { lo, hi }) {
            let text = set_bounding_box(&w.mdl, all.lo, all.hi).map_err(|e| e.to_string())?;
            w.take(text)?;
        }
    }
    let what = match held {
        [one] => format!("\"{}\"", one.name),
        many => plural(many.len(), "part"),
    };
    let did = if p.copy { "Copied" } else { "Moved" };
    let mut c = w.done(format!("{did} {what}"));
    c.mod_files = mod_files;
    Ok(c)
}

#[allow(clippy::too_many_arguments)]
fn copy_node(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    w: &Work,
    node: usize,
    by: &[f64; 16],
    turned: bool,
) -> Result<Change, String> {
    let nodes = mdl.nodes(0);
    let parent = match nodes[node].parent {
        Some(p) if nodes[p].parent.is_some() => leaf(&nodes[p].node_path).to_string(),
        _ => String::new(),
    };
    let last = mdl.lods().len();
    parts::add_parts(
        ws,
        &w.at,
        &w.mdl,
        &AddSpec {
            from: SourceModel { file, at, mdl },
            nodes: vec![node],
            with_children: true,
            lods: (0..last)
                .filter(|l| twin(mdl, 0, node, *l).is_some())
                .collect(),
            copies: vec![parts::Copy {
                place: *by,
                parent,
                other_end: false,
                other_side: turned,
                always_shown: false,
            }],
            lights: true,
        },
    )
}

/// Name a copied bogie's axles and wheels wherever the original's are listed, so that
/// they turn too.
fn roll_too(
    from: &Mdl,
    mdl: &Mdl,
    node: usize,
    top: &str,
    notes: &mut BTreeSet<String>,
) -> Result<String, String> {
    let (old, new) = (from.nodes(0), mdl.nodes(0));
    let Some(at) = new.iter().position(|n| leaf(&n.node_path) == top) else {
        return Ok(mdl.file.src.clone());
    };
    // The copy is built like the original, so they match one by one.
    let names: BTreeMap<&str, &str> = subtree(&old, node)
        .into_iter()
        .zip(subtree(&new, at))
        .map(|(a, b)| (leaf(&old[a].node_path), leaf(&new[b].node_path)))
        .collect();
    fn look(
        t: &Table,
        names: &BTreeMap<&str, &str>,
        out: &mut Vec<(Node, Vec<String>)>,
        odd: &mut bool,
    ) {
        for (k, v) in t.named() {
            let Some(t) = v.as_table() else { continue };
            let key = k.to_ascii_lowercase();
            if key == "fakebogies" {
                continue;
            }
            if ["axle", "wheel"].iter().any(|w| key.contains(w)) {
                if t.array().all(|n| n.as_str().is_some()) {
                    let more: Vec<String> = t
                        .array()
                        .filter_map(|n| names.get(n.as_str()?))
                        .map(|n| quote(n))
                        .collect();
                    if !more.is_empty() {
                        out.push((v.clone(), more));
                    }
                } else {
                    *odd = true;
                }
            } else {
                look(t, names, out, odd);
            }
        }
        for t in t.array().filter_map(Node::as_table) {
            look(t, names, out, odd);
        }
    }
    let (mut found, mut odd) = (Vec::new(), false);
    let meta = mdl.table().get_table("metadata");
    for (_, v) in meta
        .into_iter()
        .flat_map(Table::named)
        .filter(|(k, _)| k.ends_with("Vehicle"))
    {
        if let Some(t) = v.as_table() {
            look(t, &names, &mut found, &mut odd);
        }
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for (list, more) in &found {
        for name in more {
            mdl_edit::insert_entry(&mut e, src, list, name);
        }
    }
    if odd {
        notes.insert("The model lists its wheels in a way the editor doesn't know, so check that the copy's turn.".into());
    }
    e.apply(src).map_err(|e| e.to_string())
}

/// Move the lights and labels that are in one of the boxes but not on a node that
/// moves, and the paths passengers take to a door. A box is a region, the frame it is
/// seen from, and how what is in it moves.
fn fixed_places(
    mdl: &Mdl,
    e: &mut Edits,
    first: &Placed,
    boxes: &[(Region, [f64; 16], [f64; 16])],
    notes: &mut BTreeSet<String>,
) {
    let src = &mdl.file.src;
    let nodes = mdl.nodes(0);
    let moved: BTreeSet<usize> = first
        .moves
        .iter()
        .flat_map(|(i, _)| subtree(&nodes, *i))
        .collect();
    let which = |p: [f64; 3]| {
        let mut b = boxes.iter();
        b.find(|(r, frame, _)| r.holds(apply(frame, p), 0.0))
            .map(|b| b.2)
    };
    let Some(meta) = mdl.table().get_table("metadata") else {
        return;
    };
    for (block, list, key) in ATTACHED {
        if !matches!(list, "labels" | "lights") {
            continue;
        }
        let Some(b) = meta.get_table(block) else {
            continue;
        };
        for n in b.get_table(list).into_iter().flat_map(Table::array) {
            let Some(t) = n.as_table() else { continue };
            let on = t.get(key).filter(|k| k.as_str() != Some("")).or(b.get(key));
            let on = on.and_then(|on| match on.as_str() {
                Some(s) => nodes.iter().position(|n| leaf(&n.node_path) == s),
                None => on.as_number().map(|n| n as usize),
            });
            if on.is_some_and(|i| moved.contains(&i) || i >= nodes.len()) || is_scripted(n) {
                continue;
            }
            let world = on.map_or(IDENTITY, |i| world_of(mdl, 0, i));
            let own: Option<[f64; 16]> = match t.get_table("transf") {
                None => Some(IDENTITY),
                m => shorten::numbers(m).and_then(|m| m.try_into().ok()),
            };
            let (Some(own), Some(inv)) = (own, invert(&world)) else {
                continue;
            };
            // A label is placed by its corner.
            let mut p = [0.0; 3];
            if list == "labels" {
                if let Some([x, y, ..]) = shorten::numbers(t.get_table("size")).as_deref() {
                    p = [x / 2.0, y / 2.0, 0.0];
                }
            }
            let at = mat_mul(&world, &own);
            if let Some(by) = which(apply(&at, p)) {
                let new = mat_mul(&inv, &mat_mul(&by, &at));
                set_field(e, src, n, "transf", &mat_lua(&new));
            }
        }
    }
    let paths = meta
        .get_table("transportVehicle")
        .and_then(|t| t.get_table("entrances"));
    for path in paths
        .into_iter()
        .flat_map(Table::array)
        .filter_map(Node::as_table)
        .filter_map(|p| p.get_table("path"))
    {
        // `{ x, y, … }` each, or one flat list of x and y.
        let each: Vec<Option<[&Node; 2]>> = if path.array().all(|n| n.as_number().is_some()) {
            let all: Vec<&Node> = path.array().collect();
            all.chunks(2).map(|c| c.try_into().ok()).collect()
        } else {
            path.array()
                .map(|p| {
                    let mut p = p.as_table()?.array();
                    Some([p.next()?, p.next()?])
                })
                .collect()
        };
        let points: Option<Vec<([&Node; 2], [f64; 2])>> = each
            .into_iter()
            .map(|n| n.and_then(|n| Some((n, [n[0].as_number()?, n[1].as_number()?]))))
            .collect();
        let Some(points) = points else {
            notes.insert("A path to a door couldn't be read, so it is as it was.".into());
            continue;
        };
        // It leads through the side where the door is.
        let through = |r: &Region, frame: &[f64; 16], p: [f64; 2]| {
            let p = apply(frame, [p[0], p[1], 0.0]);
            p[0] > r.lo[0] && p[0] < r.hi[0] && p[1] * r.center()[1] > 0.0
        };
        let by = boxes
            .iter()
            .find(|(r, frame, _)| points.iter().any(|(_, p)| through(r, frame, *p)));
        if let Some((_, _, by)) = by {
            for (n, p) in &points {
                let q = apply(by, [p[0], p[1], 0.0]);
                for k in 0..2 {
                    e.replace(n[k].span, num(q[k]));
                }
            }
        }
    }
}

/// Where the game is told of a bogie by its place, as for a body without bogies of its
/// own that is carried by them.
fn bogie_points(
    mdl: &Mdl,
    e: &mut Edits,
    held: &[Held],
    p: &Placing,
    notes: &mut BTreeSet<String>,
) {
    let src = &mdl.file.src;
    let m = matrix(held, p);
    let lists = ride::configs(mdl);
    for b in lists
        .into_iter()
        .filter_map(|c| c.get_table("fakeBogies"))
        .flat_map(Table::array)
        .filter_map(Node::as_table)
        .flat_map(Table::array)
    {
        let Some(t) = b.as_table() else { continue };
        let at = t.get_number("position").unwrap_or(0.0);
        let pivot = at + t.get_number("offset").unwrap_or(0.0);
        for h in held.iter().filter(|h| h.kind == Kind::Bogies) {
            let c = h.region.center();
            if (c[0] - pivot).abs() > 0.6 {
                continue;
            }
            let by = apply(&m, c)[0] - c[0];
            if by.abs() > 1e-6 {
                set_field(e, src, b, "position", &num(at + by));
                notes.insert("The bogie points of the parts it carries moved with it.".into());
            }
            break;
        }
    }
}
