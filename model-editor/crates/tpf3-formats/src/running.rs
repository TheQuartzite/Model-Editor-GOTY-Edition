//! Which parts of a vehicle roll, steer and open.
//!
//! The game turns a wheel only if the vehicle's `config` names its node: `axles` roll,
//! `wheels` roll and steer, `steeringParts` steer. So a wheel that is brought over from
//! another vehicle has to be named there too, or it slides along without turning.
//!
//! Doors go by the events their nodes have animations for. On road vehicles and ships
//! the game plays `open_all_doors` only if no part of the vehicle has a door animation
//! for one side, so a single door of the other sort stops all the others.

use std::collections::{BTreeMap, BTreeSet};

use crate::lua::{quote, Edits, Node, Table};
use crate::mdl::Mdl;
use crate::mdl_edit::{insert_entry, key_span, lod_node_tables, remove_field, set_field, world_of};

use crate::panwell::NodeMesh;
use crate::parts::{checked, leaf, subtree};
use crate::ride::rehang;

/// The lists of a vehicle's `config` that name what turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Turns {
    /// Rolls.
    Axle,
    /// Rolls and steers.
    Wheel,
    /// Steers.
    Steering,
}

impl Turns {
    const ALL: [Turns; 3] = [Turns::Axle, Turns::Wheel, Turns::Steering];

    fn key(self) -> &'static str {
        match self {
            Turns::Axle => "axles",
            Turns::Wheel => "wheels",
            Turns::Steering => "steeringParts",
        }
    }
}

fn block<'a>(mdl: &'a Mdl, name: &str) -> Option<&'a Table> {
    mdl.table().get_table("metadata")?.get_table(name)
}

/// Every `config` of a rail or road vehicle.
fn configs<'a>(mdl: &'a Mdl, name: &str) -> Vec<&'a Node> {
    let Some(v) = block(mdl, name) else {
        return Vec::new();
    };
    let many = v.get_table("configs");
    v.get("config")
        .into_iter()
        .chain(many.into_iter().flat_map(Table::array))
        .filter(|n| n.as_table().is_some())
        .collect()
}

/// What the vehicle lists, by the node's name.
fn listed(mdl: &Mdl) -> BTreeMap<String, Turns> {
    let mut out = BTreeMap::new();
    for c in ["roadVehicle", "railVehicle"]
        .iter()
        .flat_map(|b| configs(mdl, b))
        .filter_map(Node::as_table)
    {
        for t in Turns::ALL {
            let list = c.get_table(t.key()).into_iter().flat_map(Table::array);
            for name in list.filter_map(Node::as_str) {
                out.insert(name.to_string(), t);
            }
        }
    }
    out
}

/// Name parts in the vehicle's lists. `None` if they are all there already, or if the
/// model has no such lists.
fn list(mdl: &Mdl, parts: &BTreeMap<String, Turns>) -> Result<Option<String>, String> {
    let have = listed(mdl);
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let mut any = false;
    for (kind, steers) in [("roadVehicle", true), ("railVehicle", false)] {
        for config in configs(mdl, kind) {
            let mut by: BTreeMap<Turns, Vec<String>> = BTreeMap::new();
            for (name, turns) in parts.iter().filter(|(n, _)| !have.contains_key(*n)) {
                let turns = match turns {
                    // Nothing on rails is steered.
                    Turns::Wheel if !steers => Turns::Axle,
                    Turns::Steering if !steers => continue,
                    t => *t,
                };
                by.entry(turns).or_default().push(quote(name));
            }
            for (turns, names) in by {
                let there = config.as_table().and_then(|c| c.get(turns.key()));
                match there {
                    Some(l) if l.as_table().is_some() => {
                        names.iter().for_each(|n| insert_entry(&mut e, src, l, n))
                    }
                    Some(_) => continue,
                    None => {
                        let text = format!("{{ {} }}", names.join(", "));
                        set_field(&mut e, src, config, turns.key(), &text);
                    }
                }
                any = true;
            }
        }
    }
    if any {
        checked(e, src).map(Some)
    } else {
        Ok(None)
    }
}

/// Parts of `from` were added to a model under new names (`names`, old to new). List
/// those that turn there in this model too. `round` is for parts that went to the other
/// end: wheels that steered at the front only roll at the back.
pub(crate) fn enlist(
    from: &Mdl,
    mdl: &Mdl,
    names: &BTreeMap<String, String>,
    round: bool,
) -> Result<Option<String>, String> {
    let parts: BTreeMap<String, Turns> = listed(from)
        .into_iter()
        .filter_map(|(old, turns)| {
            let new = names.get(&old)?.clone();
            match turns {
                Turns::Wheel if round => Some((new, Turns::Axle)),
                Turns::Steering if round => None,
                t => Some((new, t)),
            }
        })
        .collect();
    if parts.is_empty() {
        return Ok(None);
    }
    list(mdl, &parts)
}

/// A wheel that the vehicle lists, but under another name than the part that is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Renamed {
    pub lod: usize,
    /// The name in the vehicle's lists.
    pub listed: String,
    /// The part's name now: the listed one with something after it.
    pub name: String,
    node: usize,
    /// The empty node that still has the listed name, if there is one.
    husk: Option<usize>,
}

/// Wheels whose parts were renamed or replaced, while the vehicle still lists the old
/// names, so nothing that is drawn turns.
pub fn renamed(mdl: &Mdl) -> Vec<Renamed> {
    let listed = listed(mdl);
    let mut out: Vec<Renamed> = Vec::new();
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let name = |i: usize| leaf(&nodes[i].node_path);
        let draws: BTreeSet<usize> = mdl.placed_nodes(lod).iter().map(|n| n.node).collect();
        for want in listed.keys() {
            let husk = (0..nodes.len()).find(|i| name(*i) == want);
            let own = |i: usize| draws.contains(&i) && !listed.contains_key(name(i));
            // Bogies and steering parts are listed for what is on them.
            let used = husk.is_some_and(|h| {
                subtree(&nodes, h).iter().any(|i| {
                    draws.contains(i)
                        && !name(*i).starts_with(&format!("{want}_"))
                        && !listed
                            .keys()
                            .any(|l| name(*i).starts_with(&format!("{l}_")))
                }) || draws.contains(&h)
            });
            if used {
                continue;
            }
            let same_place = |i: usize| {
                husk.is_none_or(|h| {
                    let (a, b) = (world_of(mdl, lod, h), world_of(mdl, lod, i));
                    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
                })
            };
            let found: Vec<usize> = (0..nodes.len())
                .filter(|i| {
                    let rest = name(*i).strip_prefix(want.as_str());
                    own(*i) && rest.is_some_and(|r| r.starts_with('_')) && same_place(*i)
                })
                .collect();
            // Two that fit: no telling which is meant.
            if let [node] = found[..] {
                out.push(Renamed {
                    lod,
                    listed: want.clone(),
                    name: name(node).to_string(),
                    node,
                    husk,
                });
            }
        }
    }
    out
}

/// Give those parts the listed names again. Where an empty node has the name, it takes
/// the part's mesh over. `None` if there are none.
pub fn name_back(mdl: &Mdl) -> Result<Option<Mdl>, String> {
    let found = renamed(mdl);
    if found.is_empty() {
        return Ok(None);
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for r in &found {
        let tables = lod_node_tables(mdl, r.lod);
        let Some(h) = r.husk else {
            set_field(&mut e, src, tables[r.node], "name", &quote(&r.listed));
            continue;
        };
        for key in ["mesh", "materials"] {
            let Some(v) = tables[r.node].as_table().and_then(|t| t.get(key)) else {
                continue;
            };
            let text = &src[v.span.start..v.span.end];
            set_field(&mut e, src, tables[h], key, text);
            remove_field(&mut e, src, tables[r.node], key);
        }
    }
    let text = checked(e, src)?;
    Mdl::parse(text).map(Some).map_err(|e| e.to_string())
}

/// Hang wheels that were pasted with a piece of bodywork beside the vehicle's others.
/// The game takes a node with wheels right on it for a bogie, and would turn the whole
/// piece as one. `None` if there are none.
pub(crate) fn out_of_pieces(mdl: &Mdl) -> Result<Option<Mdl>, String> {
    let listed = listed(mdl);
    let mut moves = Vec::new();
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let turns = |i: usize| listed.contains_key(leaf(&nodes[i].node_path));
        let draws: BTreeSet<usize> = mdl.placed_nodes(lod).iter().map(|n| n.node).collect();
        for i in (0..nodes.len()).filter(|i| turns(*i)) {
            let Some(piece) = nodes[i].parent else {
                continue;
            };
            let Some(up) = nodes[piece].parent else {
                continue;
            };
            let holds_wheels = (0..nodes.len()).any(|k| nodes[k].parent == Some(up) && turns(k));
            let name = leaf(&nodes[piece].node_path);
            if name.contains("_piece") && !draws.contains(&piece) && holds_wheels {
                moves.push((lod, i, up));
            }
        }
    }
    rehang(mdl, &moves)
}

/// A part that looks like a road vehicle's wheel, but that the vehicle doesn't list.
#[derive(Debug, Clone, PartialEq)]
pub struct Idle {
    pub name: String,
    pub turns: Turns,
}

/// Nodes of LOD 0 that may be such wheels, by where their middle is.
fn may_turn(mdl: &Mdl) -> Vec<usize> {
    if configs(mdl, "roadVehicle").is_empty() {
        return Vec::new();
    }
    let listed = listed(mdl);
    let nodes = mdl.nodes(0);
    let mut known = vec![false; nodes.len()];
    for i in 0..nodes.len() {
        known[i] = listed.contains_key(leaf(&nodes[i].node_path)) && !steers(mdl, &listed, i)
            // One that has animations is moved by them.
            || !nodes[i].animations.is_empty()
            || nodes[i].parent.is_some_and(|p| known[p]);
    }
    mdl.placed_nodes(0)
        .iter()
        .filter(|n| !known[n.node] && (0.12..1.3).contains(&n.world[14]))
        .filter(|n| !leaf(&nodes[n.node].node_path).starts_with('#'))
        .map(|n| n.node)
        .collect()
}

/// A steering part has the wheel on it, which is listed by itself.
fn steers(mdl: &Mdl, listed: &BTreeMap<String, Turns>, i: usize) -> bool {
    listed.get(leaf(&mdl.nodes(0)[i].node_path)) == Some(&Turns::Steering)
}

/// Whether [`idle_wheels`] could find anything, without reading a mesh.
pub fn may_idle(mdl: &Mdl) -> bool {
    !may_turn(mdl).is_empty()
}

/// Round parts of a road vehicle that stand on the road, turn about their own middle and
/// aren't listed as turning. `list` is the meshes of LOD 0.
pub fn idle_wheels(mdl: &Mdl, list: &[NodeMesh]) -> Vec<Idle> {
    let maybe = may_turn(mdl);
    if maybe.is_empty() {
        return Vec::new();
    }
    let nodes = mdl.nodes(0);
    let listed = listed(mdl);
    let found: Vec<(&NodeMesh, f64)> = list
        .iter()
        .filter(|m| maybe.contains(&m.node))
        .filter_map(|m| round_wheel(m).map(|wide| (m, wide)))
        .collect();
    let x = |m: &NodeMesh| m.world[12];
    let (from, to) = list
        .iter()
        .filter(|m| listed.contains_key(leaf(&nodes[m.node].node_path)))
        .chain(found.iter().map(|f| f.0))
        .map(x)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
            (a.min(x), b.max(x))
        });
    // All in one place: go by the vehicle's own middle.
    let middle = if to - from < 1.0 {
        0.0
    } else {
        (from + to) / 2.0
    };
    let mut out: Vec<Idle> = found
        .into_iter()
        .map(|(m, wide)| Idle {
            name: leaf(&m.node_path).to_string(),
            // Both wheels in one mesh would swing round the middle of the vehicle.
            turns: if x(m) > middle && wide < 1.2 {
                Turns::Wheel
            } else {
                Turns::Axle
            },
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// How wide a wheel is, if the mesh is one: as long as high, round, with its origin in
/// the middle, and down to the road.
fn round_wheel(m: &NodeMesh) -> Option<f64> {
    let points = || m.corners().iter().flatten();
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = [0, 1, 2].map(|k| hi[k] - lo[k]);
    let r = size[2] / 2.0;
    let near = |a: f64, b: f64| (a - b).abs() < r * 0.06;
    let at = [m.world[12], m.world[14]];
    // The corners of a box stick out by 0.41 of its half size.
    let round = points().all(|p| (p[0] - at[0]).hypot(p[2] - at[1]) < r * 1.1);
    let yes = (0.2..1.2).contains(&r)
        && near(size[0], size[2])
        && near((lo[0] + hi[0]) / 2.0, at[0])
        && near((lo[2] + hi[2]) / 2.0, at[1])
        && lo[2].abs() < 0.15
        && round;
    yes.then_some(size[1])
}

/// List these wheels, so that they turn. `None` if there are none.
pub fn set_turning(mdl: &Mdl, idle: &[Idle]) -> Result<Option<Mdl>, String> {
    let parts = idle.iter().map(|i| (i.name.clone(), i.turns)).collect();
    let Some(text) = list(mdl, &parts)? else {
        return Ok(None);
    };
    let mdl = Mdl::parse(text).map_err(|e| e.to_string())?;
    Ok(Some(out_of_pieces(&mdl)?.unwrap_or(mdl)))
}

const ALL_DOORS: [(&str, [&str; 2]); 2] = [
    ("open_all_doors", ["open_doors_left", "open_doors_right"]),
    ("close_all_doors", ["close_doors_left", "close_doors_right"]),
];

/// Doors, by node name, that stay shut in the game: they open by `open_all_doors`,
/// while another part has a door animation for one side.
pub fn stuck_doors(mdl: &Mdl) -> Vec<String> {
    let mut out = BTreeSet::new();
    for (lod, i) in stuck(mdl) {
        out.insert(leaf(&mdl.nodes(lod)[i].node_path).to_string());
    }
    out.into_iter().collect()
}

fn is_door(event: &str) -> bool {
    ALL_DOORS
        .iter()
        .any(|(all, sides)| *all == event || sides.contains(&event))
}

/// Doors that open in a farther LOD but have no animations in a nearer one, where the
/// player sees them: `(LOD, node, the LOD and node that still has them)`.
fn bare(mdl: &Mdl) -> Vec<(usize, usize, (usize, usize))> {
    let lods: Vec<_> = (0..mdl.lods().len()).map(|l| mdl.nodes(l)).collect();
    let mut out = Vec::new();
    for (lod, nodes) in lods.iter().enumerate() {
        for (i, n) in nodes.iter().enumerate() {
            if !n.animations.is_empty() || leaf(&n.node_path).starts_with('#') {
                continue;
            }
            let twin = (lod + 1..lods.len()).find_map(|far| {
                let at = lods[far].iter().position(|m| {
                    leaf(&m.node_path) == leaf(&n.node_path)
                        && m.animations.iter().any(|(e, _)| is_door(e))
                })?;
                Some((far, at))
            });
            out.extend(twin.map(|t| (lod, i, t)));
        }
    }
    out
}

/// Doors, by node name, that lost their animations close up but have them farther off.
pub fn bare_doors(mdl: &Mdl) -> Vec<String> {
    let mut out: Vec<String> = bare(mdl)
        .into_iter()
        .map(|(lod, i, _)| leaf(&mdl.nodes(lod)[i].node_path).to_string())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Give those doors the animations of the farther LOD. `None` if there are none.
pub fn dress_doors(mdl: &Mdl) -> Result<Option<Mdl>, String> {
    let found = bare(mdl);
    if found.is_empty() {
        return Ok(None);
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for (lod, i, (far, twin)) in found {
        let from = lod_node_tables(mdl, far)[twin].as_table();
        if let Some(a) = from.and_then(|t| t.get("animations")) {
            let text = &src[a.span.start..a.span.end];
            set_field(
                &mut e,
                src,
                lod_node_tables(mdl, lod)[i],
                "animations",
                text,
            );
        }
    }
    let text = checked(e, src)?;
    Mdl::parse(text).map(Some).map_err(|e| e.to_string())
}

fn stuck(mdl: &Mdl) -> Vec<(usize, usize)> {
    if block(mdl, "roadVehicle").is_none() && block(mdl, "waterVehicle").is_none() {
        return Vec::new();
    }
    let (mut all, mut sided) = (Vec::new(), false);
    for lod in 0..mdl.lods().len() {
        for (i, n) in mdl.nodes(lod).iter().enumerate() {
            let has = |event: &str| n.animations.iter().any(|(e, _)| e == event);
            let one = ALL_DOORS.iter().any(|(_, s)| s.iter().any(|s| has(s)));
            sided |= one;
            if !one && ALL_DOORS.iter().any(|(a, _)| has(a)) {
                all.push((lod, i));
            }
        }
    }
    if sided {
        all
    } else {
        Vec::new()
    }
}

/// Have those doors open at stops on either side, as they did before the others came.
/// `None` if there are none.
pub fn free_doors(mdl: &Mdl) -> Result<Option<Mdl>, String> {
    let stuck = stuck(mdl);
    if stuck.is_empty() {
        return Ok(None);
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for (lod, i) in stuck {
        let Some(list) = lod_node_tables(mdl, lod)[i]
            .as_table()
            .and_then(|t| t.get("animations"))
        else {
            continue;
        };
        for (event, a) in list.as_table().into_iter().flat_map(Table::named) {
            let Some((_, [left, right])) = ALL_DOORS.iter().find(|(n, _)| *n == event) else {
                continue;
            };
            let Some(key) = key_span(src, a.span) else {
                continue;
            };
            e.replace(key, *left);
            let same = &src[a.span.start..a.span.end];
            insert_entry(&mut e, src, list, &format!("{right} = {same}"));
        }
    }
    let text = checked(e, src)?;
    Mdl::parse(text).map(Some).map_err(|e| e.to_string())
}
