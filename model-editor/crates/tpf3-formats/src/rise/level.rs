//! A pantograph on a body that leans, with its head level on the wire.
//!
//! The base goes with the roof. The arms swing back to the other side on the foot of
//! the lower one, just as far as it takes for the head to stay over the middle of the
//! track, and reach a few centimetres further, as that way is longer. The head turns
//! back too, so it lies level at the height of the wire.
//!
//! For this the arms hang on a part of their own, `pantograph1_swing`, and the head's
//! shape on another on the raised head, `pantograph1_level`. Both turns are animations made from the very one that leans the
//! body, so they always cancel it out. A pantograph that moves plays it through its
//! script, less and less as it goes down, so that a folded one lies on the roof. One
//! that is always up needs no script: there it plays along with the lean itself.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::linkage::{Bone, Linkage};
use super::{ani_text, guess, heights, matrix, part_number, rig_of, script, settings, Spec, Wire};
use crate::anim::MatrixKeys;
use crate::lua::{quote, Edits, Node, Span};
use crate::mdl::{mat_mul, Mdl, NodeInfo, IDENTITY};
use crate::mdl_edit::{
    insert_entry, key_span, lod_node_tables, num, remove_field, set_field, world_of,
};
use crate::panto;
use crate::parts::{checked, geometry, leaf, subtree, Change, SourceModel};
use crate::scene::{invert, ModelLocation};
use crate::tilt;
use crate::workspace::Workspace;

/// Events that level a head begin with this.
const EVENT: &str = "level_pantograph_";
/// The settings that only one of these has.
pub(super) const SETTINGS: [&str; 2] = ["Level", "Lift"];
/// How far below the wire the arms swing, on a pantograph whose joints can't be told.
const ARMS: f64 = 1.6;

/// The number in `pantograph2_level`.
pub fn number(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("pantograph")?;
    rest.strip_suffix("_level")?.parse().ok()
}

/// The same in `pantograph2_swing`.
fn swing_number(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("pantograph")?;
    rest.strip_suffix("_swing")?.parse().ok()
}

/// Whether the arms of a pantograph hang on this node, to swing on it.
pub fn is_swing(name: &str) -> bool {
    swing_number(name).is_some()
}

/// Whether it's one of the parts of a pantograph that was split here.
pub fn is_part(name: &str) -> bool {
    part_number(name).is_some() || number(name).is_some() || is_swing(name)
}

/// The number of the split pantograph that `top` holds.
pub fn number_of(nodes: &[NodeInfo], top: usize) -> Option<usize> {
    subtree(nodes, top)
        .into_iter()
        .find_map(|i| part_number(leaf(&nodes[i].node_path)))
}

/// Whether the head of the pantograph that `top` holds is levelled.
pub fn is_level(nodes: &[NodeInfo], top: usize) -> bool {
    subtree(nodes, top)
        .into_iter()
        .any(|i| number(leaf(&nodes[i].node_path)).is_some())
}

/// The arm or head that a part's name says it is.
fn bone_of(name: &str) -> Option<Bone> {
    part_number(name)?;
    let word = name.split_once('_')?.1.split('_').next()?;
    Bone::MOVING.into_iter().find(|b| b.name() == word)
}

/// A pantograph whose head can be levelled.
#[derive(Debug, Clone, PartialEq)]
pub struct Pantograph {
    pub number: usize,
    /// A script raises and lowers it.
    pub moves: bool,
    /// Milliseconds from folded to up.
    time: f64,
    /// How far its way up goes on past `contact`, without any lean.
    beyond: f64,
    low: f64,
    /// Where its head touches the wire at rest.
    contact: f64,
    /// Height of the joint the head turns on.
    joint: f64,
    /// Height of the joint the arms swing on.
    hinge: f64,
    /// `None` if the arms can't be told, and then they don't reach further.
    linkage: Option<Linkage>,
}

/// The split pantographs of LOD 0 whose heads can be levelled. One that the first
/// version of the Pantographs tool made to move can't: it left out what is needed.
pub fn find(ws: &Workspace, loc: &ModelLocation, mdl: &Mdl) -> Vec<Pantograph> {
    let Some(at) = &loc.at else {
        return Vec::new();
    };
    let src = SourceModel {
        file: &loc.file,
        at,
        mdl,
    };
    let nodes = mdl.nodes(0);
    let read = |top: usize| {
        let below = subtree(&nodes, top);
        let rig = rig_of(mdl, &nodes, &below)?;
        if rig.moves && !rig.complete {
            return None;
        }
        let head = below
            .iter()
            .copied()
            .find(|i| bone_of(leaf(&nodes[*i].node_path)) == Some(Bone::Head))?;
        let g = geometry(ws, &src, 0, &[head], true);
        let contact = if rig.moves { rig.high } else { g.hi[2] };
        if g.triangles.is_empty() {
            return None;
        }
        let linkage = if rig.moves {
            let text = settings(mdl)?.get_str(&format!("pantograph{}Joints", rig.number))?;
            Linkage::from_text(text, rig.high)
        } else {
            let all = geometry(ws, &src, 0, &[top], true);
            let tris: Vec<[[f64; 3]; 3]> = all
                .triangles
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| t.map(|p| p.map(f64::from)))
                .collect();
            guess(&tris)
        };
        let contact = linkage.map_or(contact, |l| l.contact);
        Some(Pantograph {
            number: rig.number,
            moves: rig.moves,
            time: rig.seconds * 1000.0,
            beyond: settings(mdl)
                .and_then(|p| p.get_number(&format!("pantograph{}Reach", rig.number)))
                .unwrap_or(0.0),
            low: rig.low,
            contact,
            joint: linkage.map_or(contact - 0.1, |l| l.head[1]),
            hinge: linkage.map_or(contact - ARMS, |l| l.hinge[1]),
            linkage,
        })
    };
    super::rigs(mdl, 0).into_iter().filter_map(read).collect()
}

/// The one that is being set up, whose files aren't written yet.
pub(super) fn planned(spec: &Spec, wire: Wire, number: usize) -> Option<Pantograph> {
    let l = spec.linkage.moved_to(spec.high)?;
    Some(Pantograph {
        number,
        moves: spec.moves,
        time: spec.seconds * 1000.0,
        beyond: spec.reach(wire),
        low: spec.low,
        contact: spec.high,
        joint: l.head[1],
        hinge: l.hinge[1],
        linkage: Some(l),
    })
}

/// How a pantograph keeps up with a body that leans `furthest` degrees at most about
/// a line at `height`.
#[derive(Debug, Clone, PartialEq)]
pub struct Follow<'a> {
    of: &'a Pantograph,
    height: f64,
    furthest: f64,
    /// How much further the arms reach at the furthest lean.
    pub lift: f64,
}

impl Pantograph {
    pub fn follow(&self, height: f64, furthest: f64) -> Follow<'_> {
        let mut f = Follow {
            of: self,
            height,
            furthest: furthest.abs().max(0.01),
            lift: 0.0,
        };
        let room = self
            .linkage
            .and_then(|l| l.reach())
            .map_or(0.0, |(_, top)| top - self.contact);
        let (dy, dz) = f.arms(f.furthest);
        f.lift = (dy.hypot(dz) - (self.joint - self.hinge)).clamp(0.0, room.max(0.0));
        f
    }
}

impl Follow<'_> {
    /// From the foot of the arms, where the lean puts it, to the head over the middle of
    /// the track: how far across and how far up.
    fn arms(&self, degrees: f64) -> (f64, f64) {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let foot = self.of.hinge - self.height;
        (foot * sin, self.of.joint - self.height - foot * cos)
    }

    /// How much further the arms reach.
    fn reach(&self, degrees: f64) -> f64 {
        self.lift * (degrees / self.furthest).powi(2)
    }

    /// Where the lean leaves a part, from where it is at rest, as the body sees it.
    pub fn arm(&self, bone: Bone, degrees: f64) -> [f64; 16] {
        let z = self.of.contact + self.reach(degrees);
        self.of
            .linkage
            .and_then(|l| l.pose(z))
            .and_then(|p| p.into_iter().find(|(b, _)| *b == bone))
            .map_or(IDENTITY, |(_, m)| m)
    }

    /// How the arms swing back, as the body sees it.
    pub fn swing(&self, degrees: f64) -> [f64; 16] {
        let (dy, dz) = self.arms(degrees);
        // A lean to the right takes what is above the line to -y, and dy is positive then.
        let upright = -dy.atan2(dz).to_degrees();
        tilt::lean_matrix(self.of.hinge, upright - degrees)
    }

    /// The same for the head's shape, as the raised head sees it: it stays where it is.
    fn head(&self, degrees: f64) -> [f64; 16] {
        let mut all = tilt::lean_matrix(self.height, degrees);
        for m in [self.swing(degrees), self.arm(Bone::Head, degrees)] {
            all = mat_mul(&all, &m);
        }
        invert(&all).unwrap_or(IDENTITY)
    }
}

/// `m`, made in the model's space, for a node that is at `world`.
fn inside(world: &[f64; 16], m: &[f64; 16]) -> Result<[f64; 16], String> {
    let back = invert(world).ok_or("a part of the pantograph is scaled to nothing")?;
    Ok(mat_mul(&back, &mat_mul(m, world)))
}

/// An animation in a model: `event = { … }`, and the files these need.
struct Anis {
    dir: PathBuf,
    stem: String,
    made: BTreeMap<String, String>,
}

impl Anis {
    /// The path to write in the model for this animation.
    fn add(&mut self, what: &str, text: String) -> String {
        for i in 1.. {
            let end = if i == 1 {
                String::new()
            } else {
                format!("_{i}")
            };
            let name = format!("ani/{}_{what}{end}.ani", self.stem);
            if self.made.get(&name).is_some_and(|t| *t == text) {
                return name;
            }
            let file = self.dir.join(&name);
            // The same one may be there from before.
            if std::fs::read_to_string(&file).is_ok_and(|t| t == text) {
                return name;
            }
            if !file.exists() && !self.made.contains_key(&name) {
                self.made.insert(name.clone(), text);
                return name;
            }
        }
        unreachable!("there is always a free number")
    }
}

fn played(event: &str, ani: &str) -> String {
    format!(
        "{{ {event} = {{ params = {{ id = {}, }}, type = \"FILE_REF\", }}, }}",
        quote(ani)
    )
}

/// Everything from a field's name to the end of its value.
fn whole_field(src: &str, table: &Node, key: &str) -> Option<Span> {
    let old = table.as_table()?.get(key)?;
    Some(Span {
        start: key_span(src, old.span)?.start,
        end: old.span.end,
    })
}

/// Level and centre the heads of the pantographs that hang on our leaning body, where they
/// aren't yet and `found` has them. `keys` is the animation that leans it, about a line
/// at `height`. New files go in `change`. Returns the model's text.
pub fn fit(
    ws: &Workspace,
    loc: &ModelLocation,
    mdl: &Mdl,
    found: &[Pantograph],
    (height, keys): (f64, &MatrixKeys),
    change: &mut Change,
) -> Result<String, String> {
    let src = &mdl.file.src;
    let furthest = tilt::furthest(keys);
    let dir = loc.file.parent().ok_or("the model has no folder")?;
    let mut anis = Anis {
        dir: dir.to_path_buf(),
        stem: loc
            .file
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
        made: BTreeMap::new(),
    };
    let mut e = Edits::new();
    let mut done: BTreeSet<usize> = BTreeSet::new();
    // LOD 0: the parts before which a new node comes, and the heads that get one on them.
    let (mut firsts, mut heads) = (Vec::new(), Vec::new());
    // The game runs no scripts from this LOD on, so nothing would play the animations of
    // one that moves.
    let still = panto::config(mdl)
        .and_then(|c| c.as_table()?.get_number("skipFromLod"))
        .map_or(usize::MAX, |v| v.max(0.0) as usize);
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let tables = lod_node_tables(mdl, lod);
        for top in super::rigs(mdl, lod) {
            let n = number_of(&nodes, top);
            let Some(p) = found.iter().find(|p| Some(p.number) == n) else {
                continue;
            };
            let plays = !p.moves || lod < still;
            if !plays || !tilt::on_our_body(&nodes, top) || is_level(&nodes, top) {
                continue;
            }
            let f = p.follow(height, furthest);
            let event = if p.moves {
                format!("{EVENT}{}", p.number)
            } else {
                tilt::ANIMATION.to_string()
            };
            let parts: Vec<usize> = (0..nodes.len())
                .filter(|i| nodes[*i].parent == Some(top))
                .filter(|i| bone_of(leaf(&nodes[*i].node_path)).is_some())
                .collect();
            if let (Some(&first), Some(&last)) = (parts.first(), parts.last()) {
                let world = world_of(mdl, lod, top);
                let text = along(keys, |d| inside(&world, &f.swing(d)))?;
                let ani = anis.add(&format!("pantograph{}_swing", p.number), text);
                let at = |p: usize| Span { start: p, end: p };
                e.replace(
                    at(tables[first].span.start),
                    format!(
                        "{{ name = \"pantograph{}_swing\", transf = {}, animations = {}, children = {{ ",
                        p.number,
                        matrix(&IDENTITY),
                        played(&event, &ani),
                    ),
                );
                e.replace(at(tables[last].span.end), " } }");
                if lod == 0 {
                    firsts.push(first);
                }
            }
            for i in parts {
                let name = leaf(&nodes[i].node_path);
                let Some(bone) = bone_of(name) else { continue };
                let world = world_of(mdl, lod, i);
                let what = format!("pantograph{}_{}_lean", p.number, bone.name());
                // The way up goes on a little past the wire.
                let up = if p.moves {
                    raise(p, &f, bone, &world)?.filter(|_| !nodes[i].animations.is_empty())
                } else {
                    along(keys, |d| inside(&world, &f.arm(bone, d))).map(Some)?
                };
                if let Some(text) = up.filter(|_| f.lift > 0.0) {
                    let event = if p.moves {
                        format!("{}{}", super::EVENT, p.number)
                    } else {
                        tilt::ANIMATION.to_string()
                    };
                    let ani = anis.add(&what, text);
                    set_field(&mut e, src, tables[i], "animations", &played(&event, &ani));
                }
                if bone != Bone::Head {
                    continue;
                }
                let mesh = whole_field(src, tables[i], "mesh")
                    .filter(|_| tables[i].as_table().is_some_and(|t| t.get("children").is_none()))
                    .ok_or_else(|| format!("\"{name}\" was changed by hand, so its head can't be made to stay level"))?;
                let text = along(keys, |d| inside(&world, &f.head(d)))?;
                let ani = anis.add(&format!("pantograph{}_level", p.number), text);
                let mats = whole_field(src, tables[i], "materials")
                    .map(|s| format!("{}, ", &src[s.start..s.end]))
                    .unwrap_or_default();
                e.replace(
                    mesh,
                    format!(
                        "children = {{ {{ name = \"pantograph{}_level\", {}, {mats}transf = {}, animations = {}, }}, }}",
                        p.number,
                        &src[mesh.start..mesh.end],
                        matrix(&IDENTITY),
                        played(&event, &ani),
                    ),
                );
                remove_field(&mut e, src, tables[i], "materials");
                done.insert(p.number);
                if lod == 0 {
                    heads.push(i);
                }
            }
        }
    }
    if done.is_empty() {
        return Ok(src.clone());
    }
    tilt::renumber(mdl, &mut e, &|i| {
        let swings = firsts.iter().filter(|f| **f <= i).count();
        Some(i + swings + heads.iter().filter(|h| **h < i).count())
    });
    let moving: Vec<&Pantograph> = found
        .iter()
        .filter(|p| p.moves && done.contains(&p.number))
        .collect();
    if !moving.is_empty() {
        let conf = panto::config(mdl).ok_or("its script's settings are gone")?;
        let params = conf
            .as_table()
            .and_then(|t| t.get("params"))
            .ok_or("its script's settings are gone")?;
        for p in moving {
            let lift = p.follow(height, furthest).lift;
            for (k, v) in SETTINGS
                .into_iter()
                .zip([quote(&format!("{EVENT}{}", p.number)), num(lift)])
            {
                let k = format!("pantograph{}{k}", p.number);
                if params.as_table().is_some_and(|t| t.get(&k).is_some()) {
                    set_field(&mut e, src, params, &k, &v);
                } else {
                    insert_entry(&mut e, src, params, &format!("{k} = {v}"));
                }
            }
        }
        let was = script::current(mdl);
        if script::is_ours(&was) && !script::is_newest(&was) {
            let at = loc.at.as_ref().ok_or("the model isn't in a mod")?;
            let base = script::runs(dir, &was)
                .ok_or_else(|| format!("the script it moves by, {was}, can't be read"))?;
            let s = script::over(ws, at, &base)?;
            for f in s.new_files(dir)? {
                if !change.files.contains(&f) {
                    change.files.push(f);
                }
            }
            if let Some(t) = conf.as_table().and_then(|t| t.get("transformator")) {
                set_field(&mut e, src, t, "name", &quote(&s.name));
            }
        }
    }
    let files = anis.made.into_iter();
    change
        .files
        .extend(files.map(|(n, t)| (dir.join(Path::new(&n)), t.into_bytes())));
    checked(e, src)
}

/// An animation with the times of `keys`, and what `at` gives for the lean of each.
fn along(
    keys: &MatrixKeys,
    at: impl Fn(f64) -> Result<[f64; 16], String>,
) -> Result<String, String> {
    let frames: Result<Vec<(f64, [f64; 16])>, String> = keys
        .iter()
        .map(|(t, m)| Ok((*t, at(tilt::turn(m))?)))
        .collect();
    Ok(ani_text(&frames?))
}

/// The way up of one part, which goes on past the wire by as much as the lean needs.
fn raise(
    p: &Pantograph,
    f: &Follow,
    bone: Bone,
    world: &[f64; 16],
) -> Result<Option<String>, String> {
    let Some(l) = p.linkage else {
        return Ok(None);
    };
    if p.contact - p.low < 1e-3 {
        return Ok(None);
    }
    let room = l.reach().map_or(0.0, |(_, top)| top - p.contact);
    let beyond = (p.beyond + f.lift).min(room.max(0.0));
    let mut frames = Vec::new();
    for (share, z) in heights(p.low, p.contact, beyond) {
        let pose = l
            .pose(z)
            .and_then(|q| q.into_iter().find(|(b, _)| *b == bone))
            .ok_or("its arms don't reach every height between down and up")?;
        frames.push((share * p.time, inside(world, &pose.1)?));
    }
    Ok(Some(ani_text(&frames)))
}

/// A model whose heads are no longer levelled, and per LOD which node of the model
/// each node was.
pub struct Plain {
    pub mdl: Mdl,
    pub was: Vec<Vec<usize>>,
}

/// Put the heads' shapes back on the heads. `None` if there is none to put back.
pub fn undo(mdl: &Mdl) -> Result<Option<Plain>, String> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let mut was = Vec::new();
    let mut moving = BTreeSet::new();
    let mut any = false;
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let tables = lod_node_tables(mdl, lod);
        let level =
            |i: usize| number(leaf(&nodes[i].node_path)).filter(|_| nodes[i].parent.is_some());
        let swing = |i: usize| is_swing(leaf(&nodes[i].node_path));
        was.push(
            (0..nodes.len())
                .filter(|i| level(*i).is_none() && !swing(*i))
                .collect(),
        );
        for i in 0..nodes.len() {
            if swing(i) {
                let kids = || (0..nodes.len()).filter(|k| nodes[*k].parent == Some(i));
                let (Some(first), Some(last)) = (kids().next(), kids().next_back()) else {
                    return Err("the pantograph's arms are missing".into());
                };
                let (all, first, last) = (tables[i].span, tables[first].span, tables[last].span);
                e.replace(
                    Span {
                        start: all.start,
                        end: first.start,
                    },
                    "",
                );
                e.replace(
                    Span {
                        start: last.end,
                        end: all.end,
                    },
                    "",
                );
                continue;
            }
            let Some(n) = level(i) else { continue };
            any = true;
            moving.insert(n);
            let head = nodes[i].parent.expect("checked by level");
            let list = whole_field(src, tables[head], "children")
                .ok_or("the pantograph's head is written in a way this can't change")?;
            let own: Vec<&str> = ["mesh", "materials"]
                .into_iter()
                .filter_map(|k| whole_field(src, tables[i], k))
                .map(|s| &src[s.start..s.end])
                .collect();
            e.replace(list, own.join(", "));
            let top = nodes[head].parent;
            for k in (0..nodes.len()).filter(|k| nodes[*k].parent == top) {
                let leans = nodes[k]
                    .animations
                    .iter()
                    .any(|(a, _)| a == tilt::ANIMATION);
                if part_number(leaf(&nodes[k].node_path)) == Some(n) && leans {
                    remove_field(&mut e, src, tables[k], "animations");
                }
            }
        }
    }
    if !any {
        return Ok(None);
    }
    let kept: &Vec<usize> = &was[0];
    tilt::renumber(mdl, &mut e, &|i| {
        kept.iter()
            .position(|k| *k == i)
            .or_else(|| kept.iter().rposition(|k| *k < i))
    });
    if let Some(p) = panto::config(mdl).and_then(|c| c.as_table()?.get("params")) {
        for n in moving {
            for k in SETTINGS {
                remove_field(&mut e, src, p, &format!("pantograph{n}{k}"));
            }
        }
    }
    let mdl = Mdl::parse(checked(e, src)?).map_err(|e| e.to_string())?;
    Ok(Some(Plain { mdl, was }))
}

/// Where the 3D view draws the pantographs of `mdl`, which stands upright, when the
/// body leans by `degrees`: per node, from where it is at rest.
pub fn posed(
    mdl: &Mdl,
    lod: usize,
    found: &[Pantograph],
    height: f64,
    furthest: f64,
    degrees: f64,
) -> Vec<(usize, [f64; 16])> {
    let nodes = mdl.nodes(lod);
    let lean = tilt::lean_matrix(height, degrees);
    let mut out = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        let name = leaf(&n.node_path);
        let (Some(bone), Some(k)) = (bone_of(name), part_number(name)) else {
            continue;
        };
        let Some(p) = found.iter().find(|p| p.number == k) else {
            continue;
        };
        let f = p.follow(height, furthest);
        out.push((
            i,
            match bone {
                Bone::Head => IDENTITY,
                b => mat_mul(&lean, &mat_mul(&f.swing(degrees), &f.arm(b, degrees))),
            },
        ));
    }
    out
}
