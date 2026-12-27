//! Writing decals into the mod, and finding, changing and removing them again.
//!
//! For a model `bus.mdl` a decal called "Logo" is:
//!
//! ```text
//! msh/decal_logo_lod0.msh (.blob)   one per LOD, more if it crosses moving parts
//! mat/decal_logo.mtl                see-through material; a comment at its end keeps the settings
//! mat/tex/decal_logo_alb.dds        the image
//! mat/tex/decal_logo_mga.dds        plain metal / gloss / AO
//! ```
//!
//! plus a node named `decal_logo` in every LOD of the `.mdl`. It goes under
//! the nearest node above the surface that's animated or named by the metadata
//! (doors, wheels, bogies), so it moves along, or else under the LOD's root node.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::art::{self, Art};
use super::geom::{self, Cover, Mask, Piece, Tri, V3};
use super::plate;
use super::test_sheet::Look;
use super::Decal;
use crate::fileops;
use crate::lua::{Edits, LuaFile, Node, Span};
use crate::mdl::{Mdl, PlacedNode};
use crate::mdl_edit::{lod_node_tables, set_field, world_of};
use crate::msh;
use crate::scene::{find_ref, invert, load_material, ModelLocation};
use crate::workspace::Workspace;

/// Starts the comment that keeps a decal's settings in its material. It's the last
/// line, or the first in decals made before 0.5.20.
const MARK: &str = "-- tpf3me-decal ";
/// The same up to 0.5.36.
const MARK_OLD: &str = "-- tf3me-decal ";

/// A decal found in a model.
#[derive(Debug, Clone)]
pub struct Saved {
    pub decal: Decal,
    /// The material, as the `.mdl` writes it, and its file.
    pub material: String,
    pub mtl_file: PathBuf,
    /// Its meshes, as the `.mdl` writes them.
    pub meshes: Vec<String>,
}

/// Files to write (`Some`) or delete (`None`), for [`fileops::write_files`].
pub type Changes = Vec<(PathBuf, Option<Vec<u8>>)>;

/// What [`save`] is about to write.
#[derive(Debug, Clone)]
pub struct Plan {
    pub changes: Changes,
    /// Triangles in the nearest LOD.
    pub triangles: usize,
    /// LODs it couldn't be put on, and other things worth saying.
    pub notes: Vec<String>,
}

/// The decals in a model, by the settings kept in their materials.
pub fn list(ws: &Workspace, model: &ModelLocation, mdl: &Mdl) -> Vec<Saved> {
    let mut by_material: BTreeMap<String, Option<(Decal, PathBuf)>> = BTreeMap::new();
    let mut out: Vec<Saved> = Vec::new();
    for lod in 0..mdl.lods().len() {
        for n in mdl.placed_nodes(lod) {
            let [material] = &n.materials[..] else {
                continue;
            };
            let found = by_material.entry(material.clone()).or_insert_with(|| {
                let file = find_ref(ws, &model.file, model.at.as_ref(), material).ok()?;
                let text = std::fs::read_to_string(&file).ok()?;
                let json = text
                    .lines()
                    .find_map(|l| l.strip_prefix(MARK).or_else(|| l.strip_prefix(MARK_OLD)))?;
                Some((serde_json::from_str(json).ok()?, file))
            });
            let Some((decal, mtl_file)) = found else {
                continue;
            };
            let i = match out.iter().position(|s| s.material == *material) {
                Some(i) => i,
                None => {
                    out.push(Saved {
                        decal: decal.clone(),
                        material: material.clone(),
                        mtl_file: mtl_file.clone(),
                        meshes: Vec::new(),
                    });
                    out.len() - 1
                }
            };
            if !out[i].meshes.contains(&n.mesh) {
                out[i].meshes.push(n.mesh);
            }
        }
    }
    out
}

/// For each node of a LOD: the node that moves it, which is the nearest one that's
/// animated or named by the metadata, or the root when nothing does. And whether
/// it moves at all.
pub(super) fn carriers(mdl: &Mdl, lod: usize) -> Vec<(usize, bool)> {
    let named = metadata_strings(mdl);
    let mut out: Vec<(usize, bool)> = Vec::new();
    // Parents come before their children.
    for (i, n) in mdl.nodes(lod).iter().enumerate() {
        let moves = !n.animations.is_empty() || named.contains(leaf(&n.node_path));
        out.push(match n.parent {
            Some(p) if !moves => out[p],
            _ => (i, moves),
        });
    }
    out
}

/// Where a material's texture lets the surface be seen, or `None` if it's solid.
fn mask(ws: &Workspace, model: &ModelLocation, material: &str) -> Option<Arc<Mask>> {
    let m = load_material(ws, model, model.at.as_ref(), material, &mut Vec::new());
    // The same limits as the preview draws with.
    let seen = match (m.transparent, m.cutout) {
        (true, _) => 2,
        (_, true) => 128,
        _ => return None,
    };
    let (t, _) = crate::texture::load(&m.albedo?).ok()?;
    Some(Arc::new(Mask {
        width: t.width as usize,
        height: t.height as usize,
        alpha: t.pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect(),
        seen,
    }))
    .filter(|m| !m.alpha.is_empty())
}

/// Every triangle of one LOD in model space, without the meshes in `skip` (paths
/// as the `.mdl` writes them). The second part lists meshes that couldn't be read.
pub fn surface(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    lod: usize,
    skip: &HashSet<String>,
) -> (Vec<Tri>, Vec<String>) {
    let mut meshes: HashMap<String, Option<msh::MeshGeom>> = HashMap::new();
    let mut masks: HashMap<String, Option<Arc<Mask>>> = HashMap::new();
    let carriers = carriers(mdl, lod);
    let mut tris = Vec::new();
    let mut problems = Vec::new();
    for n in mdl.placed_nodes(lod) {
        if skip.contains(&n.mesh) {
            continue;
        }
        let g = meshes.entry(n.mesh.clone()).or_insert_with(|| {
            let read = || -> Result<msh::MeshGeom, String> {
                let f = find_ref(ws, &model.file, model.at.as_ref(), &n.mesh)?;
                let src = std::fs::read_to_string(&f).map_err(|e| e.to_string())?;
                let blob = std::fs::read(msh::blob_path(&f.to_string_lossy()))
                    .map_err(|e| format!("its .msh.blob can't be read: {e}"))?;
                msh::load_geometry(&src, &blob)
            };
            read()
                .map_err(|e| problems.push(format!("LOD {lod} mesh {}: {e}", n.mesh)))
                .ok()
        });
        let Some(g) = g else { continue };
        let w = &n.world;
        let place = |v: V3, one: f64| -> V3 {
            [0, 1, 2].map(|r| {
                (w[r] * v[0] as f64
                    + w[4 + r] * v[1] as f64
                    + w[8 + r] * v[2] as f64
                    + w[12 + r] * one) as f32
            })
        };
        let (group, moves) = carriers[n.node];
        for (k, s) in g.submeshes.iter().enumerate() {
            let mask = n.materials.get(k).and_then(|m| {
                let load = || mask(ws, model, m);
                masks.entry(m.clone()).or_insert_with(load).clone()
            });
            for (i, t) in s.positions.as_chunks::<3>().0.iter().enumerate() {
                let normals = s
                    .normals
                    .get(i * 3..i * 3 + 3)
                    .map(|n| [n[0], n[1], n[2]].map(|n| geom::unit(place(n, 0.0))));
                let uv = s.uvs.get(i * 3..i * 3 + 3).map(|c| [c[0], c[1], c[2]]);
                let tri = Tri::new(t.map(|p| place(p, 1.0)), normals, n.node);
                tris.extend(tri.map(|t| Tri {
                    group,
                    moves,
                    holes: mask.clone().zip(uv),
                    ..t
                }));
            }
        }
    }
    (tris, problems)
}

/// Letters, digits and underscores, for file and node names.
fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('_') {
            s.push('_');
        }
    }
    let s = s.trim_matches('_');
    let s = s.strip_prefix("decal_").unwrap_or(s);
    match s {
        "" | "decal" => "decal".into(),
        s => format!("decal_{}", s.chars().take(40).collect::<String>()),
    }
}

pub(super) fn model_dir(model: &ModelLocation) -> &Path {
    model.file.parent().unwrap_or(Path::new("."))
}

/// The files a decal called `stem` has besides its meshes.
fn material_files(dir: &Path, stem: &str) -> [PathBuf; 3] {
    [
        dir.join(format!("mat/{stem}.mtl")),
        dir.join(format!("mat/tex/{stem}_alb.dds")),
        dir.join(format!("mat/tex/{stem}_mga.dds")),
    ]
}

/// A stem no file or node uses yet.
fn free_stem(model: &ModelLocation, mdl: &Mdl, name: &str) -> String {
    let base = slug(name);
    let dir = model_dir(model);
    let nodes: HashSet<String> = (0..mdl.lods().len())
        .flat_map(|l| mdl.nodes(l))
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let msh: Vec<String> = std::fs::read_dir(dir.join("msh"))
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().to_lowercase())
                .collect()
        })
        .unwrap_or_default();
    (1..)
        .map(|i| match i {
            1 => base.clone(),
            i => format!("{base}_{i}"),
        })
        .find(|s| {
            !nodes.contains(s)
                && !material_files(dir, s).iter().any(|f| f.exists())
                && !msh.iter().any(|f| f.starts_with(&format!("{s}_lod")))
        })
        .expect("an unused name")
}

pub(super) fn leaf(node_path: &str) -> &str {
    node_path.rsplit('/').next().unwrap_or(node_path)
}

/// Later than any part of the same material type: other mods go up to 99.
const LAST: u32 = 100;

/// The material, laid out like the see-through ones in mods the game loads.
/// `scaleDownAllowed` lets the game stream in smaller textures ("else the highest
/// resolution is always used", says the wiki), which makes text soft.
///
/// Many vehicles have a see-through type on the bodyside too. If the decal is drawn
/// before that, its soft edges mix with the scenery and then hide the body behind
/// them, like a window through the train. The test sheet on a Class 313 showed what
/// helps: `sorted` draws the decal after the body, `order` alone doesn't, and with
/// `disableDepthAndNormalWrite` alone the body covers it. The game's own template
/// for glass sets both.
pub(super) fn material_text(stem: &str, look: Look) -> String {
    let map = |name: &str, sampler: &str, kind: &str| {
        format!(
            "\t\t\t{name} = {{\n\t\t\t\tfragmentSamplers = {{\n\t\t\t\t\t{sampler} = {{\n\
             \t\t\t\t\t\tfileName = \"tex/{stem}_{kind}.dds\",\n\t\t\t\t\t\ttype = \"TWOD\",\n\
             \t\t\t\t\t\tmagFilter = \"LINEAR\",\n\t\t\t\t\t\tminFilter = \"LINEAR_MIPMAP_LINEAR\",\n\
             \t\t\t\t\t\tscaleDownAllowed = false,\n\
             \t\t\t\t\t\twrapS = \"CLAMP_TO_EDGE\",\n\t\t\t\t\t\twrapT = \"CLAMP_TO_EDGE\",\n\
             \t\t\t\t\t}},\n\t\t\t\t}},\n\t\t\t}},\n"
        )
    };
    let props = |name: &str, body: &str| {
        format!("\t\t\t{name} = {{\n\t\t\t\tfragmentProperties = {{\n\t\t\t\t\t{{ {body} }},\n\t\t\t\t}},\n\t\t\t}},\n")
    };
    let alpha = match look {
        Look::Normal | Look::Glass => {
            "cutout = false, disableDepthAndNormalWrite = true, sorted = true,"
        }
        Look::LastNoDepth => "cutout = false, disableDepthAndNormalWrite = true, sorted = false,",
        Look::Last | Look::Before => "cutout = false, sorted = false,",
        Look::Cutout | Look::HardEdge => "cutout = true, sorted = false,",
        Look::Solid => "",
    };
    let mut params = String::new();
    if !alpha.is_empty() {
        params += &props("alpha_test", alpha);
    }
    params += &props("light_receiver", "isLegacyMaterial = false, lightMask = 2,");
    params += &if look == Look::Solid {
        map("map_albedo", "albedoTex", "alb")
    } else {
        map("map_albedo_opacity", "albedoOpacityTex", "alb")
    };
    params += &map("map_metal_gloss_ao", "metalGlossAoTex", "mga");
    let order = match look {
        Look::Before | Look::Glass | Look::Solid => 1,
        _ => LAST,
    };
    let kind = match look {
        Look::Solid => "PHYSICAL",
        _ => "PHYS_TRANSPARENT",
    };
    format!(
        "function data()\nreturn {{\n\t\t__version = \"\",\n\t\torder = {order},\n\t\tparams = {{\n{params}\t\t}},\n\
         \t\ttype = \"{kind}\",\n\t}}\nend\n"
    )
}

/// Whether anything but the open model uses the decal's material.
fn shared(ws: &Workspace, model: &ModelLocation, s: &Saved) -> bool {
    match ws.resolve_file(&s.mtl_file) {
        Some(at) if ws.is_current(&at.scope) => fileops::find_references(ws, &at.content_path)
            .iter()
            .any(|r| r.file != model.file),
        // Another mod's file: not ours to touch.
        _ => true,
    }
}

/// The files that belong to a decal alone.
fn own_files(ws: &Workspace, model: &ModelLocation, s: &Saved) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for m in &s.meshes {
        if let Ok(f) = find_ref(ws, &model.file, model.at.as_ref(), m) {
            out.push(PathBuf::from(msh::blob_path(&f.to_string_lossy())));
            out.push(f);
        }
    }
    out.push(s.mtl_file.clone());
    if let (Some(dir), Some(stem)) = (s.mtl_file.parent(), s.mtl_file.file_stem()) {
        let stem = stem.to_string_lossy();
        out.extend(["alb", "mga"].map(|k| dir.join(format!("tex/{stem}_{k}.dds"))));
    }
    let content = ws.current.content_dir();
    out.retain(|f| f.is_file() && f.starts_with(&content));
    out
}

/// The `.mdl` text without the decal's nodes.
fn without_nodes(mdl: &Mdl, s: &Saved) -> Result<String, String> {
    drop_nodes(mdl, |n| n.materials[..] == [s.material.clone()])
}

/// The `.mdl` text without the nodes `gone` picks.
pub(super) fn drop_nodes(mdl: &Mdl, gone: impl Fn(&PlacedNode) -> bool) -> Result<String, String> {
    let src = &mdl.file.src;
    let mut e = Edits::new();
    for lod in 0..mdl.lods().len() {
        let tables = lod_node_tables(mdl, lod);
        for n in mdl.placed_nodes(lod) {
            if !gone(&n) {
                continue;
            }
            let span = tables[n.node].span;
            let rest = &src[span.end..];
            let trimmed = rest.trim_start();
            let comma = if trimmed.starts_with(',') {
                rest.len() - trimmed.len() + 1
            } else {
                0
            };
            // Take the indentation before it as well.
            let start = src[..span.start].trim_end_matches([' ', '\t']).len();
            let start = if src[..start].ends_with('\n') {
                start - 1
            } else {
                span.start
            };
            e.replace(
                Span {
                    start,
                    end: span.end + comma,
                },
                "",
            );
        }
    }
    e.apply(src).map_err(|e| e.to_string())
}

/// Plan removing a decal: its nodes, and its files unless another model uses them.
pub fn remove(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    s: &Saved,
) -> Result<Changes, String> {
    let mut changes = vec![(
        model.file.clone(),
        Some(without_nodes(mdl, s)?.into_bytes()),
    )];
    if !shared(ws, model, s) {
        changes.extend(own_files(ws, model, s).into_iter().map(|f| (f, None)));
    }
    Ok(changes)
}

/// Whether the metadata mentions a node by name (seats, doors, bogies…).
fn metadata_strings(mdl: &Mdl) -> HashSet<String> {
    let Some(meta) = mdl.table().get("metadata") else {
        return HashSet::new();
    };
    mdl.file
        .all_strings()
        .into_iter()
        .filter(|(_, s)| s.start >= meta.span.start && s.end <= meta.span.end)
        .map(|(s, _)| s.to_string())
        .collect()
}

/// Plan writing decal `d` (with image `art`) onto the model in every LOD. `old` is
/// the decal it replaces, when an existing one was changed. Meshes in `hidden` are
/// looked through, not covered.
pub fn save(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    d: &Decal,
    art: &Art,
    old: Option<&Saved>,
    hidden: &HashSet<String>,
) -> Result<Plan, String> {
    // Decals don't stick to each other: both lie on the body.
    let mut skip = hidden.clone();
    skip.extend(list(ws, model, mdl).into_iter().flat_map(|s| s.meshes));
    skip.extend(super::test_sheet::meshes(mdl));

    let mut changes: Changes = Vec::new();
    let mut stem = None;
    let base = match old {
        None => mdl.clone(),
        Some(s) => {
            if !shared(ws, model, s) {
                changes.extend(own_files(ws, model, s).into_iter().map(|f| (f, None)));
                // Keep the files' names while the decal keeps its own.
                stem = (s.decal.name == d.name)
                    .then(|| s.mtl_file.file_stem())
                    .flatten()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|_| s.mtl_file.parent() == Some(&model_dir(model).join("mat")));
            }
            Mdl::parse(without_nodes(mdl, s)?).map_err(|e| e.to_string())?
        }
    };
    let stem = stem.unwrap_or_else(|| free_stem(model, mdl, &d.name));
    let mut put = |path: PathBuf, bytes: Vec<u8>| match changes.iter_mut().find(|(p, _)| *p == path)
    {
        Some(slot) => slot.1 = Some(bytes),
        None => changes.push((path, Some(bytes))),
    };

    let dir = model_dir(model);
    let item = Item {
        decal: d,
        cover: art.cover_for(d.mirror),
        shapes: d.plate.as_ref().map(|p| plate::shapes(art, p, d)),
        material: format!("mat/{stem}.mtl"),
        stem,
    };
    let laid = lay(ws, model, &base, std::slice::from_ref(&item), &skip, &[])?;
    for (path, bytes) in laid.files {
        put(path, bytes);
    }
    let stem = item.stem;

    let [mtl, alb, mga] = material_files(dir, &stem);
    let json = serde_json::to_string(d).map_err(|e| e.to_string())?;
    let text = format!(
        "{}-- Made by Modular Creation Engine's Decals window, which reads its settings from the line below.\n{MARK}{json}\n",
        material_text(
            &stem,
            match d.plate {
                Some(_) => Look::Solid,
                None => Look::Normal,
            }
        )
    );
    put(mtl, text.into_bytes());
    let mut picture = art.texture(d.mirror, art::MAX_SIDE);
    let mut finish = match &d.plate {
        Some(p) => {
            // Solid: what's under the picture's clear parts never shows.
            picture.pixels_mut().for_each(|p| p.0[3] = 255);
            let (w, h) = picture.dimensions();
            art.plate_finish(p, d.mirror, w.min(1024), h.min(1024))
        }
        None => art::finish_texture(d.gloss),
    };
    if d.flip_v {
        // The mesh is turned over as well, so it looks the same if the game reads
        // textures the way the preview does.
        image::imageops::flip_vertical_in_place(&mut picture);
        image::imageops::flip_vertical_in_place(&mut finish);
    }
    put(alb, art::to_dds(&picture));
    put(mga, art::to_dds(&finish));
    Ok(Plan {
        changes,
        triangles: laid.triangles,
        notes: laid.notes,
    })
}

/// One decal to lay onto the model.
pub(super) struct Item<'a> {
    pub decal: &'a Decal,
    pub cover: Cover,
    /// Its node and mesh files start with this.
    pub stem: String,
    /// As the `.mdl` writes it.
    pub material: String,
    /// A plate's outlines, close up and further away.
    pub shapes: Option<[plate::Shape; 2]>,
}

pub(super) struct Laid {
    /// The meshes and the changed `.mdl`.
    pub files: Vec<(PathBuf, Vec<u8>)>,
    pub triangles: usize,
    pub notes: Vec<String>,
}

/// Press decals onto every LOD of `base`: their meshes, and the `.mdl` with their
/// nodes. `extra` is more nodes to add: the LOD, the node they go under, the text.
pub(super) fn lay(
    ws: &Workspace,
    model: &ModelLocation,
    base: &Mdl,
    items: &[Item],
    skip: &HashSet<String>,
    extra: &[(usize, usize, String)],
) -> Result<Laid, String> {
    let dir = model_dir(model);
    let src = &base.file.src;
    let mut files = Vec::new();
    let mut edits = Edits::new();
    let mut notes = Vec::new();
    let mut triangles = 0;
    // The same surface node gets the same decal node name in every LOD.
    let mut suffixes: Vec<Vec<String>> = vec![Vec::new(); items.len()];
    let mut missed = Vec::new();

    for lod in 0..base.lods().len() {
        let (tris, problems) = surface(ws, model, base, lod, skip);
        notes.extend(problems);
        let nodes = base.nodes(lod);
        let carriers = carriers(base, lod);
        let tables = lod_node_tables(base, lod);
        // Where each new node goes: the table whose `children` it joins.
        let mut additions: BTreeMap<usize, String> = BTreeMap::new();
        let mut found = false;
        for (item, suffixes) in items.iter().zip(&mut suffixes) {
            let (d, stem) = (item.decal, &item.stem);
            let pieces: Vec<(Piece, V3)> = d
                .frames()
                .iter()
                .flat_map(|f| {
                    let right = f.right;
                    let pieces = match (&d.plate, &item.shapes) {
                        (Some(p), Some(shapes)) => {
                            let shape = &shapes[lod.min(1)];
                            plate::press(&tris, d, p, f, shape, &item.cover)
                                .into_iter()
                                .collect()
                        }
                        _ => geom::press(&tris, d, f, &item.cover),
                    };
                    pieces.into_iter().map(move |p| (p, right))
                })
                .collect();
            let mut by_node: BTreeMap<usize, Vec<(&Piece, V3)>> = BTreeMap::new();
            for (p, r) in &pieces {
                by_node.entry(carriers[p.node].0).or_default().push((p, *r));
            }
            found |= !by_node.is_empty();
            for (node, pieces) in by_node {
                // The root's name often says which LOD it is, so it goes without.
                let name = match nodes[node].parent {
                    Some(_) => leaf(&nodes[node].node_path).to_string(),
                    None => String::new(),
                };
                let k = suffixes.iter().position(|s| *s == name).unwrap_or_else(|| {
                    suffixes.push(name.clone());
                    suffixes.len() - 1
                });
                let part = if k == 0 {
                    String::new()
                } else {
                    format!("_p{}", k + 1)
                };
                let inverse = invert(&world_of(base, lod, node)).ok_or_else(|| {
                    format!(
                        "node \"{}\" is squashed flat, so nothing can be put on it",
                        nodes[node].node_path
                    )
                })?;
                let mesh = geom::to_mesh(&pieces, &inverse, d.flip_v);
                mesh.check()?;
                if lod == 0 {
                    triangles += mesh.submeshes[0].indices[0].1.len() / 3;
                }
                let (text, blob) = mesh.write();
                let file = format!("msh/{stem}_lod{lod}{part}.msh");
                files.push((dir.join(format!("{file}.blob")), blob));
                files.push((dir.join(&file), text.into_bytes()));

                additions.entry(node).or_default().push_str(&format!(
                    "{{ materials = {{ \"{}\", }}, mesh = \"{file}\", name = \"{stem}{part}\", transf = {{ 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, }}, }},",
                    item.material
                ));
            }
        }
        if !found {
            missed.push(lod);
        }
        for (_, node, text) in extra.iter().filter(|(l, ..)| *l == lod) {
            additions.entry(*node).or_default().push_str(text);
        }
        for (into, text) in additions {
            add_children(&mut edits, src, tables[into], &text);
        }
    }
    if missed.len() == base.lods().len() {
        return Err(
            "there's no surface behind the decal: move it onto the model, or raise Reach".into(),
        );
    }
    if !missed.is_empty() {
        let l: Vec<String> = missed.iter().map(usize::to_string).collect();
        notes.push(format!(
            "LOD {} has no surface there, so the decal isn't shown at that distance",
            l.join(", ")
        ));
    }
    let text = edits.apply(src).map_err(|e| e.to_string())?;
    // Never hand back a model the game couldn't read.
    LuaFile::parse(text.clone()).map_err(|e| format!("the changed model isn't readable: {e}"))?;
    files.push((model.file.clone(), text.into_bytes()));
    Ok(Laid {
        files,
        triangles,
        notes,
    })
}

/// Add node texts to the end of a node's `children`.
pub(super) fn add_children(edits: &mut Edits, src: &str, node: &Node, text: &str) {
    let children = node
        .as_table()
        .and_then(|t| t.get("children"))
        .filter(|c| c.as_table().is_some());
    let Some(c) = children else {
        set_field(edits, src, node, "children", &format!("{{ {text} }}"));
        return;
    };
    let close = c.span.end - 1;
    let inside = src[c.span.start..close].trim_end();
    let at = c.span.start + inside.len();
    let comma = if inside.ends_with(['{', ',', ';']) {
        ""
    } else {
        ","
    };
    edits.replace(Span { start: at, end: at }, format!("{comma}\n{text}"));
}
