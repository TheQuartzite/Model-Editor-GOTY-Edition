//! Every file of an import, worked out before any is written.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::geom::{apply3, inverse3, linear, mul3, placement, to_msh, turn_and_rest, M3, ONE};
use super::meta::{self, Meta, Special};
use super::read::{Node, Scene, M4};
use super::textures::{Cache, Source as TexSource};
use super::{material_key, names, node_lods, Files, Source};
use crate::fileops::Done;
use crate::lua::{quote, Edits, Node as LuaNode};
use crate::material::{self, Catalog};
use crate::mdl::{mat_mul, Mdl, IDENTITY};
use crate::mdl_edit::{lod_node_tables, num, set_bounding_box, set_field, world_of};
use crate::msh;
use crate::mtl::type_needs_uv1;
use crate::parts::{self, checked, insert_children, insert_lights, leaf, mat_lua, without_lod};
use crate::path::{reference_to, ResPath, Resolved, Scope};
use crate::scene::invert;
use crate::workspace::{Location, Workspace};
use crate::write::{CommitOptions, WritePlan};

/// What a material of the `.fbx` becomes.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// A new material of this type.
    New(String),
    /// One that is there already.
    Existing(Resolved),
}

/// Where the import goes.
pub enum Target<'a> {
    /// A model of its own at this content path. One that's there already gets the
    /// new shape and keeps its details.
    Model {
        path: &'a str,
        /// Shown in the game, if the model is new.
        title: &'a str,
        /// Visible from and to, for each LOD.
        ranges: &'a [(f64, f64)],
    },
    /// Parts of the model at `at`.
    Parts {
        at: &'a Resolved,
        mdl: &'a Mdl,
        /// Name of the part to attach to; empty for the root.
        parent: &'a str,
        /// Where the `.fbx`'s origin goes, in the model's space.
        position: [f64; 3],
        /// The model's LODs that get the parts.
        lods: &'a [usize],
        /// A part with the same name gets the new shape instead of a twin.
        replace: bool,
    },
}

pub struct Spec<'a> {
    pub files: &'a Files,
    pub target: Target<'a>,
    /// Turn about the vertical axis, in degrees, anticlockwise from above.
    pub turn: f64,
    pub scale: f64,
    /// Parts to leave out, by name.
    pub skip: &'a BTreeSet<String>,
    pub materials: &'a BTreeMap<String, Choice>,
    /// The event each clip belongs to. One that isn't here is left out.
    pub clips: &'a BTreeMap<String, String>,
    /// Write materials and textures that are there already anew.
    pub overwrite_materials: bool,
    /// For showing it before it's written: the mod id that the new files are under.
    pub preview: Option<&'a str>,
}

/// An import, worked out but not written.
#[derive(Debug, Clone, Default)]
pub struct Import {
    /// The content path of the model that's written.
    pub model: String,
    /// The `.mdl`'s new text.
    pub text: String,
    /// The other files by content path.
    pub files: BTreeMap<String, Vec<u8>>,
    /// `mod.json` and `modinfo.json`, when they gain a dependency.
    pub mod_files: Vec<parts::Rewrite>,
    pub notes: Vec<String>,
    /// For each LOD: triangles and parts with a mesh.
    pub lods: Vec<(usize, usize)>,
    /// The box round what came in, in the model's space.
    pub size: Option<([f64; 3], [f64; 3])>,
    pub what: String,
}

/// The name a node gets.
pub fn part_name(raw: &str) -> String {
    let base = names::split(raw).base;
    let base = names::lod(base).0;
    // A name that's a path ends in the part's own name.
    let base = base.rsplit('/').next().unwrap_or(base);
    if base.is_empty() {
        "group".into()
    } else {
        names::node(base)
    }
}

/// A node on its way into a model.
struct Out {
    name: String,
    parent: Option<usize>,
    /// Pure turn and place, relative to its parent.
    local: M4,
    /// What the turn left over, which goes into the mesh.
    rest: M3,
    /// The placement with everything in it, relative to its parent.
    full: M4,
    /// From its parent to it, through parts that were left out.
    above: M4,
    src: usize,
}

/// `m` in the turned and scaled space of the model.
fn turned(m: &M4, turn: &M3, back: &M3) -> M4 {
    placement(
        &mul3(&mul3(turn, &linear(m)), back),
        apply3(turn, [m[12], m[13], m[14]]),
    )
}

/// The nodes of one LOD that come along, parents first, and the special ones.
fn tree(s: &Scene, only: Option<usize>, turn: &M3, spec: &Spec) -> (Vec<Out>, Vec<(Out, Special)>) {
    let lods = node_lods(s);
    let here = |i: usize| only.is_none_or(|o| lods[i].unwrap_or(0) == o);
    let first = only.unwrap_or(0) == 0;
    let special: Vec<Option<Special>> = s.nodes.iter().map(meta::of_node).collect();
    let skipped = |n: &Node| spec.skip.contains(&part_name(&n.name));
    let mut keep = vec![false; s.nodes.len()];
    for (i, n) in s.nodes.iter().enumerate().rev() {
        let below = keep[i];
        let own = match &special[i] {
            Some(_) => false,
            None if n.mesh.is_some() => here(i) && !skipped(n),
            // An empty may be there to hang something on.
            None => first && here(i) && !n.helper && n.light.is_none() && !skipped(n),
        };
        // What holds a light or a seat has to be there for it.
        let holds = first && here(i) && (special[i].is_some() || n.light.is_some());
        let holds = holds && !n.parent.is_some_and(|p| skipped(&s.nodes[p]));
        keep[i] = own || below;
        if let (true, Some(p)) = (keep[i] || holds, n.parent) {
            keep[p] = true;
        }
    }
    let mut at: Vec<Option<usize>> = vec![None; s.nodes.len()];
    let mut above = vec![IDENTITY; s.nodes.len()];
    let mut out: Vec<Out> = Vec::new();
    let mut found = Vec::new();
    let back = inverse3(turn).unwrap_or(ONE);
    for (i, n) in s.nodes.iter().enumerate() {
        let is_special = special[i].is_some();
        let wanted = keep[i] && !is_special;
        let gone = n.parent.is_some_and(|p| skipped(&s.nodes[p]));
        let tells = first && here(i) && !gone && (is_special || n.light.is_some());
        if !wanted && !tells {
            continue;
        }
        let parent = n.parent.and_then(|p| at[p]);
        // In the turned and scaled world of the model, less what the parent's mesh
        // took over from its node.
        let over = n.parent.map_or(IDENTITY, |p| above[p]);
        let whole = mat_mul(&over, &turned(&n.local, turn, &back));
        // A part that's left out isn't there to be attached to.
        if wanted
            && skipped(n)
            && !n
                .moves
                .iter()
                .any(|(c, _)| spec.clips.contains_key(&s.clips[*c]))
        {
            at[i] = parent;
            above[i] = whole;
            continue;
        }
        let (l, t) = (linear(&whole), [whole[12], whole[13], whole[14]]);
        let up = parent.map_or(ONE, |p| out[p].rest);
        let (l, t) = (mul3(&up, &l), apply3(&up, t));
        let (q, rest) = turn_and_rest(&l);
        let node = |name| Out {
            name,
            parent,
            local: placement(&q, t),
            rest,
            full: placement(&l, t),
            above: over,
            src: i,
        };
        if let Some(k) = special[i].clone().filter(|_| tells) {
            found.push((node(part_name(&n.name)), k));
        }
        if wanted {
            at[i] = Some(out.len());
            out.push(node(part_name(&n.name)));
        } else if tells && n.light.is_some() && !is_special {
            // A bare light: the entry goes on what it's attached to.
            found.push((node(part_name(&n.name)), Special::Unsupported));
        }
    }
    (out, found)
}

/// Gives nodes their names: unique within a LOD, the same in every LOD.
struct Namer {
    taken: BTreeSet<String>,
    given: HashMap<(String, usize), String>,
}

impl Namer {
    fn name(&mut self, out: &mut [Out]) {
        let mut count: HashMap<String, usize> = HashMap::new();
        for o in out {
            let n = count.entry(o.name.clone()).or_default();
            let key = (o.name.clone(), *n);
            *n += 1;
            if !self.given.contains_key(&key) {
                let free = (1..)
                    .map(|i| match i {
                        1 => o.name.clone(),
                        i => format!("{}_{i}", o.name),
                    })
                    .find(|n| !self.taken.contains(n))
                    .expect("there is always a free number");
                self.taken.insert(free.clone());
                self.given.insert(key.clone(), free);
            }
            o.name = self.given[&key].clone();
        }
    }
}

struct Builder<'a> {
    ws: &'a Workspace,
    cat: &'a Catalog,
    cache: &'a Cache,
    spec: &'a Spec<'a>,
    /// Content path of the model.
    model: String,
    /// Its folder, ending in `/` unless empty.
    dir: String,
    files: BTreeMap<String, Vec<u8>>,
    /// The model is there already and gets a new shape.
    again: bool,
    /// Materials that were left as they are in the mod.
    kept: BTreeSet<String>,
    /// Files that may be replaced, as nothing else uses them.
    own: BTreeSet<String>,
    mods: BTreeSet<String>,
    notes: BTreeSet<String>,
    /// Material name → how the model writes it, and its type if it's a new one.
    written: BTreeMap<String, (String, Option<String>)>,
    /// (scene, mesh, what's baked in) → its file.
    meshes: HashMap<(usize, usize, usize, String), Resolved>,
}

fn current(path: &str) -> Resolved {
    Resolved {
        scope: Scope::Current,
        content_path: path.to_string(),
    }
}

impl Builder<'_> {
    fn disk(&self, path: &str) -> PathBuf {
        self.ws.current.content_dir().join(path)
    }

    /// Store a file as `folder/stem.end`, or with a number if that's another's.
    fn put(&mut self, folder: &str, stem: &str, end: &str, bytes: Vec<u8>) -> String {
        let dir = self.dir.clone();
        let path = (1..)
            .map(|i| match i {
                1 => format!("{dir}{folder}/{stem}{end}"),
                i => format!("{dir}{folder}/{stem}_{i}{end}"),
            })
            .find(|p| match self.files.get(p) {
                Some(b) => *b == bytes,
                None => {
                    self.own.contains(p)
                        || match std::fs::read(self.disk(p)) {
                            Ok(b) => b == bytes,
                            Err(_) => !self.disk(p).exists(),
                        }
                }
            })
            .expect("there is always a free number");
        self.files.insert(path.clone(), bytes);
        path
    }

    /// How the file at `from` writes a path to `to`. `None` is the model itself.
    fn refer(&self, from: Option<&str>, to: &Resolved) -> String {
        let place = |r: &Resolved| match (self.spec.preview, &r.scope) {
            // The new files of a preview sit in a mod of their own.
            (Some(id), Scope::Current) if self.files.contains_key(&r.content_path) => Resolved {
                scope: Scope::Mod(id.to_string()),
                ..r.clone()
            },
            _ => r.clone(),
        };
        let own = |r: Resolved| match (&r.scope, &self.ws.current_id) {
            (Scope::Current, Some(id)) if from.is_some() && self.spec.preview.is_some() => {
                Resolved {
                    scope: Scope::Mod(id.clone()),
                    ..r
                }
            }
            _ => r,
        };
        let here = match (from, self.spec.preview) {
            (Some(f), Some(id)) => Resolved {
                scope: Scope::Mod(id.to_string()),
                content_path: f.to_string(),
            },
            (f, _) => current(f.unwrap_or(&self.model)),
        };
        reference_to(&here, &own(place(to)))
    }

    /// `r` as seen from the open mod, noting the mod it needs.
    fn outside(&mut self, r: Resolved) -> Resolved {
        if self.ws.is_current(&r.scope) {
            return Resolved {
                scope: Scope::Current,
                ..r
            };
        }
        if let Scope::Mod(id) = &r.scope {
            self.mods.insert(id.clone());
        }
        r
    }

    fn there(&self, r: &Resolved) -> bool {
        matches!(self.ws.locate(r), Location::Found(_))
    }

    /// How the model writes the material called `raw` in the `.fbx`.
    fn material(&mut self, raw: Option<&str>) -> String {
        let key = raw.map_or_else(|| "plain".to_string(), material_key);
        if let Some((w, _)) = self.written.get(&key) {
            return w.clone();
        }
        let named = names::path(&key, ".mtl");
        let choice = self.spec.materials.get(&key).cloned();
        let existing = match (&choice, &named) {
            (Some(Choice::Existing(r)), _) => Some(r.clone()),
            (None, Some(r)) if self.there(r) => Some(r.clone()),
            _ => None,
        };
        if let Some(r) = existing {
            let r = self.outside(r);
            let w = self.refer(None, &r);
            self.written.insert(key, (w.clone(), None));
            return w;
        }
        let found = self
            .spec
            .files
            .materials
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let kind = match choice {
            Some(Choice::New(t)) => t,
            _ if found.type_name.is_empty() => "PHYSICAL".to_string(),
            _ => found.type_name.clone(),
        };
        // A path in this mod says where the material goes; elsewhere can't be written to.
        let place = named
            .filter(|r| r.scope == Scope::Current)
            .map(|r| r.content_path);
        let stem = names::file(key.rsplit('/').next().unwrap_or(&key));
        let path = place.unwrap_or_else(|| format!("{}mat/{stem}.mtl", self.dir));
        // Those of a model that's imported again stay as they were set up.
        if self.again && !self.spec.overwrite_materials && self.disk(&path).is_file() {
            self.kept.insert(key.clone());
            let w = self.refer(None, &current(&path));
            self.written.insert(key, (w.clone(), None));
            return w;
        }
        let text = match self.material_text(&path, &stem, &kind, &found.maps) {
            Ok(t) => t,
            Err(e) => {
                self.notes.insert(format!("Material \"{key}\": {e}."));
                material::blank(&kind)
            }
        }
        .into_bytes();
        // One of the same name that's there already belongs to something else.
        let base = path.trim_end_matches(".mtl");
        let path = (1..)
            .map(|i| match i {
                1 => path.clone(),
                i => format!("{base}_{i}.mtl"),
            })
            .find(|p| match self.files.get(p) {
                Some(b) => *b == text,
                None => {
                    self.spec.overwrite_materials
                        || !self.disk(p).exists()
                        || std::fs::read(self.disk(p)).is_ok_and(|b| b == text)
                }
            })
            .expect("there is always a free number");
        self.files.insert(path.clone(), text);
        let at = current(&path);
        let w = self.refer(None, &at);
        self.written.insert(key, (w.clone(), Some(kind)));
        w
    }

    fn material_text(
        &mut self,
        path: &str,
        stem: &str,
        kind: &str,
        maps: &BTreeMap<String, TexSource>,
    ) -> Result<String, String> {
        let mut text = material::blank(kind);
        let Some(info) = self.cat.get(kind).cloned() else {
            return Err(format!(
                "the type {kind} isn't known, so it has no textures"
            ));
        };
        let see_through = info.takes("map_albedo_opacity") || info.takes("map_color_alpha");
        for map in &info.maps {
            let suffix = material::map_suffix(map);
            let source = maps.get(map).or_else(|| match suffix {
                // Whatever the type calls its colour.
                "alb" if material::plain_colour(map).is_some() => maps.get(if see_through {
                    "map_albedo_opacity"
                } else {
                    "map_albedo"
                }),
                _ => None,
            });
            let made = match source {
                Some(s) => match self.cache.make(map, s) {
                    Ok(m) => Some((s.clone(), m)),
                    Err(e) => {
                        self.notes
                            .insert(format!("Picture {e}. A plain one was used."));
                        None
                    }
                },
                None => None,
            };
            let target = match made {
                Some((s, m)) => {
                    // One that's in the mod or the game already is used where it is.
                    let there = match &s {
                        TexSource::Picture(super::textures::Picture::File(f))
                            if matches!(m.0, "dds" | "tga") =>
                        {
                            self.ws.resolve_file(f).filter(|r| {
                                let e = r.content_path.to_ascii_lowercase();
                                e.ends_with(m.0)
                            })
                        }
                        _ => None,
                    };
                    match there {
                        Some(r) => self.outside(r),
                        None => {
                            let own = match &s {
                                TexSource::Picture(p) => {
                                    let n = p.name();
                                    names::file(n.rsplit_once('.').map_or(&*n, |(a, _)| a))
                                }
                                _ => format!("{stem}_{suffix}"),
                            };
                            let end = format!(".{}", m.0);
                            if self.spec.overwrite_materials {
                                self.own.insert(format!("{}mat/tex/{own}{end}", self.dir));
                            }
                            current(&self.put("mat/tex", &own, &end, m.1.clone()))
                        }
                    }
                }
                None if material::is_optional(map) => continue,
                None => match material::plain_file(map) {
                    Some((ext, b)) => {
                        let end = format!(".{ext}");
                        current(&self.put("mat/tex", &format!("{stem}_{suffix}"), &end, b))
                    }
                    None => {
                        self.notes.insert(format!(
                            "Material \"{stem}\" is of a type that needs a {map} texture, and none was found. Add one in the Materials panel."
                        ));
                        continue;
                    }
                },
            };
            let w = self.refer(Some(path), &target);
            text = material::set_texture(&text, map, &w, self.cat)?;
            let two = match self.ws.locate(&target) {
                _ if map != "map_normal" => false,
                _ if self.files.contains_key(&target.content_path) => {
                    two_channel(&self.files[&target.content_path])
                }
                Location::Found(f) => material::is_two_channel(&f),
                _ => false,
            };
            if two {
                text = material::set_texture_option(&text, map, "redGreen", Some("true"))?;
            }
        }
        Ok(text)
    }

    /// The mesh of `n` with `rest` baked in: how the model writes it, and the
    /// materials of its parts.
    fn mesh(
        &mut self,
        scene: usize,
        lod: usize,
        n: &Node,
        o: &Out,
        shared: bool,
    ) -> Option<(String, Vec<String>)> {
        let s = &self.spec.files.scenes[scene];
        let id = n.mesh?;
        let m = &s.meshes[id];
        if m.parts.is_empty() {
            return None;
        }
        let by = mul3(&o.rest, &self.shape_turn());
        let key = (scene, id, lod, format!("{:.5?}", by));
        let data_name = names::split(&m.name).base;
        let file = match self.meshes.get(&key) {
            Some(f) => f.clone(),
            None => {
                let raw = [data_name, names::split(&n.name).base]
                    .into_iter()
                    .find(|n| n.contains('/'));
                let named = raw.and_then(|r| {
                    names::path(
                        names::lod(names::without_number(r)).0,
                        &format!("_lod{lod}.msh"),
                    )
                });
                let file = match named {
                    Some(r) if self.there(&r) => self.outside(r),
                    named => {
                        let raw = to_msh(m, &by);
                        if m.uvs.is_empty() {
                            self.notes.insert(format!(
                                "\"{}\" has no UVs, so textures can't be laid on it.",
                                o.name
                            ));
                        }
                        let (text, blob) = raw.write();
                        let stem = match named.filter(|r| r.scope == Scope::Current) {
                            Some(r) => r.content_path,
                            None => {
                                // A mesh that several objects share goes by its own name.
                                let base = match shared && !data_name.is_empty() {
                                    true => part_name(data_name),
                                    false => o.name.clone(),
                                };
                                let base = names::file(&base);
                                self.free_mesh(&base, lod, text.as_bytes(), &blob)
                            }
                        };
                        self.files.insert(msh::blob_path(&stem), blob);
                        self.files.insert(stem.clone(), text.into_bytes());
                        current(&stem)
                    }
                };
                self.meshes.insert(key, file.clone());
                file
            }
        };
        let materials = m
            .parts
            .iter()
            .map(|p| {
                let raw = n.materials.get(p.slot).copied().flatten();
                let raw = raw.map(|i| s.materials[i].name.clone());
                let w = self.material(raw.as_deref());
                let kind = raw.and_then(|r| self.written.get(&material_key(&r))?.1.clone());
                if m.uvs1.is_empty() && kind.as_deref().is_some_and(type_needs_uv1) {
                    self.notes.insert(format!(
                        "\"{}\" has a material that needs a second UV map, which it doesn't have. The game may refuse it.",
                        o.name
                    ));
                }
                w
            })
            .collect();
        Some((self.refer(None, &file), materials))
    }

    /// A name for a mesh that isn't another one's.
    fn free_mesh(&self, base: &str, lod: usize, text: &[u8], blob: &[u8]) -> String {
        (1..)
            .map(|i| match i {
                1 => format!("{}msh/{base}_lod{lod}.msh", self.dir),
                i => format!("{}msh/{base}_{i}_lod{lod}.msh", self.dir),
            })
            .find(|p| {
                let b = msh::blob_path(p);
                match (self.files.get(p), self.files.get(&b)) {
                    (Some(x), Some(y)) => x == text && y == blob,
                    (None, None) => {
                        let same = |p: &str, new: &[u8]| {
                            std::fs::read(self.disk(p)).is_ok_and(|old| old == new)
                        };
                        self.own.contains(p)
                            || !self.disk(p).exists() && !self.disk(&b).exists()
                            || same(p, text) && same(&b, blob)
                    }
                    _ => false,
                }
            })
            .expect("there is always a free number")
    }

    /// The turn and scale that every mesh gets.
    fn shape_turn(&self) -> M3 {
        world_turn(self.spec.turn, self.spec.scale)
    }

    /// The `animations` of a node: `event = { … }, …`.
    fn animations(&mut self, s: &Scene, o: &Out, up: &M3) -> String {
        let n = &s.nodes[o.src];
        let turn = self.shape_turn();
        let back = inverse3(&turn).unwrap_or(ONE);
        let unrest = inverse3(&o.rest).unwrap_or(ONE);
        let still = invert(&o.local).unwrap_or(IDENTITY);
        let mut out = String::new();
        let mut done = HashSet::new();
        for (clip, keys) in &n.moves {
            let Some(event) = self.spec.clips.get(&s.clips[*clip]).cloned() else {
                continue;
            };
            if !done.insert(event.clone()) {
                continue;
            }
            let (mut times, mut transfs) = (Vec::new(), String::new());
            for (t, m) in keys {
                let m = mat_mul(&o.above, &turned(m, &turn, &back));
                let l = mul3(&mul3(up, &linear(&m)), &unrest);
                let p = apply3(up, [m[12], m[13], m[14]]);
                // The game plays it on top of the node's own placement.
                let k = mat_mul(&still, &placement(&l, p));
                times.push(num(*t));
                transfs += &format!("\t\t{},\n", mat_lua(&k));
            }
            let text = format!(
                "function data()\nreturn {{\n\ttimes = {{ {} }},\n\ttransfs = {{\n{transfs}\t}},\n}}\nend\n",
                times.join(", ")
            );
            let stem = names::file(&o.name);
            let path = self.put(&format!("ani/{event}"), &stem, ".ani", text.into_bytes());
            let w = self.refer(None, &current(&path));
            out += &format!(
                "{event} = {{ params = {{ id = {} }}, type = \"FILE_REF\" }}, ",
                quote(&w)
            );
        }
        out
    }

    /// Special objects and lights as metadata. `root` is what they're on without a
    /// parent of their own.
    fn metadata(
        &mut self,
        s: &Scene,
        nodes: &[Out],
        found: &[(Out, Special)],
        root: &str,
        meta: &mut Meta,
        boxes: &mut BTreeMap<&'static str, ([f64; 3], [f64; 3], M4)>,
    ) {
        let on = |o: &Out| o.parent.map_or(root, |p| &nodes[p].name).to_string();
        for (i, (o, kind)) in found.iter().enumerate() {
            let n = &s.nodes[o.src];
            let raw = names::split(&n.name).base;
            if let Some(l) = &n.light {
                meta.lights.push(meta::light(raw, &on(o), &o.full, l));
                continue;
            }
            match kind {
                Special::Seat { animation, crew } => {
                    meta.seats
                        .push(meta::seat(&on(o), &o.full, animation, *crew))
                }
                Special::Emitter => meta.emitters.push(meta::emitter(raw, &on(o), &o.full)),
                Special::Label => {
                    // The outer of the two is the corner the label starts from.
                    let inner = found[i + 1..].iter().find(|(x, k)| {
                        *k == Special::Label && s.nodes[x.src].parent == Some(o.src)
                    });
                    let has_outer = found
                        .iter()
                        .any(|(x, k)| *k == Special::Label && n.parent == Some(x.src));
                    match inner {
                        Some((x, _)) => meta.labels.push(meta::label(&on(o), &o.full, &x.full)),
                        None if has_outer => {}
                        None => {
                            self.notes.insert(format!(
                                "The label \"{raw}\" needs a second |label object inside it for its other corner, so it was left out."
                            ));
                        }
                    }
                }
                Special::BoundingBox | Special::Extent | Special::Collider => {
                    let Some(m) = n.mesh.map(|m| &s.meshes[m]) else {
                        continue;
                    };
                    // In the model's space, through the parents.
                    let mut at = o.local;
                    let mut p = o.parent;
                    while let Some(i) = p {
                        at = mat_mul(&nodes[i].local, &at);
                        p = nodes[i].parent;
                    }
                    let by = mul3(&o.rest, &self.shape_turn());
                    let is_box = *kind == Special::Collider;
                    let mut b = Bounds::default();
                    for v in &m.positions {
                        let v = apply3(&by, *v);
                        // A collider may stand at an angle; the others can't.
                        b.add(if is_box { v } else { parts::apply(&at, v) });
                    }
                    if let Some((lo, hi)) = b.0 {
                        let key = match kind {
                            Special::BoundingBox => "bounding_box",
                            Special::Extent => "extent",
                            _ => "collider",
                        };
                        boxes.insert(key, (lo, hi, at));
                    }
                }
                Special::Unsupported => {
                    self.notes.insert(format!(
                        "\"{raw}\" stands for a draft animal, which this editor doesn't bring over."
                    ));
                }
            }
        }
    }
}

fn two_channel(b: &[u8]) -> bool {
    b.len() > 148
        && &b[..4] == b"DDS "
        && match &b[84..88] {
            b"ATI2" | b"BC5U" | b"BC5S" => true,
            b"DX10" => matches!(b[128], 82..=84),
            _ => false,
        }
}

fn world_turn(degrees: f64, scale: f64) -> M3 {
    let (s, c) = degrees.to_radians().sin_cos();
    // Exact quarter turns stay exact.
    let r = |v: f64| {
        if (v - v.round()).abs() < 1e-12 {
            v.round()
        } else {
            v
        }
    };
    let (s, c) = (r(s) * scale, r(c) * scale);
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, scale]]
}

#[derive(Default, Clone, Copy)]
struct Bounds(Option<([f64; 3], [f64; 3])>);

impl Bounds {
    fn add(&mut self, p: [f64; 3]) {
        let (lo, hi) = self.0.get_or_insert((p, p));
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }

    /// Rounded outwards to whole millimetres.
    fn rounded(&self) -> Option<([f64; 3], [f64; 3])> {
        let (lo, hi) = self.0?;
        Some((
            lo.map(|v| (v * 1000.0 + 1e-3).floor() / 1000.0),
            hi.map(|v| (v * 1000.0 - 1e-3).ceil() / 1000.0),
        ))
    }
}

/// Where each LOD usually starts and ends, by how many there are.
pub fn default_ranges(n: usize) -> Vec<(f64, f64)> {
    const ENDS: [f64; 4] = [100.0, 250.0, 600.0, 2000.0];
    let from_end = |i: usize| ENDS[ENDS.len() - 1 - (n - 1 - i).min(ENDS.len() - 1)];
    (0..n)
        .map(|i| (if i == 0 { 0.0 } else { from_end(i - 1) }, from_end(i)))
        .collect()
}

/// The event an animation is for, from its name in the file: `Door|open_doors#2`
/// is `open_doors`.
pub fn event_name(clip: &str) -> String {
    let name = clip.split('#').next().unwrap_or_default();
    let name = name.rsplit('|').next().unwrap_or(name);
    let n = names::node(names::without_number(name.trim())).replace('-', "_");
    if n.starts_with(|c: char| c.is_ascii_digit()) {
        format!("clip_{n}")
    } else {
        n
    }
}

/// `body` → `Body`, `class_37` → `Class 37`.
pub fn title_of(stem: &str) -> String {
    let s = stem.replace(['_', '-'], " ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Where the official editor would put a model from a folder named `a-b-name` or
/// `a-b+name`. `None` if the folder isn't named that way.
pub fn official_place(file: &Path) -> Option<String> {
    let dir = file.parent()?.file_name()?.to_str()?;
    let (folders, name, own) = match dir.split_once('+') {
        Some((f, n)) => (f, n, false),
        None => dir.rsplit_once('-').map(|(f, n)| (f, n, true))?,
    };
    const TOP: [&str; 8] = [
        "vehicle",
        "assets",
        "infrastructure",
        "buildings",
        "characters",
        "animal",
        "industries",
        "stations",
    ];
    if !TOP.contains(&folders.split('-').next()?) {
        return None;
    }
    let path = folders.split('-').map(names::file).collect::<Vec<_>>();
    let n = names::file(name);
    Some(match own {
        true => format!("{}/{n}/{n}.mdl", path.join("/")),
        false => format!("{}/{n}.mdl", path.join("/")),
    })
}

/// One LOD's nodes with everything they need written.
struct Built {
    nodes: Vec<Out>,
    /// The mesh and materials of each.
    meshes: Vec<Option<(String, Vec<String>)>>,
    animations: Vec<String>,
}

impl Built {
    /// `node` and what's below it as Lua, one per line.
    fn text(&self, i: usize, local: &M4, tabs: usize, skip: &HashSet<usize>) -> String {
        let t = "\t".repeat(tabs);
        let o = &self.nodes[i];
        let mut s = format!("{{\n{t}\tname = {},\n", quote(&o.name));
        if let Some((mesh, materials)) = &self.meshes[i] {
            s += &format!("{t}\tmesh = {},\n", quote(mesh));
            s += &format!("{t}\tmaterials = {},\n", list(materials));
        }
        let a = self.animations[i].trim_end_matches(", ");
        if !a.is_empty() {
            s += &format!("{t}\tanimations = {{ {a} }},\n");
        }
        s += &format!("{t}\ttransf = {},\n", mat_lua(local));
        let below = self.children(Some(i), tabs + 2, skip);
        if !below.is_empty() {
            s += &format!("{t}\tchildren = {{\n");
            for c in below {
                s += &format!("{t}\t\t{c},\n");
            }
            s += &format!("{t}\t}},\n");
        }
        s + &t + "}"
    }

    fn children(&self, of: Option<usize>, tabs: usize, skip: &HashSet<usize>) -> Vec<String> {
        (0..self.nodes.len())
            .filter(|k| self.nodes[*k].parent == of && !skip.contains(k))
            .map(|k| self.text(k, &self.nodes[k].local, tabs, skip))
            .collect()
    }
}

fn list(items: &[String]) -> String {
    let v: Vec<String> = items.iter().map(|m| quote(m)).collect();
    format!("{{ {} }}", v.join(", "))
}

/// Paths in `text` of files in the open mod.
fn files_of(src: &str, at: &str) -> BTreeSet<String> {
    let Ok(m) = Mdl::parse(src) else {
        return BTreeSet::new();
    };
    let mut out = BTreeSet::new();
    for (s, _) in m.file.all_strings() {
        if !s.ends_with(".msh") && !s.ends_with(".ani") {
            continue;
        }
        if let Ok(p) = ResPath::parse(s) {
            let r = p.resolve(at, &Scope::Current);
            if r.scope == Scope::Current {
                out.insert(msh::blob_path(&r.content_path));
                out.insert(r.content_path);
            }
        }
    }
    out
}

/// Work out every file of the import. Nothing is written.
pub fn build(ws: &Workspace, cat: &Catalog, cache: &Cache, spec: &Spec) -> Result<Import, String> {
    if !(spec.scale.is_finite() && spec.scale > 0.0) {
        return Err("the scale has to be more than 0".into());
    }
    let model = match &spec.target {
        Target::Model { path, .. } => path.to_string(),
        Target::Parts { at, .. } => at.content_path.clone(),
    };
    let old = match &spec.target {
        Target::Model { .. } => std::fs::read_to_string(ws.current.content_dir().join(&model)).ok(),
        Target::Parts { .. } => None,
    };
    let mut b = Builder {
        ws,
        cat,
        cache,
        spec,
        dir: model
            .rsplit_once('/')
            .map_or(String::new(), |(d, _)| format!("{d}/")),
        again: old.is_some(),
        kept: BTreeSet::new(),
        own: old
            .as_ref()
            .map(|t| files_of(t, &model))
            .unwrap_or_default(),
        model,
        files: BTreeMap::new(),
        mods: BTreeSet::new(),
        notes: spec.files.notes.iter().cloned().collect(),
        written: BTreeMap::new(),
        meshes: HashMap::new(),
    };
    for (name, f) in &spec.files.materials {
        if !f.missing.is_empty() && !matches!(spec.materials.get(name), Some(Choice::Existing(_))) {
            b.notes.insert(format!(
                "Not found on this computer: {} (material \"{name}\"). Put it beside the .fbx and load that again, or choose it in the Materials panel afterwards.",
                f.missing.join(", ")
            ));
        }
    }
    match &spec.target {
        Target::Model { title, ranges, .. } => new_model(b, title, ranges, old),
        Target::Parts { .. } => into_model(b),
    }
}

/// The nodes of every LOD of the `.fbx`, named but without meshes.
type Trees = Vec<(Source, Vec<Out>, Vec<(Out, Special)>)>;

fn trees(b: &Builder, namer: &mut Namer) -> Result<Trees, String> {
    let turn = b.shape_turn();
    let mut out = Vec::new();
    for l in &b.spec.files.lods {
        let s = &b.spec.files.scenes[l.scene];
        let (mut nodes, found) = tree(s, l.only, &turn, b.spec);
        namer.name(&mut nodes);
        out.push((*l, nodes, found));
    }
    let any = |(l, n, _): &(Source, Vec<Out>, Vec<_>)| {
        let s = &b.spec.files.scenes[l.scene];
        n.iter().any(|o| s.nodes[o.src].mesh.is_some())
    };
    if !out.iter().any(any) {
        return Err("tick at least one part to import".into());
    }
    Ok(out)
}

/// Meshes, materials and animations for one LOD's nodes.
fn fill(b: &mut Builder, l: Source, lod: usize, nodes: Vec<Out>) -> Built {
    let files = b.spec.files;
    let s = &files.scenes[l.scene];
    let mut uses: HashMap<usize, usize> = HashMap::new();
    for m in nodes.iter().filter_map(|o| s.nodes[o.src].mesh) {
        *uses.entry(m).or_default() += 1;
    }
    let lods = node_lods(s);
    let mut meshes = Vec::new();
    let mut animations = Vec::new();
    for o in &nodes {
        let n = &s.nodes[o.src];
        // A parent that only came along to hold something has no shape here.
        let shown = l.only.is_none_or(|x| lods[o.src].unwrap_or(0) == x)
            && !b.spec.skip.contains(&part_name(&n.name));
        let shared = n.mesh.is_some_and(|m| uses[&m] > 1);
        meshes.push(shown.then(|| b.mesh(l.scene, lod, n, o, shared)).flatten());
        let up = o.parent.map_or(ONE, |p| nodes[p].rest);
        let a = b.animations(s, o, &up);
        animations.push(a);
    }
    Built {
        nodes,
        meshes,
        animations,
    }
}

/// Triangles, parts, and the box round them placed by `top`.
fn measure(b: &Builder, l: Source, built: &Built, top: &M4, all: &mut Bounds) -> (usize, usize) {
    let s = &b.spec.files.scenes[l.scene];
    let turn = b.shape_turn();
    let mut world: Vec<M4> = Vec::new();
    let (mut tris, mut n) = (0, 0);
    for (o, mesh) in built.nodes.iter().zip(&built.meshes) {
        let up = o.parent.map_or(top, |p| &world[p]);
        let w = mat_mul(up, &o.local);
        world.push(w);
        let (Some(m), true) = (s.nodes[o.src].mesh, mesh.is_some()) else {
            continue;
        };
        let m = &s.meshes[m];
        let by = mul3(&o.rest, &turn);
        n += 1;
        tris += m.parts.iter().map(|p| p.corners.len() / 3).sum::<usize>();
        for p in &m.positions {
            all.add(parts::apply(&w, apply3(&by, *p)));
        }
    }
    (tris, n)
}

fn new_model(
    mut b: Builder,
    title: &str,
    ranges: &[(f64, f64)],
    old: Option<String>,
) -> Result<Import, String> {
    const ROOT: &str = "RootNode";
    let mut namer = Namer {
        taken: [ROOT.to_string()].into(),
        given: HashMap::new(),
    };
    let trees = trees(&b, &mut namer)?;
    let old_mdl = old.map(Mdl::parse).transpose().map_err(|e| {
        format!("there is a model there already, and it can't be read ({e}). Pick another name")
    })?;
    let defaults = default_ranges(trees.len());
    let mut lods = String::new();
    let mut counts = Vec::new();
    let mut size = Bounds::default();
    let mut meta = Meta::default();
    let mut boxes = BTreeMap::new();
    for (i, (l, nodes, found)) in trees.into_iter().enumerate() {
        let files = b.spec.files;
        b.metadata(
            &files.scenes[l.scene],
            &nodes,
            &found,
            ROOT,
            &mut meta,
            &mut boxes,
        );
        let mut built = fill(&mut b, l, i, nodes);
        if let Some(m) = &old_mdl {
            keep_materials(m, i, &mut built);
        }
        counts.push(measure(&b, l, &built, &IDENTITY, &mut size));
        let (from, to) = ranges.get(i).copied().unwrap_or(defaults[i]);
        let inside: String = built
            .children(None, 5, &HashSet::new())
            .iter()
            .map(|c| format!("\t\t\t\t\t{c},\n"))
            .collect();
        lods += &format!(
            "\t\t{{\n\t\t\tnode = {{\n\t\t\t\tname = \"{ROOT}\",\n\t\t\t\ttransf = {},\n\t\t\t\tchildren = {{\n{inside}\t\t\t\t}},\n\t\t\t}},\n\t\t\tstatic = false,\n\t\t\tvisibleFrom = {},\n\t\t\tvisibleTo = {},\n\t\t}},\n",
            mat_lua(&IDENTITY),
            num(from),
            num(to)
        );
    }
    let lods = format!("{{\n{lods}\t}}");
    let v = |p: [f64; 3]| format!("{{ {} }}", p.map(num).join(", "));
    let pair =
        |(lo, hi): ([f64; 3], [f64; 3])| format!("{{ bbMax = {}, bbMin = {} }}", v(hi), v(lo));
    let around = size.rounded().unwrap_or_default();
    let bounding = boxes
        .get("bounding_box")
        .map_or(around, |(lo, hi, _)| (*lo, *hi));
    let extent = boxes.get("extent").map(|(lo, hi, _)| pair((*lo, *hi)));
    let own_collider = boxes
        .get("collider")
        .map(|(lo, hi, at)| meta::collider(*lo, *hi, at));
    let stem = b.model.rsplit('/').next().unwrap_or(&b.model).to_string();
    let text = match &old_mdl {
        // Only the shape is new. What was set up in the editor stays.
        Some(m) => {
            let src = &m.file.src;
            let root = &m.file.root;
            let mut e = Edits::new();
            set_field(&mut e, src, root, "lods", &lods);
            set_field(&mut e, src, root, "boundingInfo", &pair(bounding));
            if let Some(c) = &own_collider {
                set_field(&mut e, src, root, "collider", c);
            }
            let text = checked(e, src)?;
            lost_names(&mut b, m, &text);
            text
        }
        None => {
            let mut blocks = vec![(
                "description",
                format!(
                    "{{\n\t\t\tname = _({}),\n\t\t\tdescription = _(\"\"),\n\t\t}}",
                    quote(title)
                ),
            )];
            blocks.extend(extent.map(|e| ("extent", e)));
            blocks.extend(meta.blocks());
            let blocks: String = blocks
                .iter()
                .map(|(k, v)| format!("\t\t{k} = {v},\n"))
                .collect();
            let collider =
                own_collider.unwrap_or_else(|| meta::collider(around.0, around.1, &IDENTITY));
            let text = format!(
                "function data()\nreturn {{\n\tboundingInfo = {},\n\tcollider = {collider},\n\tlods = {lods},\n\tmetadata = {{\n{blocks}\t}},\n\tversion = 2,\n}}\nend\n",
                pair(bounding)
            );
            Mdl::parse(text.clone()).map_err(|e| format!("the model came out unreadable: {e}"))?;
            text
        }
    };
    let what = match old_mdl {
        Some(_) => format!("Updated {stem} from the .fbx"),
        None => format!("Imported {stem}"),
    };
    finish(b, text, counts, size, what)
}

/// Parts that the model has already keep the materials they were given there.
fn keep_materials(old: &Mdl, lod: usize, built: &mut Built) {
    if lod >= old.lods().len() {
        return;
    }
    let placed = old.placed_nodes(lod);
    for (o, mesh) in built.nodes.iter().zip(&mut built.meshes) {
        let Some((_, materials)) = mesh else { continue };
        let was = placed.iter().find(|p| leaf(&p.node_path) == o.name);
        if let Some(p) = was.filter(|p| p.materials.len() == materials.len()) {
            *materials = p.materials.clone();
        }
    }
}

/// Say which parts the model's details still mention, though they are gone.
fn lost_names(b: &mut Builder, old: &Mdl, text: &str) {
    let Ok(new) = Mdl::parse(text.to_string()) else {
        return;
    };
    let of = |m: &Mdl| -> BTreeSet<String> {
        m.nodes(0)
            .iter()
            .map(|n| leaf(&n.node_path).to_string())
            .collect()
    };
    let (was, now) = (of(old), of(&new));
    let mut lost = BTreeSet::new();
    fn visit(n: &LuaNode, gone: &dyn Fn(&str) -> bool, out: &mut BTreeSet<String>) {
        if let Some(s) = n.as_str().filter(|s| gone(s)) {
            out.insert(s.to_string());
        }
        for e in n.as_table().into_iter().flat_map(|t| &t.entries) {
            visit(&e.value, gone, out);
        }
    }
    if let Some(m) = new.table().get("metadata") {
        visit(m, &|s| was.contains(s) && !now.contains(s), &mut lost);
    }
    if !lost.is_empty() {
        let l: Vec<String> = lost.into_iter().collect();
        b.notes.insert(format!(
            "The model's details mention parts that the .fbx doesn't have: {}. Name them the same there, or change the details.",
            l.join(", ")
        ));
    }
}

fn into_model(mut b: Builder) -> Result<Import, String> {
    let spec = b.spec;
    let Target::Parts {
        mdl,
        parent,
        position,
        lods,
        replace,
        ..
    } = &spec.target
    else {
        unreachable!("only called for parts");
    };
    if lods.is_empty() {
        return Err("tick at least one LOD to add it to".into());
    }
    let n_lods = mdl.lods().len();
    let there: Vec<_> = (0..n_lods).map(|l| mdl.nodes(l)).collect();
    let mut taken: BTreeSet<String> = there
        .iter()
        .flatten()
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let mut incoming = BTreeSet::new();
    if *replace {
        for (name, _) in spec.files.parts() {
            if !spec.skip.contains(&name) {
                incoming.insert(name);
            }
        }
        // Those keep their name, as they take the place of the part that has it.
        taken.retain(|n| !incoming.contains(n));
    }
    let twin_of = |lod: usize, name: &str| -> Option<usize> {
        if !*replace {
            return None;
        }
        let nodes = &there[lod];
        nodes
            .iter()
            .position(|n| leaf(&n.node_path) == name)
            .or_else(|| {
                let want = without_lod(name);
                nodes
                    .iter()
                    .position(|n| without_lod(leaf(&n.node_path)) == want)
            })
    };
    let mut namer = Namer {
        taken,
        given: HashMap::new(),
    };
    let trees = trees(&b, &mut namer)?;
    let named: Vec<(Source, Vec<Out>)> = trees
        .iter()
        .map(|(l, n, _)| (*l, n.iter().map(copy_of).collect()))
        .collect();
    // Meshes that only the replaced parts use may be written over.
    if *replace {
        let mut ours = BTreeSet::new();
        let mut others = BTreeSet::new();
        for lod in 0..n_lods {
            let names: BTreeSet<&str> = if lods.contains(&lod) {
                source_lod(&named, lod).1.iter().map(|o| &*o.name).collect()
            } else {
                BTreeSet::new()
            };
            for p in mdl.placed_nodes(lod) {
                let Ok(r) = ResPath::parse(&p.mesh) else {
                    continue;
                };
                let r = r.resolve(&b.model, &Scope::Current);
                if r.scope != Scope::Current {
                    continue;
                }
                let mine = names.contains(leaf(&p.node_path));
                let set = if mine { &mut ours } else { &mut others };
                set.insert(msh::blob_path(&r.content_path));
                set.insert(r.content_path);
            }
        }
        b.own.extend(ours.difference(&others).cloned());
    }

    let mut e = Edits::new();
    let src = &mdl.file.src;
    let mut new: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    let mut size = Bounds::default();
    let mut counts = Vec::new();
    let (mut added, mut replaced) = (BTreeSet::new(), BTreeSet::new());
    let mut placed_root = None;
    for &lod in lods.iter().filter(|l| **l < n_lods) {
        if there[lod].is_empty() {
            b.notes.insert(format!(
                "LOD {lod} has no root node, so nothing was added to it."
            ));
            continue;
        }
        let at = if parent.is_empty() {
            0
        } else {
            let want = without_lod(parent);
            let find =
                |f: &dyn Fn(&str) -> bool| there[lod].iter().position(|n| f(leaf(&n.node_path)));
            find(&|n| n == *parent)
                .or_else(|| find(&|n| without_lod(n) == want))
                .unwrap_or_else(|| {
                    b.notes.insert(format!(
                        "LOD {lod} has no \"{parent}\", so there the parts are attached to the root."
                    ));
                    0
                })
        };
        placed_root.get_or_insert_with(|| leaf(&there[lod][at].node_path).to_string());
        let (i, nodes) = source_lod(&named, lod);
        let l = named[i].0;
        let built = fill(&mut b, l, i, nodes.iter().map(copy_of).collect());
        let mut top = IDENTITY;
        top[12..15].copy_from_slice(position);
        let tables = lod_node_tables(mdl, lod);
        let to_parent = |p: usize| {
            invert(&world_of(mdl, lod, p))
                .ok_or("the part to attach to is scaled to nothing, so nothing can go on it")
        };
        // Which nodes of the model take a new shape.
        let mut twins: HashMap<usize, usize> = HashMap::new();
        for (k, o) in built.nodes.iter().enumerate() {
            let has_mesh = |t: &usize| {
                let t = tables[*t].as_table();
                t.is_some_and(|t| t.get("mesh").is_some())
            };
            if let (Some(t), Some((mesh, materials))) =
                (twin_of(lod, &o.name).filter(has_mesh), &built.meshes[k])
            {
                if twins.values().any(|v| *v == t) {
                    continue;
                }
                twins.insert(k, t);
                replaced.insert(o.name.clone());
                set_field(&mut e, src, tables[t], "mesh", &quote(mesh));
                let was = mdl.placed_nodes(lod);
                let was = was.iter().find(|p| p.node == t);
                // Materials given to it in the editor stay, if there are as many.
                if was.is_none_or(|w| w.materials.len() != materials.len()) {
                    set_field(&mut e, src, tables[t], "materials", &list(materials));
                }
            }
        }
        let skip: HashSet<usize> = twins.keys().copied().collect();
        let to_root = mat_mul(&to_parent(at)?, &top);
        for (k, o) in built.nodes.iter().enumerate() {
            if skip.contains(&k) {
                continue;
            }
            // What's below a new part goes along with it.
            let (on, local) = match o.parent {
                None => (at, mat_mul(&to_root, &o.local)),
                Some(p) => match twins.get(&p) {
                    Some(t) => (*t, o.local),
                    None => continue,
                },
            };
            if built.meshes[k].is_none() && *replace && !holds_new(&built, k, &skip) {
                // An empty whose parts all found their place.
                continue;
            }
            new.entry((lod, on)).or_default().push({
                let deep = there[lod][on].node_path.matches('/').count();
                built.text(k, &local, 5 + 2 * deep, &skip)
            });
        }
        for (k, o) in built.nodes.iter().enumerate() {
            if built.meshes[k].is_some() && !skip.contains(&k) {
                added.insert(o.name.clone());
            }
        }
        counts.push(measure(&b, l, &built, &top, &mut size));
    }

    // Lights go on the model; the other special objects describe a model of its own.
    let mut meta = Meta::default();
    let (l, nodes, found) = &trees[0];
    let root = placed_root.unwrap_or_default();
    let root_world = there
        .iter()
        .zip(0..)
        .find_map(|(n, lod)| {
            let i = n.iter().position(|n| leaf(&n.node_path) == root)?;
            Some(world_of(mdl, lod, i))
        })
        .unwrap_or(IDENTITY);
    let files = spec.files;
    let mut top = IDENTITY;
    top[12..15].copy_from_slice(position);
    let to_root = mat_mul(&invert(&root_world).unwrap_or(IDENTITY), &top);
    let lights: Vec<(Out, Special)> = found
        .iter()
        .filter(|(o, _)| files.scenes[l.scene].nodes[o.src].light.is_some())
        .map(|(o, k)| {
            let mut o = copy_of(o);
            if o.parent.is_none() {
                o.full = mat_mul(&to_root, &o.full);
            }
            (o, k.clone())
        })
        .collect();
    if found.len() > lights.len() {
        b.notes.insert(
            "Seats, labels, emitters and boxes in the .fbx only count for a new model, so they were left out.".into(),
        );
    }
    b.metadata(
        &files.scenes[l.scene],
        nodes,
        &lights,
        &root,
        &mut meta,
        &mut BTreeMap::new(),
    );
    insert_children(&mut e, mdl, new)?;
    insert_lights(&mut e, mdl, &meta.lights);
    let mut text = checked(e, src)?;
    if let (Some((mut lo, mut hi)), Some((a, z))) = (mdl.bounding_box(), size.rounded()) {
        let was = (lo, hi);
        for k in 0..3 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(z[k]);
        }
        if (lo, hi) != was {
            let m = Mdl::parse(text).map_err(|e| e.to_string())?;
            text = set_bounding_box(&m, lo, hi).map_err(|e| e.to_string())?;
            b.notes
                .insert("The bounding box was enlarged to hold it.".into());
        }
    }
    let names = |s: &BTreeSet<String>| {
        let v: Vec<&str> = s.iter().map(|s| s.as_str()).collect();
        match v.len() {
            0..=3 => v.join(", "),
            n => format!("{n} parts"),
        }
    };
    let what = match (added.is_empty(), replaced.is_empty()) {
        (true, _) => format!("Replaced {}", names(&replaced)),
        (false, true) => format!("Imported {}", names(&added)),
        _ => format!("Imported {}, replaced {}", names(&added), names(&replaced)),
    };
    finish(b, text, counts, size, what)
}

fn copy_of(o: &Out) -> Out {
    Out {
        name: o.name.clone(),
        ..*o
    }
}

/// Whether something below `k` still has to be put into the model.
fn holds_new(b: &Built, k: usize, skip: &HashSet<usize>) -> bool {
    (0..b.nodes.len()).any(|i| {
        b.nodes[i].parent == Some(k)
            && !skip.contains(&i)
            && (b.meshes[i].is_some() || holds_new(b, i, skip))
    })
}

/// The `.fbx`'s version for a LOD of the model, or its next finer one.
fn source_lod(all: &[(Source, Vec<Out>)], lod: usize) -> (usize, &Vec<Out>) {
    let i = lod.min(all.len() - 1);
    (i, &all[i].1)
}

fn finish(
    mut b: Builder,
    text: String,
    lods: Vec<(usize, usize)>,
    size: Bounds,
    what: String,
) -> Result<Import, String> {
    if let Some((t, _)) = lods.first().filter(|(t, _)| *t > 100_000) {
        b.notes.insert(format!(
            "The nearest LOD has {t} triangles. Urban Games advises 100,000 at most, even for the largest vehicles."
        ));
    }
    if !b.kept.is_empty() {
        let l: Vec<&str> = b.kept.iter().map(|s| s.as_str()).collect();
        b.notes.insert(format!(
            "Materials left as they are in the mod: {}.",
            l.join(", ")
        ));
    }
    for p in b.files.keys().chain([&b.model]) {
        if p.len() >= crate::names::MAX_PATH_LEN {
            b.notes.insert(format!(
                "{p} is a very long path. The game wants them under {} characters.",
                crate::names::MAX_PATH_LEN
            ));
        }
    }
    let mod_files = parts::dependencies(b.ws, &b.mods, &mut b.notes)?;
    Ok(Import {
        model: b.model,
        text,
        files: b.files,
        mod_files,
        notes: b.notes.into_iter().collect(),
        lods,
        size: size.0,
        what,
    })
}

impl Import {
    /// Write everything into the open mod, backing up what is replaced. `before` is
    /// the model's text as it was read, if parts went into one. The result can be
    /// undone with [`crate::fileops::undo`].
    pub fn commit(
        self,
        ws: &Workspace,
        before: Option<&str>,
        backup_dir: &Path,
        protected: Vec<PathBuf>,
    ) -> Result<Done, String> {
        let content = ws.current.content_dir();
        let mdl = content.join(&self.model);
        if before.is_some() && std::fs::read_to_string(&mdl).ok().as_deref() != before {
            return Err("the model changed on disk since it was opened; reload it first".into());
        }
        let mut all: Vec<(PathBuf, Vec<u8>)> = self
            .files
            .into_iter()
            .map(|(p, b)| (content.join(p), b))
            .collect();
        // The model comes last: until then nothing points at the rest.
        all.push((mdl, self.text.into_bytes()));
        for (p, _, after) in self.mod_files {
            all.push((p, after.into_bytes()));
        }
        let (mut created, mut modified) = (Vec::new(), Vec::new());
        let mut w = WritePlan::new();
        for (p, b) in all {
            match std::fs::read(&p) {
                Ok(old) if old == b => continue,
                Ok(old) => modified.push((p.clone(), old, b.clone())),
                Err(_) => created.push((p.clone(), b.clone())),
            }
            w.add(p, b);
        }
        w.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backup_dir.to_path_buf()),
            protected,
        })
        .map_err(|e| e.to_string())?;
        Ok(Done::of(self.what, created, modified))
    }
}
