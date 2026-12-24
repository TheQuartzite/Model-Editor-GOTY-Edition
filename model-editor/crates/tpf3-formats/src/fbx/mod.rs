//! Importing `.fbx` models: `.msh`, `.mdl`, `.mtl`, textures and `.ani` files out of
//! what Blender and other 3D programs export.
//!
//! - [`read`]: the `.fbx` file as plain nodes, meshes, materials and animations.
//! - [`names`]: the official editor's naming rules (`|tag`, `#comment`, `_lodN`).
//! - [`geom`]: imported meshes as TPF3 ones, with tangents.
//! - [`textures`]: the textures and type each material gets.
//! - [`meta`]: lights, seats, labels and the like from specially named objects.
//! - [`build`]: all of it together, as a new model or as parts of an existing one.
//!
//! [`open`] reads a file and its other LODs, [`build::build`] works out every file
//! without writing any, and [`build::Import::commit`] writes them.

pub mod build;
pub mod geom;
pub mod meta;
pub mod names;
pub mod read;
pub mod textures;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::material::Catalog;
use textures::Found;

/// One LOD: which file it's in and, if that file holds several, which part of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    pub scene: usize,
    pub only: Option<usize>,
}

/// An `.fbx` with its other LODs, read and ready to be built from.
#[derive(Debug, Clone, Default)]
pub struct Files {
    pub scenes: Vec<read::Scene>,
    pub lods: Vec<Source>,
    /// Every material by its name, with what was found for it.
    pub materials: BTreeMap<String, Found>,
    /// Every animation, as named in the file.
    pub clips: Vec<String>,
    pub notes: Vec<String>,
}

/// The name a material goes by: without its tag, comment and Blender's `.001`.
pub(crate) fn material_key(raw: &str) -> String {
    let base = names::without_number(names::split(raw).base);
    if base.is_empty() {
        "material".into()
    } else {
        base.to_string()
    }
}

/// The files of a model's LODs: `x_lod0.fbx`, `x_lod1.fbx` and so on beside `file`,
/// or `file` alone.
pub fn lod_files(file: &Path) -> Vec<PathBuf> {
    let stem = |p: &Path| {
        p.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let own = stem(file);
    let (base, Some(_)) = names::lod(&own) else {
        return vec![file.to_path_buf()];
    };
    let mut found: BTreeMap<usize, PathBuf> = BTreeMap::new();
    for e in std::fs::read_dir(file.parent().unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .flatten()
    {
        let p = e.path();
        let s = stem(&p);
        let is_fbx = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("fbx"));
        if let (true, (b, Some(n))) = (is_fbx, names::lod(&s)) {
            if b.eq_ignore_ascii_case(base) {
                found.insert(n, p);
            }
        }
    }
    // Without a LOD 0 the numbers mean something else.
    if found.contains_key(&0) {
        found.into_values().collect()
    } else {
        vec![file.to_path_buf()]
    }
}

/// Read `file` and the other LODs beside it.
pub fn open(file: &Path, cat: &Catalog) -> Result<Files, String> {
    let mut out = Files::default();
    let files = lod_files(file);
    for f in &files {
        out.scenes.push(read::read(f)?);
    }
    if files.len() > 1 {
        out.lods = (0..files.len())
            .map(|scene| Source { scene, only: None })
            .collect();
    } else {
        let lods: BTreeSet<usize> = node_lods(&out.scenes[0])
            .into_iter()
            .zip(&out.scenes[0].nodes)
            .filter(|(_, n)| n.mesh.is_some())
            .map(|(l, _)| l.unwrap_or(0))
            .collect();
        out.lods = match lods.len() {
            0 | 1 => vec![Source {
                scene: 0,
                only: None,
            }],
            _ => lods
                .into_iter()
                .map(|l| Source {
                    scene: 0,
                    only: Some(l),
                })
                .collect(),
        };
    }
    if out
        .scenes
        .iter()
        .all(|s| s.nodes.iter().all(|n| n.mesh.is_none()))
    {
        return Err(format!(
            "{} has no meshes in it",
            file.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    let mut notes = BTreeSet::new();
    for s in &out.scenes {
        let dir = s.file.parent().unwrap_or(Path::new("."));
        for (i, m) in s.materials.iter().enumerate() {
            let used = s.nodes.iter().any(|n| {
                n.mesh.is_some_and(|k| {
                    s.meshes[k]
                        .parts
                        .iter()
                        .any(|p| n.materials.get(p.slot) == Some(&Some(i)))
                })
            });
            if used {
                out.materials
                    .entry(material_key(&m.name))
                    .or_insert_with(|| textures::find(m, dir, cat));
            }
        }
        for c in &s.clips {
            if !out.clips.contains(c) {
                out.clips.push(c.clone());
            }
        }
        notes.extend(s.notes.iter().cloned());
    }
    out.notes = notes.into_iter().collect();
    Ok(out)
}

/// The LOD in each node's name, or in the name of what it's attached to.
pub(crate) fn node_lods(s: &read::Scene) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = Vec::with_capacity(s.nodes.len());
    for n in &s.nodes {
        let own = names::lod(names::split(&n.name).base).1;
        out.push(own.or_else(|| n.parent.and_then(|p| out[p])));
    }
    out
}

impl Files {
    /// The objects with a mesh in the nearest LOD: name, and how many triangles.
    pub fn parts(&self) -> Vec<(String, usize)> {
        let Some(l) = self.lods.first() else {
            return Vec::new();
        };
        let s = &self.scenes[l.scene];
        let lods = node_lods(s);
        let mut out: Vec<(String, usize)> = Vec::new();
        for (i, n) in s.nodes.iter().enumerate() {
            let Some(m) = n.mesh.filter(|_| meta::of_node(n).is_none()) else {
                continue;
            };
            if l.only.is_some_and(|o| lods[i].unwrap_or(0) != o) {
                continue;
            }
            let name = build::part_name(&n.name);
            let tris = s.meshes[m].parts.iter().map(|p| p.corners.len() / 3).sum();
            match out.iter_mut().find(|(k, _)| *k == name) {
                Some((_, t)) => *t += tris,
                None => out.push((name, tris)),
            }
        }
        out
    }
}
