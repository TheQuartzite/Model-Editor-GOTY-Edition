//! A pantograph on a body that leans, with its head level on the wire.
//!
//! The base and the arms go with the roof. The head turns back by as much as the body
//! leans, so it lies level at the height of the wire, which then runs nearer to one
//! end of it. Where that would be past its end, the head slides along itself as well.
//! The roof carries the arms a few centimetres away from the wire as it leans, so they
//! reach that much further.
//!
//! For this the head's shape hangs on the raised head as a part of its own,
//! `pantograph1_level`. The turn is an animation made from the very one that leans the
//! body, so the two always cancel out. A pantograph that moves plays it through its
//! script, less and less as it goes down, so that a folded one lies on the roof. One
//! that is always up needs no script: there it plays along with the lean itself.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::linkage::{Bone, Linkage};
use super::{ani_text, guess, matrix, part_number, rig_of, script, settings, Spec, FRAMES, TIME};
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
/// The wire stays this far from the ends of the head's flat top.
const SPARE: f64 = 0.05;

/// The number in `pantograph2_level`.
pub fn number(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("pantograph")?;
    rest.strip_suffix("_level")?.parse().ok()
}

/// Whether it's one of the parts of a pantograph that was split here.
pub fn is_part(name: &str) -> bool {
    part_number(name).is_some() || number(name).is_some()
}

/// The number of the split pantograph that `top` holds.
pub fn number_of(nodes: &[NodeInfo], top: usize) -> Option<usize> {
    nodes
        .iter()
        .filter(|n| n.parent == Some(top))
        .find_map(|n| part_number(leaf(&n.node_path)))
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
    low: f64,
    /// Where its head touches the wire at rest.
    contact: f64,
    /// Height of the joint the head turns on.
    joint: f64,
    /// Half the width of the head's flat top.
    half: f64,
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
        let half = half_of(&g.triangles, contact)?;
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
            low: rig.low,
            contact,
            joint: linkage.map_or(contact - 0.1, |l| l.head[1]),
            half,
            linkage,
        })
    };
    super::rigs(mdl, 0).into_iter().filter_map(read).collect()
}

/// Half the width of a head's flat top, where the wire runs. `None` if it has none.
fn half_of(corners: &[[f32; 3]], contact: f64) -> Option<f64> {
    let flat = corners
        .iter()
        .filter(|p| f64::from(p[2]) > contact - 0.03)
        .map(|p| f64::from(p[1]));
    let (lo, hi) = flat.fold((0.0_f64, 0.0_f64), |a, y| (a.0.min(y), a.1.max(y)));
    Some(hi.min(-lo)).filter(|h| *h > 0.05)
}

/// The one that is being set up, whose files aren't written yet. `head` has the
/// corners of its head, raised.
pub(super) fn planned(spec: &Spec, number: usize, head: &[[f32; 3]]) -> Option<Pantograph> {
    let l = spec.linkage.moved_to(spec.high)?;
    Some(Pantograph {
        number,
        moves: spec.moves,
        low: spec.low,
        contact: spec.high,
        joint: l.head[1],
        half: half_of(head, spec.high)?,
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
    /// How much of the way the arms are carried to the side the head goes along.
    along: f64,
}

impl Pantograph {
    pub fn follow(&self, height: f64, furthest: f64) -> Follow<'_> {
        let mut f = Follow {
            of: self,
            height,
            furthest: furthest.abs().max(0.01),
            lift: 0.0,
            along: 1.0,
        };
        let room = self
            .linkage
            .and_then(|l| l.reach())
            .map_or(0.0, |(_, top)| top - self.contact);
        f.lift = f.short(f.furthest).min(room).max(0.0);
        let aside = f.across(f.furthest).abs();
        f.along = ((self.half - SPARE).max(0.0) / aside.max(1e-6)).min(1.0);
        f
    }
}

fn moved(y: f64, z: f64) -> [f64; 16] {
    let mut m = IDENTITY;
    (m[13], m[14]) = (y, z);
    m
}

impl Follow<'_> {
    /// How far below the wire the lean would leave the head.
    fn short(&self, degrees: f64) -> f64 {
        let above = self.of.joint - self.height;
        (above / degrees.to_radians().cos() - above).max(0.0)
    }

    /// How far to the side the head goes: along the wire's side of the track, not
    /// the roof's.
    pub fn across(&self, degrees: f64) -> f64 {
        let above = self.of.joint - self.height + self.short(degrees);
        -degrees.to_radians().sin() * above * self.along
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

    /// The same for the head's shape, as the raised head sees it.
    fn head(&self, degrees: f64) -> [f64; 16] {
        let back = |m: [f64; 16]| invert(&m).unwrap_or(IDENTITY);
        let level = mat_mul(
            &back(tilt::lean_matrix(self.height, degrees)),
            &moved(self.across(degrees), 0.0),
        );
        mat_mul(&back(self.arm(Bone::Head, degrees)), &level)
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

/// Level the heads of the pantographs that hang on our leaning body, where they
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
    // LOD 0: the heads that get another node on them.
    let mut heads = Vec::new();
    for lod in 0..mdl.lods().len() {
        let nodes = mdl.nodes(lod);
        let tables = lod_node_tables(mdl, lod);
        for top in super::rigs(mdl, lod) {
            let n = number_of(&nodes, top);
            let Some(p) = found.iter().find(|p| Some(p.number) == n) else {
                continue;
            };
            if !tilt::on_our_body(&nodes, top) || is_level(&nodes, top) {
                continue;
            }
            let f = p.follow(height, furthest);
            for i in (0..nodes.len()).filter(|i| nodes[*i].parent == Some(top)) {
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
                let event = if p.moves {
                    format!("{EVENT}{}", p.number)
                } else {
                    tilt::ANIMATION.to_string()
                };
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
        Some(i + heads.iter().filter(|h| **h < i).count())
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
    let way = p.contact - p.low;
    if way < 1e-3 {
        return Ok(None);
    }
    let mut frames = Vec::new();
    let mut at = |z: f64| -> Result<(), String> {
        let pose = l
            .pose(z)
            .and_then(|q| q.into_iter().find(|(b, _)| *b == bone))
            .ok_or("its arms don't reach every height between down and up")?;
        frames.push(((z - p.low) / way * TIME, inside(world, &pose.1)?));
        Ok(())
    };
    for i in 0..=FRAMES {
        at(p.low + way * i as f64 / FRAMES as f64)?;
    }
    for i in 1..=2 {
        at(p.contact + f.lift * f64::from(i) / 2.0)?;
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
        was.push((0..nodes.len()).filter(|i| level(*i).is_none()).collect());
        for i in 0..nodes.len() {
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
                Bone::Head => moved(f.across(degrees), 0.0),
                b => mat_mul(&lean, &f.arm(b, degrees)),
            },
        ));
    }
    out
}
