//! Taking parts out of a model and bringing parts in from other models.
//!
//! - [`remove_parts`]: take whole nodes (a headlight unit, a set of shoe gear) out
//!   of the `.mdl`. No mesh file is touched.
//! - [`cut_pieces`]: take loose pieces out of a larger mesh. The new mesh is a copy
//!   of the old one whose triangle lists are shorter; every vertex and every offset
//!   stays where it was, so it is as close to the original file as it can be.
//! - [`add_parts`]: copy nodes out of another model (or this one) into this one.
//!   Meshes and materials aren't copied: the new node points at the files where
//!   they are, and `mod.json` gets the dependency.
//!
//! Metadata finds nodes by name (seats, axles, labels, …), so a node that metadata
//! still mentions is emptied instead of removed.
//!
//! Each of these returns a [`Change`]; nothing is written until [`Change::commit`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::fileops::{looks_like_file, Done};
use crate::lua::{quote, Edits, LuaFile, Node, Span, Table, Value};
use crate::mdl::{mat_mul, Mdl, NodeInfo, IDENTITY};
use crate::mdl_edit::{
    insert_entry, key_span, lod_node_tables, num, remove_entry, remove_field, set_bounding_box,
    set_field, world_of,
};
use crate::model_checks::light_positions;
use crate::modjson::{with_modio_ids, ModInfo, ModJson};
use crate::msh;
use crate::panto;
use crate::path::{reference_to, ResPath, Resolved, Scope};
use crate::running;
use crate::scene::{find_ref, invert};
use crate::workspace::{ModFolder, Workspace};
use crate::write::{CommitOptions, WritePlan};

/// An edit to a model, worked out but not written.
#[derive(Debug, Clone, Default)]
pub struct Change {
    /// The `.mdl`'s new text.
    pub text: String,
    /// New files to write beside it (cut meshes).
    pub files: Vec<(PathBuf, Vec<u8>)>,
    /// `mod.json` and `modinfo.json`, when they gain a dependency.
    pub mod_files: Vec<Rewrite>,
    /// What was done, for the status bar.
    pub what: String,
    /// Things worth knowing about it.
    pub notes: Vec<String>,
    /// For added parts: the name the first of them was given, for each copy.
    pub tops: Vec<String>,
    /// The mods the added parts are in.
    pub mods: BTreeSet<String>,
}

impl Change {
    /// Write it, backing up what it replaces. The result can be undone with
    /// [`crate::fileops::undo`].
    pub fn commit(
        self,
        mdl_file: &Path,
        before: &str,
        backup_dir: &Path,
        protected: Vec<PathBuf>,
    ) -> Result<Done, String> {
        if std::fs::read_to_string(mdl_file).ok().as_deref() != Some(before) {
            return Err("the model changed on disk since it was opened; reload it first".into());
        }
        if let Some((p, _)) = self.files.iter().find(|(p, _)| p.exists()) {
            return Err(format!("{} already exists", p.display()));
        }
        let mut w = WritePlan::new();
        for (p, b) in &self.files {
            w.add(p.clone(), b.clone());
        }
        w.add(mdl_file.to_path_buf(), self.text.clone().into_bytes());
        let mut changed = vec![(mdl_file.to_path_buf(), Some(before.to_string()), self.text)];
        for (p, a, b) in self.mod_files {
            w.add(p.clone(), b.clone().into_bytes());
            changed.push((p, Some(a), b));
        }
        w.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backup_dir.to_path_buf()),
            protected,
        })
        .map_err(|e| e.to_string())?;
        Ok(Done::written(self.what, changed).with_created(self.files))
    }
}

/// The last part of a node path: the node's own name.
pub fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A node name without its LOD number: `lamp_lod1` and `lamp_lod_0` are `lamp`.
pub(crate) fn without_lod(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    if let Some(i) = l.rfind("lod") {
        let rest = l[i + 3..].trim_start_matches(['_', '-']);
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return l[..i].trim_end_matches(['_', '-']).to_string();
        }
    }
    l
}

/// Indexes (as in [`Mdl::nodes`]) of `index` and everything below it.
pub fn subtree(nodes: &[NodeInfo], index: usize) -> Vec<usize> {
    let mut inside = vec![false; nodes.len()];
    let mut out = Vec::new();
    for (i, n) in nodes.iter().enumerate().skip(index) {
        if i == index || n.parent.is_some_and(|p| inside[p]) {
            inside[i] = true;
            out.push(i);
        }
    }
    out
}

/// The same part in another LOD: a node with the same name, or the same but for
/// the LOD number in it.
pub fn twin(mdl: &Mdl, lod: usize, index: usize, other: usize) -> Option<usize> {
    if lod == other {
        return Some(index);
    }
    let nodes = mdl.nodes(lod);
    let name = leaf(&nodes.get(index)?.node_path);
    if name.starts_with('#') {
        return None;
    }
    let there = mdl.nodes(other);
    let find = |f: &dyn Fn(&str) -> bool| there.iter().position(|n| f(leaf(&n.node_path)));
    let want = without_lod(name);
    find(&|n| n == name).or_else(|| find(&|n| without_lod(n) == want))
}

/// Which metadata blocks mention each of `names`, leaving out the blocks in `skip`.
fn mentions<'a>(mdl: &'a Mdl, names: &BTreeSet<String>, skip: &[&str]) -> BTreeSet<&'a str> {
    fn has(n: &Node, names: &BTreeSet<String>) -> bool {
        match &n.value {
            Value::Str(s) => names.contains(s),
            Value::Table(t) => t.entries.iter().any(|e| has(&e.value, names)),
            _ => false,
        }
    }
    mdl.table()
        .get_table("metadata")
        .into_iter()
        .flat_map(Table::named)
        .filter(|(k, v)| !skip.contains(k) && has(v, names))
        .map(|(k, _)| k)
        .collect()
}

/// Said when [`running::free_doors`] changed something.
pub(crate) const DOORS_NOTE: &str = "The game opens either all doors or those of one side. This model now has both sorts, so those that opened everywhere were set to open at stops on either side.";

/// One part to take out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub lod: usize,
    /// Index in [`Mdl::nodes`] of that LOD.
    pub node: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct RemoveOptions {
    /// Also take out the parts attached below each one.
    pub with_children: bool,
    /// Also take out light sources and labels that sit on a removed part.
    pub lights_and_labels: bool,
}

/// Take whole parts out of the model.
pub fn remove_parts(mdl: &Mdl, targets: &[Target], opts: RemoveOptions) -> Result<Change, String> {
    if targets.is_empty() {
        return Err("no part is selected".into());
    }
    let src = &mdl.file.src;
    let mut e = Edits::new();
    let mut gone0: BTreeSet<String> = BTreeSet::new();
    let mut what: BTreeSet<String> = BTreeSet::new();
    let mut per_lod: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for t in targets {
        per_lod.entry(t.lod).or_default().insert(t.node);
    }
    // What goes, by name, so lights and labels on it can go too.
    for (&lod, set) in &per_lod {
        let nodes = mdl.nodes(lod);
        for &i in set {
            let n = nodes
                .get(i)
                .ok_or("that part isn't in the model any more")?;
            what.insert(leaf(&n.node_path).to_string());
            let all = if opts.with_children {
                subtree(&nodes, i)
            } else {
                vec![i]
            };
            if lod == 0 {
                gone0.extend(all.iter().map(|&k| leaf(&nodes[k].node_path).to_string()));
            }
        }
    }
    let mut change = Change::default();
    let mut skip: Vec<&str> = Vec::new();
    if opts.lights_and_labels {
        skip = vec!["lightSourceList", "labelList"];
        for (block, list, key, word) in [
            ("lightSourceList", "lights", "meshId", "light source"),
            ("labelList", "labels", "childId", "label"),
        ] {
            let Some(l) = mdl
                .table()
                .get_table("metadata")
                .and_then(|m| m.get_table(block))
                .and_then(|b| b.get_table(list))
            else {
                continue;
            };
            let mut n = 0;
            for item in l.array() {
                let on = item.as_table().and_then(|t| t.get_str(key));
                if on.is_some_and(|s| gone0.contains(s)) {
                    remove_entry(&mut e, src, item.span.start, item.span.end);
                    n += 1;
                }
            }
            if n > 0 {
                change
                    .notes
                    .push(format!("Took out {} that sat on it.", plural(n, word)));
            }
        }
    }
    let mut kept: BTreeSet<String> = BTreeSet::new();
    // Nodes of LOD 0 that are taken out of the list altogether.
    let mut left: BTreeSet<usize> = BTreeSet::new();
    for (&lod, set) in &per_lod {
        let nodes = mdl.nodes(lod);
        let tables = lod_node_tables(mdl, lod);
        let inside: HashSet<usize> = set
            .iter()
            .flat_map(|&i| subtree(&nodes, i).into_iter().filter(move |k| *k != i))
            .collect();
        for &i in set {
            if opts.with_children && inside.contains(&i) {
                continue; // goes with the part above it
            }
            let all = if opts.with_children {
                subtree(&nodes, i)
            } else {
                vec![i]
            };
            let has_children = !opts.with_children && subtree(&nodes, i).len() > 1;
            let names: BTreeSet<String> = all
                .iter()
                .map(|&k| leaf(&nodes[k].node_path).to_string())
                .collect();
            let used = mentions(mdl, &names, &skip);
            if nodes[i].parent.is_some() && !has_children && used.is_empty() {
                remove_entry(&mut e, src, tables[i].span.start, tables[i].span.end);
                if lod == 0 {
                    left.extend(all);
                }
                continue;
            }
            // Something still needs the node itself: leave it, drawing nothing.
            for &k in &all {
                for f in ["mesh", "materials", "skin", "skinMaterials"] {
                    remove_field(&mut e, src, tables[k], f);
                }
            }
            if !used.is_empty() {
                kept.insert(format!(
                    "\"{}\" is still named by {}, so its empty node stays (it draws nothing).",
                    leaf(&nodes[i].node_path),
                    used.into_iter().collect::<Vec<_>>().join(", ")
                ));
            }
        }
    }
    crate::tilt::renumber(mdl, &mut e, &|i| {
        (!left.contains(&i)).then(|| i - left.range(..i).count())
    });
    change.notes.extend(kept);
    change.text = checked(e, src)?;
    let list: Vec<&str> = what.iter().map(String::as_str).collect();
    change.what = if list.len() <= 3 {
        format!("Removed {}", list.join(", "))
    } else {
        format!(
            "Removed {} and {} more",
            list[..2].join(", "),
            list.len() - 2
        )
    };
    Ok(change)
}

/// Apply the edits and make sure the result can still be read.
pub(crate) fn checked(e: Edits, src: &str) -> Result<String, String> {
    let text = e.apply(src).map_err(|e| e.to_string())?;
    Mdl::parse(text.clone()).map_err(|e| {
        format!("the edit would have broken the model file, so nothing was changed ({e})")
    })?;
    Ok(text)
}

// ---- Loose pieces ----

/// Which loose piece each triangle belongs to: triangles whose corners touch are
/// one piece. `positions` is a triangle list.
pub fn loose_pieces(positions: &[[f32; 3]]) -> Vec<u32> {
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    // Corners at the same place (to a tenth of a millimetre) are the same corner.
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let mut up: Vec<u32> = Vec::new();
    let corners: Vec<u32> = positions
        .iter()
        .map(|p| {
            *ids.entry(p.map(|v| (f64::from(v) * 1e4).round() as i64))
                .or_insert_with(|| {
                    up.push(up.len() as u32);
                    up.len() as u32 - 1
                })
        })
        .collect();
    for t in corners.as_chunks::<3>().0 {
        let a = root(&mut up, t[0]);
        for &c in &t[1..] {
            let b = root(&mut up, c);
            up[b as usize] = a;
        }
    }
    corners
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| root(&mut up, t[0]))
        .collect()
}

/// Triangles to take out, by sub-mesh.
pub type Cut = BTreeMap<usize, HashSet<usize>>;

/// A copy of a mesh without some of its triangles: the new `.msh` text and blob.
/// Only the triangle lists change, in place; vertices and offsets stay put.
pub fn cut_mesh(msh_src: &str, blob: &[u8], cut: &Cut) -> Result<(String, Vec<u8>), String> {
    let f = LuaFile::parse(msh_src).map_err(|e| format!("the .msh isn't readable: {e}"))?;
    let subs = f
        .table()
        .get_table("subMeshes")
        .ok_or("the .msh has no `subMeshes` table")?;
    // Every index list: (sub-mesh, name, offset, count node, count).
    let mut lists = Vec::new();
    for (si, sub) in subs.array().enumerate() {
        let ix = sub
            .as_table()
            .and_then(|s| s.get_table("indices"))
            .ok_or_else(|| format!("subMeshes[{}] has no `indices` table", si + 1))?;
        for (name, l) in ix.named() {
            let whole = |k: &str| {
                l.as_table()
                    .and_then(|t| t.get(k))
                    .and_then(|n| n.as_number().map(|v| (n, v)))
                    .filter(|(_, v)| *v >= 0.0 && v.fract() == 0.0)
                    .map(|(n, v)| (n, v as usize))
                    .ok_or_else(|| {
                        format!("subMeshes[{}].indices.{name} has no readable `{k}`", si + 1)
                    })
            };
            let (_, offset) = whole("offset")?;
            let (node, count) = whole("count")?;
            if offset.checked_add(count).is_none_or(|e| e > blob.len()) || count % 12 != 0 {
                return Err(format!(
                    "subMeshes[{}].indices.{name} doesn't fit the blob",
                    si + 1
                ));
            }
            lists.push((si, name, offset, node, count));
        }
    }
    let mut out = blob.to_vec();
    let mut e = Edits::new();
    for (&si, tris) in cut {
        let mine: Vec<_> = lists.iter().filter(|l| l.0 == si).collect();
        let n = mine
            .iter()
            .find(|l| l.1 == "position")
            .map(|l| l.4 / 12)
            .ok_or_else(|| format!("subMeshes[{}] has no indices.position", si + 1))?;
        for &&(_, name, offset, node, count) in &mine {
            if count / 12 != n {
                return Err(format!(
                    "subMeshes[{}].indices.{name} has a different length from the positions",
                    si + 1
                ));
            }
            // Lists that share bytes must be the very same list of this sub-mesh.
            if lists.iter().any(|&(o, _, off, _, c)| {
                let overlap = off < offset + count && offset < off + c;
                overlap && (o != si || off != offset || c != count)
            }) {
                return Err("parts of this mesh share their triangle lists, so a piece can't be cut out safely".into());
            }
            let old = &blob[offset..offset + count];
            let mut kept: Vec<u8> = Vec::with_capacity(count);
            for (t, tri) in old.as_chunks::<12>().0.iter().enumerate() {
                if !tris.contains(&t) {
                    kept.extend_from_slice(tri);
                }
            }
            if kept.is_empty() && count > 0 {
                // An empty list may upset the game: leave one triangle with no area.
                kept.extend_from_slice(&old[..4].repeat(3));
            }
            out[offset..offset + kept.len()].copy_from_slice(&kept);
            e.replace(node.span, kept.len().to_string());
        }
    }
    Ok((e.apply(msh_src).map_err(|e| e.to_string())?, out))
}

/// Take loose pieces out of the meshes of some nodes of one LOD: `(node, cut)`.
/// Each gets a mesh of its own beside the model, so other models that share the
/// old mesh aren't changed.
pub fn cut_pieces(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    lod: usize,
    cuts: &[(usize, Cut)],
) -> Result<Change, String> {
    let nodes = mdl.nodes(lod);
    let tables = lod_node_tables(mdl, lod);
    let dir = file.parent().ok_or("the model has no folder")?.join("msh");
    let mut e = Edits::new();
    let mut change = Change::default();
    let mut names = Vec::new();
    for (node, cut) in cuts {
        let node_t = tables.get(*node).and_then(|n| n.as_table());
        let mesh = node_t
            .and_then(|t| t.get("mesh"))
            .ok_or("that part has no mesh")?;
        let written = mesh
            .as_str()
            .ok_or("that part's mesh path isn't readable")?;
        let f = find_ref(ws, file, Some(at), written)?;
        let text =
            std::fs::read_to_string(&f).map_err(|e| format!("can't read {}: {e}", f.display()))?;
        let blob_file = msh::blob_path(&f.to_string_lossy());
        let blob = std::fs::read(&blob_file).map_err(|e| format!("can't read {blob_file}: {e}"))?;
        let (text, blob) = cut_mesh(&text, &blob, cut)?;
        // The cut mesh has to be readable before anything points at it.
        msh::load_geometry(&text, &blob)?;
        let stem: String = f
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let base = match stem.rsplit_once("_cut") {
            Some((b, n)) if n.chars().all(|c| c.is_ascii_digit()) => b.to_string(),
            _ => stem,
        };
        let name = (1..)
            .map(|i| match i {
                1 => format!("{base}_cut.msh"),
                i => format!("{base}_cut{i}.msh"),
            })
            .find(|n| {
                let p = dir.join(n);
                !p.exists() && !change.files.iter().any(|(q, _)| *q == p)
            })
            .expect("there is always a free number");
        e.replace_string(mesh.span, &format!("msh/{name}"));
        let p = dir.join(&name);
        change
            .files
            .push((PathBuf::from(msh::blob_path(&p.to_string_lossy())), blob));
        change.files.push((p, text.into_bytes()));
        names.push(leaf(&nodes[*node].node_path).to_string());
    }
    change.text = checked(e, &mdl.file.src)?;
    change.what = format!("Cut pieces out of {} (LOD {lod})", names.join(", "));
    Ok(change)
}

// ---- Adding ----

/// The model parts are taken from.
pub struct SourceModel<'a> {
    pub file: &'a Path,
    pub at: &'a Resolved,
    pub mdl: &'a Mdl,
}

/// One place to put the parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    /// Moves the parts from where they sit in their own model to where they go in
    /// this one (model space, column-major).
    pub place: [f64; 16],
    /// Name of the node to attach to; empty for the LOD's root.
    pub parent: String,
    /// It goes at the other end of the vehicle: front/back events swap.
    pub other_end: bool,
    /// It goes on the other side: left/right events swap.
    pub other_side: bool,
    /// Leave out the events that show or hide it by the direction of travel and its
    /// place in the train.
    pub always_shown: bool,
}

pub struct AddSpec<'a> {
    pub from: SourceModel<'a>,
    /// Nodes of the source's LOD 0.
    pub nodes: Vec<usize>,
    pub with_children: bool,
    /// LODs of this model that get the parts.
    pub lods: Vec<usize>,
    pub copies: Vec<Copy>,
    /// Also bring the light sources attached to the parts.
    pub lights: bool,
}

/// Which model-space box the parts fill in their own model, and their triangles.
#[derive(Debug, Clone, Default)]
pub struct PartGeometry {
    pub triangles: Vec<[f32; 3]>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub problems: Vec<String>,
}

impl PartGeometry {
    pub fn center(&self) -> [f64; 3] {
        [0, 1, 2].map(|k| (self.lo[k] + self.hi[k]) / 2.0)
    }
}

/// Read the meshes of some nodes of `lod`, placed as in their own model.
pub fn geometry(
    ws: &Workspace,
    m: &SourceModel,
    lod: usize,
    nodes: &[usize],
    with_children: bool,
) -> PartGeometry {
    let infos = m.mdl.nodes(lod);
    let want: HashSet<usize> = nodes
        .iter()
        .filter(|i| **i < infos.len())
        .flat_map(|&i| {
            if with_children {
                subtree(&infos, i)
            } else {
                vec![i]
            }
        })
        .collect();
    let mut g = PartGeometry {
        lo: [f64::INFINITY; 3],
        hi: [f64::NEG_INFINITY; 3],
        ..Default::default()
    };
    for n in m.mdl.placed_nodes(lod) {
        if !want.contains(&n.node) {
            continue;
        }
        let read = || -> Result<msh::MeshGeom, String> {
            let p = find_ref(ws, m.file, Some(m.at), &n.mesh)?;
            let src = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
            let blob =
                std::fs::read(msh::blob_path(&p.to_string_lossy())).map_err(|e| e.to_string())?;
            msh::load_geometry(&src, &blob)
        };
        match read() {
            Ok(geom) => {
                for p in geom.submeshes.iter().flat_map(|s| &s.positions) {
                    let p = apply(&n.world, p.map(f64::from));
                    for (k, v) in p.iter().enumerate() {
                        g.lo[k] = g.lo[k].min(*v);
                        g.hi[k] = g.hi[k].max(*v);
                    }
                    g.triangles.push(p.map(|v| v as f32));
                }
            }
            Err(e) => g.problems.push(format!("{}: {e}", leaf(&n.node_path))),
        }
    }
    if g.triangles.is_empty() {
        (g.lo, g.hi) = ([0.0; 3], [0.0; 3]);
    }
    g
}

/// `m` applied to a point.
pub fn apply(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

/// Swap the words that mean the other end or side in an event name. In
/// `front_forward_parts_on`, `front` is the leading end of the train whichever way it
/// runs, so a headlight at the other end is `front_backward_parts_on`. Only an event
/// without a direction, such as a door's, means an end of the vehicle by `front`.
fn swap_event(event: &str, ends: bool, sides: bool) -> String {
    let by_direction = event.split('_').any(|w| w == "forward" || w == "backward");
    let pairs: &[(&str, &str, bool)] = &[
        ("front", "back", ends && !by_direction),
        ("forward", "backward", ends),
        ("previous", "next", ends),
        ("left", "right", sides),
    ];
    event
        .split('_')
        .map(|w| {
            pairs
                .iter()
                .filter(|p| p.2)
                .find_map(|(a, b, _)| match w {
                    w if w == *a => Some(*b),
                    w if w == *b => Some(*a),
                    _ => None,
                })
                .unwrap_or(w)
        })
        .collect::<Vec<_>>()
        .join("_")
}

/// Swap left and right in the events a node and all that is on it react to: it has
/// gone to the other side.
pub(crate) fn swap_sides(e: &mut Edits, src: &str, node: &Node) {
    let Some(t) = node.as_table() else { return };
    let events = t.get_table("animations").into_iter().flat_map(Table::named);
    for (event, a) in events {
        let new = swap_event(event, false, true);
        if let Some(s) = key_span(src, a.span).filter(|_| new != event) {
            e.replace(s, new);
        }
    }
    let kids = t.get_table("children").into_iter().flat_map(Table::array);
    kids.for_each(|k| swap_sides(e, src, k));
}

/// The matching node at another place of the vehicle, e.g. the other bogie: a node
/// with the same name but for numbers and words like front/back, nearest to where
/// `place` moves `parent`.
pub fn counterpart(
    mdl: &Mdl,
    parent: &str,
    place: impl Fn([f64; 3]) -> [f64; 3],
) -> Option<String> {
    const SIDES: &[&str] = &[
        "front", "back", "rear", "forward", "backward", "fwd", "bwd", "left", "right", "f", "b",
        "r", "l", "a", "v", "h",
    ];
    let kind = |n: &str| -> String {
        n.to_ascii_lowercase()
            .split(|c: char| c == '_' || c == '-' || c == '.' || c.is_ascii_digit())
            .filter(|w| !w.is_empty() && !SIDES.contains(w))
            .collect::<Vec<_>>()
            .join("_")
    };
    let nodes = mdl.nodes(0);
    let i = nodes.iter().position(|n| leaf(&n.node_path) == parent)?;
    nodes[i].parent?; // the root is everybody's root
    let at = |i: usize| {
        let w = world_of(mdl, 0, i);
        [w[12], w[13], w[14]]
    };
    let want = place(at(i));
    let k = kind(parent);
    let far = |i: usize| -> f64 { at(i).iter().zip(want).map(|(a, b)| (a - b).powi(2)).sum() };
    nodes
        .iter()
        .enumerate()
        .filter(|(j, n)| *j == i || (n.parent.is_some() && kind(leaf(&n.node_path)) == k))
        .min_by(|a, b| far(a.0).total_cmp(&far(b.0)))
        .map(|(_, n)| leaf(&n.node_path).to_string())
}

pub(crate) fn mat_lua(m: &[f64; 16]) -> String {
    let v: Vec<String> = m.iter().map(|x| num(*x)).collect();
    format!("{{ {} }}", v.join(", "))
}

/// Writes paths found in the source model the way this model has to.
pub(crate) struct Repath<'a> {
    pub ws: &'a Workspace,
    pub from: &'a SourceModel<'a>,
    /// The model being edited.
    pub to: Resolved,
    /// Mods the new paths point into.
    pub mods: BTreeSet<String>,
    pub missing: BTreeSet<String>,
}

impl Repath<'_> {
    fn own(&self, r: Resolved) -> Resolved {
        if self.ws.is_current(&r.scope) {
            Resolved {
                scope: Scope::Current,
                ..r
            }
        } else {
            r
        }
    }

    pub fn path(&mut self, written: &str) -> Result<String, String> {
        let found = find_ref(self.ws, self.from.file, Some(self.from.at), written)
            .ok()
            .and_then(|f| self.ws.resolve_file(&f));
        let target = match found {
            Some(r) => r,
            None => {
                self.missing.insert(written.to_string());
                ResPath::parse(written)
                    .map_err(|e| format!("\"{written}\": {e}"))?
                    .resolve(&self.from.at.content_path, &self.from.at.scope)
            }
        };
        let target = self.own(target);
        if let Scope::Mod(id) = &target.scope {
            self.mods.insert(id.clone());
        }
        Ok(reference_to(&self.to, &target))
    }

    /// Fix every path inside `n`.
    pub fn strings(&mut self, n: &Node, e: &mut Edits) -> Result<(), String> {
        match &n.value {
            Value::Str(s) if looks_like_file(s) => e.replace_string(n.span, &self.path(s)?),
            Value::Table(t) => {
                for x in &t.entries {
                    self.strings(&x.value, e)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// The text of `n` with `e` (edits inside it) applied.
pub(crate) fn edited(src: &str, n: Span, e: &Edits) -> Result<String, String> {
    let out = e.apply(src).map_err(|e| e.to_string())?;
    Ok(out[n.start..out.len() - (src.len() - n.end)].to_string())
}

/// True if the value holds something that only works inside its own file.
pub(crate) fn is_scripted(n: &Node) -> bool {
    match &n.value {
        Value::Raw => true,
        Value::Call { func, .. } => func != "_",
        Value::Table(t) => t.entries.iter().any(|e| is_scripted(&e.value)),
        _ => false,
    }
}

/// Bring parts into the model at `file` (which sits at `at` in the open mod).
pub fn add_parts(
    ws: &Workspace,
    at: &Resolved,
    mdl: &Mdl,
    spec: &AddSpec,
) -> Result<Change, String> {
    if spec.nodes.is_empty() {
        return Err("pick a part to add".into());
    }
    if spec.lods.is_empty() || spec.copies.is_empty() {
        return Err("pick at least one LOD to add it to".into());
    }
    let from = spec.from.mdl;
    let from_src = &from.file.src;
    let infos0 = from.nodes(0);
    // A part goes along with one above it that was picked too.
    let below: HashSet<usize> = spec
        .nodes
        .iter()
        .flat_map(|&i| subtree(&infos0, i).into_iter().filter(move |k| *k != i))
        .collect();
    let picks: Vec<usize> = spec
        .nodes
        .iter()
        .copied()
        .filter(|i| *i < infos0.len() && !(spec.with_children && below.contains(i)))
        .collect();

    let mut re = Repath {
        ws,
        from: &spec.from,
        to: Resolved {
            scope: Scope::Current,
            content_path: at.content_path.clone(),
        },
        mods: BTreeSet::new(),
        missing: BTreeSet::new(),
    };
    let mut taken: BTreeSet<String> = (0..mdl.lods().len())
        .flat_map(|l| mdl.nodes(l))
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let mut notes: BTreeSet<String> = BTreeSet::new();
    // (LOD, parent node) → the new nodes' text.
    let mut new: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    let mut lights: Vec<String> = Vec::new();
    // Old and new names of each copy, and whether it went to the other end.
    let mut turning: Vec<(BTreeMap<String, String>, bool)> = Vec::new();
    let mut added = BTreeSet::new();
    let mut tops = Vec::new();

    for copy in &spec.copies {
        for &pick in &picks {
            // Old node name → its name in this model, the same in every LOD.
            let mut names: BTreeMap<String, String> = BTreeMap::new();
            for &lod in &spec.lods {
                // The source's version for this distance, else its next finer one.
                let (sl, si) = (0..=lod.min(from.lods().len().saturating_sub(1)))
                    .rev()
                    .find_map(|l| twin(from, 0, pick, l).map(|i| (l, i)))
                    .unwrap_or((0, pick));
                let node = lod_node_tables(from, sl)[si];
                let infos = from.nodes(sl);
                let text = node_text(
                    from_src,
                    node,
                    &infos[si],
                    spec.with_children,
                    copy,
                    &mut re,
                    &mut names,
                    &mut taken,
                )?;
                let there = mdl.nodes(lod);
                if there.is_empty() {
                    notes.insert(format!(
                        "LOD {lod} has no root node, so nothing was added to it."
                    ));
                    continue;
                }
                let parent = if copy.parent.is_empty() {
                    0
                } else {
                    there
                        .iter()
                        .position(|n| leaf(&n.node_path) == copy.parent)
                        .or_else(|| {
                            let want = without_lod(&copy.parent);
                            there
                                .iter()
                                .position(|n| without_lod(leaf(&n.node_path)) == want)
                        })
                        .unwrap_or_else(|| {
                            notes.insert(format!(
                                "LOD {lod} has no \"{}\", so there the part is attached to the root.",
                                copy.parent
                            ));
                            0
                        })
                };
                let inv = invert(&world_of(mdl, lod, parent)).ok_or_else(|| {
                    format!(
                        "\"{}\" is scaled to nothing, so nothing can be attached to it",
                        copy.parent
                    )
                })?;
                let local = mat_mul(&inv, &mat_mul(&copy.place, &world_of(from, sl, si)));
                new.entry((lod, parent))
                    .or_default()
                    .push(text.replace(TRANSF_MARK, &mat_lua(&local)));
            }
            let top = names.get(&node_name(&infos0[pick])).cloned();
            if pick == picks[0] {
                tops.push(top.clone().unwrap_or_default());
            }
            added.extend(top);
            if spec.lights {
                lights.extend(light_texts(from, &names, &mut re)?);
            }
            turning.push((names, copy.other_end));
        }
    }

    // Put them in.
    let src = &mdl.file.src;
    let mut e = Edits::new();
    insert_children(&mut e, mdl, new)?;
    let n_lights = lights.len();
    insert_lights(&mut e, mdl, &lights);
    let mut text = checked(e, src)?;

    // The game turns only the wheels that the vehicle lists.
    for (names, round) in &turning {
        let m = Mdl::parse(text.clone()).map_err(|e| e.to_string())?;
        if let Some(t) = running::enlist(from, &m, names, *round)? {
            text = t;
            notes.insert("Its wheels were added to the vehicle's own, so that they turn.".into());
        }
    }
    let m = Mdl::parse(text.clone()).map_err(|e| e.to_string())?;
    if let Some(m) = running::free_doors(&m)? {
        text = m.file.src;
        notes.insert(DOORS_NOTE.into());
    }

    // Keep the bounding box around everything, lights too, or they pop in at the
    // screen edge.
    let g = geometry(ws, &spec.from, 0, &picks, spec.with_children);
    if let Some((mut lo, mut hi)) = mdl.bounding_box().filter(|_| !g.triangles.is_empty()) {
        let was = (lo, hi);
        let m = Mdl::parse(text.clone()).map_err(|e| e.to_string())?;
        let mut points: Vec<[f64; 3]> = light_positions(&m)
            .into_iter()
            .rev()
            .take(n_lights)
            .collect();
        for c in &spec.copies {
            for i in 0..8 {
                points.push(apply(
                    &c.place,
                    [0, 1, 2].map(|k| if i >> k & 1 == 0 { g.lo[k] } else { g.hi[k] }),
                ));
            }
        }
        for p in points {
            for k in 0..3 {
                // Rounded outwards, so the box never cuts into the part.
                lo[k] = lo[k].min((p[k] * 1000.0).floor() / 1000.0);
                hi[k] = hi[k].max((p[k] * 1000.0).ceil() / 1000.0);
            }
        }
        if (lo, hi) != was {
            text = set_bounding_box(&m, lo, hi).map_err(|e| e.to_string())?;
            notes.insert("The bounding box was enlarged to hold it.".into());
        }
    }
    // A pantograph also needs to know which wire heights it moves between.
    let raised = picks.iter().any(|p| {
        let below = if spec.with_children {
            subtree(&infos0, *p)
        } else {
            vec![*p]
        };
        below.iter().any(|i| panto::moves(&infos0[*i]))
    });
    if raised {
        let m = Mdl::parse(text.clone()).map_err(|e| e.to_string())?;
        let foot = [0, 1].map(|k| (g.lo[k] + g.hi[k]) / 2.0);
        let was = [foot[0], foot[1], g.lo[2]];
        let now = apply(&spec.copies[0].place, was);
        let new = panto::settings_for(
            &m,
            from,
            now[2] - was[2],
            now[0] - was[0],
            &mut |s| {
                // A script is written `x.trf` but lies on disk as `x.trf.lua`, so
                // not finding it means nothing.
                let new = re.path(s);
                re.missing.remove(s);
                new
            },
            &mut |n| {
                notes.insert(n);
            },
        )?;
        if let Some(t) = new {
            text = checked(t, &text)?;
        }
    }
    for m in &re.missing {
        // Without the game folder its own files can't be looked up, which is no news.
        if ws.base_content.is_none() && m.starts_with("::/") {
            continue;
        }
        notes.insert(format!("\"{m}\" wasn't found, so check that path."));
    }
    let mod_files = dependencies(ws, &re.mods, &mut notes)?;
    if n_lights > 0 {
        notes.insert(format!(
            "Brought {} along.",
            plural(n_lights, "light source")
        ));
    }
    let added: Vec<String> = added.into_iter().collect();
    Ok(Change {
        text,
        files: Vec::new(),
        mod_files,
        what: if added.len() <= 4 {
            format!("Added {}", added.join(", "))
        } else {
            format!("Added {} parts", added.len())
        },
        notes: notes.into_iter().collect(),
        tops,
        mods: re.mods,
    })
}

/// How many nodes a node's text makes, with all that is on it.
fn count_nodes(text: &str) -> usize {
    fn count(n: &Node) -> usize {
        let kids = n.as_table().and_then(|t| t.get_table("children"));
        1 + kids
            .into_iter()
            .flat_map(Table::array)
            .map(count)
            .sum::<usize>()
    }
    LuaFile::parse(format!("function data() return {text} end")).map_or(1, |f| count(&f.root))
}

/// Put nodes (their text) into the model: by LOD and the index of their parent. What
/// the metadata places on nodes by number keeps its node.
pub(crate) fn insert_children(
    e: &mut Edits,
    mdl: &Mdl,
    new: BTreeMap<(usize, usize), Vec<String>>,
) -> Result<(), String> {
    let src = &mdl.file.src;
    // What goes by number counts the nodes in order, and the new ones come after
    // everything that is on their parent.
    let nodes = mdl.nodes(0);
    let after: Vec<(usize, usize)> = new
        .iter()
        .filter(|((lod, _), _)| *lod == 0)
        .map(|((_, parent), texts)| {
            let last = subtree(&nodes, *parent).last().copied().unwrap_or(*parent);
            (last, texts.iter().map(|t| count_nodes(t)).sum())
        })
        .collect();
    crate::tilt::renumber(mdl, e, &|i| {
        let before = after.iter().filter(|(last, _)| *last < i);
        (i < nodes.len()).then(|| i + before.map(|(_, n)| n).sum::<usize>())
    });
    for ((lod, parent), texts) in new {
        let node = lod_node_tables(mdl, lod)[parent];
        match node.as_table().and_then(|t| t.get("children")) {
            Some(c) if c.as_table().is_some() => {
                for t in &texts {
                    insert_entry(e, src, c, t);
                }
            }
            Some(_) => return Err("the node to attach to lists its children in a script, which the editor can't change".into()),
            None => insert_entry(
                e,
                src,
                node,
                &format!("children = {{ {} }}", texts.join(", ")),
            ),
        }
    }
    Ok(())
}

/// Put light sources (their text) into the model's `lightSourceList`.
pub(crate) fn insert_lights(e: &mut Edits, mdl: &Mdl, lights: &[String]) {
    if lights.is_empty() {
        return;
    }
    let src = &mdl.file.src;
    let root = &mdl.file.root;
    let list = lights.join(", ");
    let meta = mdl.table().get("metadata");
    let block = meta
        .and_then(|m| m.as_table())
        .and_then(|m| m.get("lightSourceList"));
    let old = block
        .and_then(|b| b.as_table())
        .and_then(|b| b.get("lights"));
    if let Some(l) = old.filter(|l| l.as_table().is_some()) {
        for t in lights {
            insert_entry(e, src, l, t);
        }
    } else if let Some(b) = block.filter(|b| b.as_table().is_some()) {
        set_field(e, src, b, "lights", &format!("{{ {list} }}"));
    } else if let Some(m) = meta.filter(|m| m.as_table().is_some()) {
        set_field(
            e,
            src,
            m,
            "lightSourceList",
            &format!("{{ lights = {{ {list} }} }}"),
        );
    } else {
        set_field(
            e,
            src,
            root,
            "metadata",
            &format!("{{ lightSourceList = {{ lights = {{ {list} }} }} }}"),
        );
    }
}

/// Stands in for the top node's `transf` until its parent is known.
const TRANSF_MARK: &str = "{ --[[transf]] }";

fn node_name(n: &NodeInfo) -> String {
    leaf(&n.node_path).to_string()
}

/// A node's text, ready to go into another model.
#[allow(clippy::too_many_arguments)]
fn node_text(
    src: &str,
    node: &Node,
    info: &NodeInfo,
    with_children: bool,
    copy: &Copy,
    re: &mut Repath,
    names: &mut BTreeMap<String, String>,
    taken: &mut BTreeSet<String>,
) -> Result<String, String> {
    let mut e = Edits::new();
    let mut fresh = |old: &str| -> String {
        let key = without_lod(old);
        // The same part in another LOD keeps the name it was given.
        if let Some(n) = names
            .iter()
            .find(|(k, _)| k.as_str() == old || without_lod(k) == key)
            .map(|(_, v)| v.clone())
        {
            names.insert(old.to_string(), n.clone());
            return n;
        }
        let base = if old.starts_with('#') || old.is_empty() {
            "part"
        } else {
            old
        };
        let n = (1..)
            .map(|i| match i {
                1 => base.to_string(),
                i => format!("{base}_{i}"),
            })
            .find(|n| !taken.contains(n))
            .expect("there is always a free number");
        taken.insert(n.clone());
        names.insert(old.to_string(), n.clone());
        n
    };
    fn visit(
        src: &str,
        node: &Node,
        old: &str,
        top: bool,
        with_children: bool,
        copy: &Copy,
        re: &mut Repath,
        fresh: &mut dyn FnMut(&str) -> String,
        e: &mut Edits,
    ) -> Result<(), String> {
        let Some(t) = node.as_table() else {
            return Ok(());
        };
        // Unnamed parts below stay unnamed; the top one needs a name to be found by.
        if top || !old.starts_with('#') {
            set_field(e, src, node, "name", &quote(&fresh(old)));
        }
        for (k, v) in t.named() {
            match k {
                "name" => {}
                "transf" if top => {}
                "skin" | "skinMaterials" => {
                    return Err(format!("\"{old}\" is a skinned mesh (it bends with bones), which can't be brought over yet"))
                }
                "children" if !with_children => e.replace(v.span, "{ }"),
                "children" => {
                    let Some(c) = v.as_table() else {
                        return Err(format!("the parts below \"{old}\" are made by a script, so they can't be copied"));
                    };
                    for (i, child) in c.array().enumerate() {
                        let n = child
                            .as_table()
                            .and_then(|t| t.get_str("name"))
                            .map_or_else(|| format!("#{}", i + 1), str::to_string);
                        visit(src, child, &n, false, true, copy, re, fresh, e)?;
                    }
                }
                _ if is_scripted(v) => {
                    return Err(format!("`{k}` of \"{old}\" is worked out by a script in its own file, so it can't be copied"))
                }
                "animations" if copy.always_shown => {
                    for (event, a) in v.as_table().into_iter().flat_map(Table::named) {
                        match key_span(src, a.span) {
                            Some(s) if panto::by_direction(event) => {
                                remove_entry(e, src, s.start, a.span.end)
                            }
                            _ => re.strings(a, e)?,
                        }
                    }
                }
                _ => {
                    re.strings(v, e)?;
                    if k == "animations" && (copy.other_end || copy.other_side) {
                        for (event, a) in v.as_table().into_iter().flat_map(Table::named) {
                            let new = swap_event(event, copy.other_end, copy.other_side);
                            if let Some(s) = key_span(src, a.span).filter(|_| new != event) {
                                e.replace(s, new);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
    let old = node_name(info);
    set_field(&mut e, src, node, "transf", TRANSF_MARK);
    visit(
        src,
        node,
        &old,
        true,
        with_children,
        copy,
        re,
        &mut fresh,
        &mut e,
    )?;
    edited(src, node.span, &e)
}

/// The source's light sources on any node in `names`, following their new nodes.
fn light_texts(
    from: &Mdl,
    names: &BTreeMap<String, String>,
    re: &mut Repath,
) -> Result<Vec<String>, String> {
    let src = &from.file.src;
    let Some(block) = from
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("lightSourceList"))
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for l in block.get_table("lights").into_iter().flat_map(Table::array) {
        let Some(t) = l.as_table() else { continue };
        let on = t
            .get_str("meshId")
            .filter(|s| !s.is_empty())
            .or(block.get_str("meshId"));
        let Some(new) = on.and_then(|n| names.get(n)) else {
            continue;
        };
        if is_scripted(l) {
            continue;
        }
        let mut e = Edits::new();
        re.strings(l, &mut e)?;
        set_field(&mut e, src, l, "meshId", &quote(new));
        out.push(edited(src, l.span, &e)?);
    }
    Ok(out)
}

/// A text file that changes: where it is, its text before and after.
pub type Rewrite = (PathBuf, String, String);

/// What has to change for the open mod to need the mods in `ids`: `mod.json`, if it
/// lacks any, and `modinfo.json`, if it lacks a Mod.io number that is known.
pub(crate) fn dependencies(
    ws: &Workspace,
    ids: &BTreeSet<String>,
    notes: &mut BTreeSet<String>,
) -> Result<Vec<Rewrite>, String> {
    let mut out = Vec::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let path = ws.current.mod_json_path();
    let before =
        std::fs::read_to_string(&path).map_err(|e| format!("couldn't read mod.json: {e}"))?;
    let mut mj: ModJson =
        serde_json::from_str(&before).map_err(|e| format!("couldn't read mod.json: {e}"))?;
    let new: Vec<&String> = ids.iter().filter(|id| !mj.depends_on(id)).collect();
    for id in &new {
        let name = ws
            .other_mods
            .get(*id)
            .and_then(|c| c.parent())
            .and_then(|r| std::fs::read_to_string(ModFolder::new(r).mod_info_path()).ok())
            .and_then(|t| serde_json::from_str::<ModInfo>(&t).ok())
            .map(|i| i.name);
        mj.add_dependency(id, name.as_deref());
        notes.insert(format!(
            "Your mod now needs \"{}\" (added to mod.json): players must have it too.",
            name.as_ref().unwrap_or(id)
        ));
    }
    if !new.is_empty() {
        out.push((path, before, mj.to_json()));
    }
    let numbers = ids.iter().filter_map(|id| ws.modio_ids.get(id));
    let path = ws.current.mod_info_path();
    if let Ok(before) = std::fs::read_to_string(&path) {
        if let Some(after) = with_modio_ids(&before, numbers) {
            notes.insert(
                "Its Mod.io number was added to modinfo.json, so that Mod.io links it.".into(),
            );
            out.push((path, before, after));
        }
    }
    Ok(out)
}

/// A move/turn/scale about `pivot`, which ends up at `to`.
pub fn placement(pivot: [f64; 3], to: [f64; 3], rotate_deg: [f64; 3], scale: f64) -> [f64; 16] {
    let m = crate::mdl_edit::Trs {
        translate: to,
        rotate_deg,
        scale: [scale; 3],
    }
    .to_matrix();
    let mut back = IDENTITY;
    for k in 0..3 {
        back[12 + k] = -pivot[k];
    }
    mat_mul(&m, &back)
}

/// `place` for the other end and/or side of the vehicle. The part is turned half
/// way round where it has to face the other way, never mirrored, so its surfaces
/// keep facing outwards. `faces_side` parts (shoe gear) face out sideways and turn
/// on the other side; the rest (headlights) face along the vehicle and turn at the
/// other end. `pivot` is the part's centre in its own model.
pub fn other_place(
    place: &[f64; 16],
    pivot: [f64; 3],
    end: bool,
    side: bool,
    faces_side: bool,
) -> [f64; 16] {
    let c = apply(place, pivot);
    let to = across(c, end, side);
    let s = if if faces_side { side } else { end } {
        -1.0
    } else {
        1.0
    };
    let mut turn = IDENTITY;
    turn[0] = s;
    turn[5] = s;
    let mut m = mat_mul(&turn, place);
    let now = apply(&m, pivot);
    for k in 0..3 {
        m[12 + k] += to[k] - now[k];
    }
    m
}

/// A point at the other end and/or side of the vehicle.
pub fn across(p: [f64; 3], end: bool, side: bool) -> [f64; 3] {
    [
        if end { -p[0] } else { p[0] },
        if side { -p[1] } else { p[1] },
        p[2],
    ]
}
