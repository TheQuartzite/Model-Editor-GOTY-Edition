//! What moves together in the game.
//!
//! The game puts a rail or road vehicle on its lane part by part. A node with wheels
//! on it is a bogie and follows the lane by itself. A node that holds two bogies is
//! set along the line between them, and one with `fakeBogies` along the line between
//! those. Everything else moves with the nearest such node above it, or with the
//! vehicle as a whole.
//!
//! So a piece that hangs from the vehicle itself, beside the node that holds the body
//! and its bogies, looks right in a preview and comes apart in the game: the body
//! goes with its bogies on slopes and in curves, and the piece doesn't.
//! [`host`] says where to hang something new, [`loose`] finds what hangs wrongly, and
//! [`attach`] mends it.

use std::collections::{BTreeMap, BTreeSet};

use crate::lua::{Edits, Node, Table};
use crate::mdl::{mat_mul, Mdl, NodeInfo};
use crate::mdl_edit::{insert_entry, lod_node_tables, remove_entry, set_field, world_of};
use crate::panwell::NodeMesh;
use crate::parts::{checked, edited, leaf, mat_lua, subtree};
use crate::scene::invert;

/// How one LOD's nodes are put on the lane.
struct Frames {
    /// The game sets this node on the lane by itself.
    placed: Vec<bool>,
    /// It has wheels right on it.
    wheels: Vec<bool>,
    /// The node each one moves with; 0 is the vehicle itself.
    of: Vec<usize>,
}

/// The `config` tables of every kind of vehicle in the metadata.
pub(crate) fn configs(mdl: &Mdl) -> Vec<&Table> {
    let meta = mdl.table().get_table("metadata");
    let mut out = Vec::new();
    for (_, v) in meta
        .into_iter()
        .flat_map(Table::named)
        .filter(|(k, _)| k.ends_with("Vehicle"))
    {
        let Some(v) = v.as_table() else { continue };
        out.extend(v.get_table("config"));
        let many = v.get_table("configs");
        out.extend(
            many.into_iter()
                .flat_map(Table::array)
                .filter_map(Node::as_table),
        );
    }
    out
}

fn frames(mdl: &Mdl, lod: usize) -> Frames {
    let nodes = mdl.nodes(lod);
    let mut axles = BTreeSet::new();
    let mut fake = BTreeSet::new();
    for c in configs(mdl) {
        for key in ["axles", "wheels"] {
            let list = c.get_table(key).into_iter().flat_map(Table::array);
            axles.extend(list.filter_map(Node::as_str));
        }
        fake.extend(
            c.get_table("fakeBogies")
                .and_then(|f| f.array().nth(lod))
                .and_then(Node::as_table)
                .into_iter()
                .flat_map(Table::array)
                .filter_map(|b| b.as_table()?.get_str("group")),
        );
    }
    let n = nodes.len();
    let mut out = Frames {
        placed: vec![false; n],
        wheels: vec![false; n],
        of: vec![0; n],
    };
    let mut pivots = vec![0; n];
    // Children come after their parent, so going backwards sees them first.
    for i in (0..n).rev() {
        let name = leaf(&nodes[i].node_path);
        let axle = axles.contains(name);
        out.placed[i] = !axle && (out.wheels[i] || pivots[i] > 1 || fake.contains(name));
        if let Some(p) = nodes[i].parent {
            out.wheels[p] |= axle;
            pivots[p] += if axle || out.placed[i] { 1 } else { pivots[i] };
        }
    }
    for (i, node) in nodes.iter().enumerate().skip(1) {
        out.of[i] = if out.placed[i] {
            i
        } else {
            out.of[node.parent.unwrap_or(0)]
        };
    }
    out
}

impl Frames {
    /// The nodes that carry a body: set on the lane by themselves, and not part of
    /// another one. Bogies aren't among them; when they hang from the vehicle itself,
    /// it is the body.
    fn bodies(&self, nodes: &[NodeInfo]) -> Vec<usize> {
        let top: Vec<usize> = (1..nodes.len())
            .filter(|i| self.placed[*i] && self.of[nodes[*i].parent.unwrap_or(0)] == 0)
            .collect();
        // A waggon may have its wheels right on the node with its body.
        let wheels = |i: &usize| self.wheels[*i];
        let bogies = top.iter().filter(|i| wheels(i)).count() > 1;
        top.into_iter().filter(|i| !(bogies && wheels(i))).collect()
    }
}

/// How much surface one node draws, and from where to where along the vehicle.
#[derive(Clone, Copy)]
struct Drawn {
    area: f64,
    from: f64,
    to: f64,
}

impl Drawn {
    const NONE: Drawn = Drawn {
        area: 0.0,
        from: f64::INFINITY,
        to: f64::NEG_INFINITY,
    };

    fn of(m: &NodeMesh) -> Drawn {
        let mut d = Drawn::NONE;
        for t in m.corners().iter().flat_map(|c| c.as_chunks::<3>().0) {
            let [u, v] = [1, 2].map(|k| [0, 1, 2].map(|c| t[k][c] - t[0][c]));
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            d.area += n.iter().map(|v| v * v).sum::<f64>().sqrt() / 2.0;
            for p in t {
                d.from = d.from.min(p[0]);
                d.to = d.to.max(p[0]);
            }
        }
        d
    }

    fn and(self, o: Drawn) -> Drawn {
        Drawn {
            area: self.area + o.area,
            from: self.from.min(o.from),
            to: self.to.max(o.to),
        }
    }

    /// How far it reaches along the same stretch as `o`, or comes near it.
    fn shared(&self, o: &Drawn) -> f64 {
        const NEAR: f64 = 0.3;
        self.to.min(o.to) - self.from.max(o.from) + NEAR
    }
}

/// Everything a body draws that moves with it, so not its bogies.
fn bodies_drawn(f: &Frames, bodies: &[usize], list: &[NodeMesh]) -> Vec<Drawn> {
    bodies
        .iter()
        .map(|b| {
            list.iter()
                .filter(|m| f.of[m.node] == *b)
                .fold(Drawn::NONE, |d, m| d.and(Drawn::of(m)))
        })
        .collect()
}

/// Something that hangs from the vehicle itself, beside the body it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Loose {
    pub lod: usize,
    pub node: usize,
    pub name: String,
    /// The node that holds the body it is at.
    pub body: usize,
    pub body_name: String,
}

/// Parts with a mesh that don't move with the body they are at. `lists` are the
/// meshes of each LOD.
pub fn loose(mdl: &Mdl, lists: &[Vec<NodeMesh>]) -> Vec<Loose> {
    let mut out = Vec::new();
    for (lod, list) in lists.iter().enumerate() {
        let nodes = mdl.nodes(lod);
        let f = frames(mdl, lod);
        let bodies = f.bodies(&nodes);
        let mut drawn = bodies_drawn(&f, &bodies, list);
        let mut left: Vec<(usize, Drawn)> = on_their_own(&nodes, &f, mdl, lod)
            .into_iter()
            .map(|node| {
                let below: BTreeSet<usize> = subtree(&nodes, node).into_iter().collect();
                let d = list
                    .iter()
                    .filter(|m| below.contains(&m.node))
                    .fold(Drawn::NONE, |d, m| d.and(Drawn::of(m)));
                (node, d)
            })
            .collect();
        // Lamps on a pasted cab are only at the body once the cab is, so go round
        // until nothing more is found.
        loop {
            let before = left.len();
            left.retain(|(node, d)| {
                let best = (0..bodies.len())
                    // A group that only holds the bogies is no body.
                    .filter(|b| drawn[*b].area > d.area * 0.25 && drawn[*b].shared(d) > 0.0)
                    .max_by(|a, b| drawn[*a].shared(d).total_cmp(&drawn[*b].shared(d)));
                let Some(b) = best else { return true };
                drawn[b] = drawn[b].and(*d);
                out.push(Loose {
                    lod,
                    node: *node,
                    name: leaf(&nodes[*node].node_path).to_string(),
                    body: bodies[b],
                    body_name: leaf(&nodes[bodies[b]].node_path).to_string(),
                });
                false
            });
            if left.len() == before {
                break;
            }
        }
    }
    out
}

/// The topmost nodes that draw something, move with the vehicle itself and hold
/// nothing that is set on the lane.
fn on_their_own(nodes: &[NodeInfo], f: &Frames, mdl: &Mdl, lod: usize) -> Vec<usize> {
    let n = nodes.len();
    let (mut holds, mut draws) = (f.placed.clone(), vec![false; n]);
    for m in mdl.placed_nodes(lod) {
        draws[m.node] = true;
    }
    for i in (1..n).rev() {
        if let Some(p) = nodes[i].parent {
            holds[p] |= holds[i];
            draws[p] |= draws[i];
        }
    }
    (1..n)
        .filter(|&i| {
            let up = nodes[i].parent.unwrap_or(0);
            f.of[i] == 0 && draws[i] && !holds[i] && (up == 0 || holds[up])
        })
        .collect()
}

/// Whether [`loose`] could find anything, without reading a mesh.
pub fn may_be_loose(mdl: &Mdl) -> bool {
    (0..mdl.lods().len()).any(|lod| {
        let nodes = mdl.nodes(lod);
        let f = frames(mdl, lod);
        !f.bodies(&nodes).is_empty() && !on_their_own(&nodes, &f, mdl, lod).is_empty()
    })
}

/// Hang these on the body they are at, without moving them. `None` if there are none.
pub fn attach(mdl: &Mdl, loose: &[Loose]) -> Result<Option<Mdl>, String> {
    let moves: Vec<(usize, usize, usize)> = loose.iter().map(|l| (l.lod, l.node, l.body)).collect();
    rehang(mdl, &moves)
}

/// Hang nodes on others, `(lod, node, new parent)`, where they are in the model now.
pub(crate) fn rehang(mdl: &Mdl, moves: &[(usize, usize, usize)]) -> Result<Option<Mdl>, String> {
    if moves.is_empty() {
        return Ok(None);
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for (lod, node, target) in moves {
        let nodes = mdl.nodes(*lod);
        let tables = lod_node_tables(mdl, *lod);
        let back = invert(&world_of(mdl, *lod, *target)).ok_or_else(|| {
            format!(
                "\"{}\" is squashed flat, so nothing can hang on it",
                leaf(&nodes[*target].node_path)
            )
        })?;
        let span = tables[*node].span;
        let mut own = Edits::new();
        let place = mat_mul(&back, &world_of(mdl, *lod, *node));
        set_field(&mut own, src, tables[*node], "transf", &mat_lua(&place));
        let text = edited(src, span, &own)?;
        remove_entry(&mut e, src, span.start, span.end);
        let list = tables[*target]
            .as_table()
            .and_then(|t| t.get("children"))
            .filter(|c| c.as_table().is_some())
            .ok_or("the model lists its parts in a script, which the editor can't change")?;
        insert_entry(&mut e, src, list, &text);
    }
    // What goes by number has to follow the new order.
    let nodes = mdl.nodes(0);
    let to: BTreeMap<usize, usize> = moves
        .iter()
        .filter(|m| m.0 == 0)
        .map(|m| (m.1, m.2))
        .collect();
    let mut numbers = BTreeMap::new();
    let mut todo = vec![0];
    while let Some(i) = todo.pop() {
        numbers.insert(i, numbers.len());
        let mut kids: Vec<usize> = (0..nodes.len())
            .filter(|k| nodes[*k].parent == Some(i) && !to.contains_key(k))
            .collect();
        kids.extend(moves.iter().filter(|m| m.0 == 0 && m.2 == i).map(|m| m.1));
        todo.extend(kids.into_iter().rev());
    }
    crate::tilt::renumber(mdl, &mut e, &|i| numbers.get(&i).copied());
    let text = checked(e, src)?;
    Mdl::parse(text).map(Some).map_err(|e| e.to_string())
}

/// Where to hang something that reaches from `from` to `to` along the vehicle, for it
/// to move with the body there: the node that holds the largest part of that body.
/// Empty for the vehicle itself.
pub fn host(mdl: &Mdl, lod: usize, list: &[NodeMesh], from: f64, to: f64) -> String {
    let nodes = mdl.nodes(lod);
    let f = frames(mdl, lod);
    let bodies = f.bodies(&nodes);
    let here = Drawn {
        area: 0.0,
        from,
        to,
    };
    let body = bodies
        .iter()
        .zip(bodies_drawn(&f, &bodies, list))
        // The vehicle itself may be the body, with the bogies hung on it.
        .chain(std::iter::once((&0, bodies_drawn(&f, &[0], list)[0])))
        .filter(|(_, d)| d.shared(&here) > 0.0)
        .max_by(|a, b| a.1.area.total_cmp(&b.1.area))
        .map_or(0, |b| *b.0);
    let largest = list
        .iter()
        .filter(|m| f.of[m.node] == body && !m.node_path.contains("_piece"))
        .map(|m| (m.node, Drawn::of(m)))
        .filter(|(_, d)| d.shared(&here) > 0.0)
        .max_by(|a, b| a.1.area.total_cmp(&b.1.area));
    let Some((mut at, _)) = largest else {
        return named(&nodes, body);
    };
    // Beside it, unless it holds the bogies itself.
    if at != body {
        at = nodes[at].parent.unwrap_or(0);
    }
    named(&nodes, at)
}

/// The same without the meshes: the node that holds most parts and is set on the lane,
/// if that is more than the vehicle itself holds.
pub fn usual_host(mdl: &Mdl) -> String {
    let nodes = mdl.nodes(0);
    let f = frames(mdl, 0);
    let count = |b: usize| {
        let all = mdl.placed_nodes(0);
        all.iter().filter(|m| f.of[m.node] == b).count()
    };
    let best = f
        .bodies(&nodes)
        .into_iter()
        .filter(|b| subtree(&nodes, *b).iter().any(|i| *i != *b && f.placed[*i]))
        .max_by_key(|b| count(*b));
    match best {
        Some(b) if count(b) > count(0) => named(&nodes, b),
        _ => String::new(),
    }
}

/// The name of the node, or of the nearest above it that has one.
fn named(nodes: &[NodeInfo], mut i: usize) -> String {
    while let Some(p) = nodes[i].parent {
        let name = leaf(&nodes[i].node_path);
        if !name.starts_with('#') {
            return name.to_string();
        }
        i = p;
    }
    String::new()
}
