//! Put a whole model together for the 3D preview: every node of one LOD with its
//! transform, the mesh it draws, and each part's material and base-colour texture,
//! all looked up through the same paths the game uses.
//!
//! Nothing here stops at the first problem. Whatever can't be found or read is
//! listed in [`Scene::problems`] and the rest of the model is still shown.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::mdl::Mdl;
use crate::msh::{self, MeshGeom};
use crate::mtl::Mtl;
use crate::path::{ResPath, Resolved, Scope};
use crate::texture::{self, Rgba};
use crate::workspace::{Location, Workspace};

/// Base-colour maps, in the order we look for them.
pub const ALBEDO_MAPS: &[&str] = &[
    "map_albedo_opacity",
    "map_albedo",
    "map_albedo_gloss",
    "map_color_alpha",
];

/// Where the model being previewed lives.
#[derive(Debug, Clone)]
pub struct ModelLocation {
    pub file: PathBuf,
    /// Which mod (or the base game) and the content path, when known.
    pub at: Option<Resolved>,
}

impl ModelLocation {
    /// Work out where `file` sits among the workspace's mods and the base game.
    pub fn find(ws: &Workspace, file: &Path) -> ModelLocation {
        ModelLocation {
            file: file.to_path_buf(),
            at: located(ws, file),
        }
    }
}

/// The mod folder holding `file` (the folder above `content/` with a `mod.json`).
pub fn mod_root_of(file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "content"))
        .and_then(Path::parent)
        .filter(|r| r.join("mod.json").is_file())
        .map(Path::to_path_buf)
}

#[derive(Debug, Clone)]
pub struct SceneMaterial {
    /// As written in the `.mdl`.
    pub path: String,
    pub file: Option<PathBuf>,
    pub kind: Option<String>,
    /// Drawn blended (glass, windows) rather than solid.
    pub transparent: bool,
    /// The base-colour texture as found on disk (may be the `.tga` beside a missing `.dds`).
    pub albedo: Option<PathBuf>,
}

/// One drawable piece: one sub-mesh of one node, already moved into place.
#[derive(Debug, Clone)]
pub struct Part {
    pub node_path: String,
    pub mesh_path: String,
    pub submesh: usize,
    /// Index into [`Scene::materials`], or `None` if the node lists too few materials.
    pub material: Option<usize>,
    /// Model-space triangle list.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub lod: usize,
    pub lod_count: usize,
    pub parts: Vec<Part>,
    pub materials: Vec<SceneMaterial>,
    /// Decoded textures by file.
    pub textures: BTreeMap<PathBuf, Rgba>,
    /// Every file read, with its modification time, for live reload.
    pub watched: Vec<(PathBuf, Option<SystemTime>)>,
    pub bb_min: [f32; 3],
    pub bb_max: [f32; 3],
    pub triangles: usize,
    pub problems: Vec<String>,
}

pub fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Find `written` (a path inside a file at `from`) on disk.
fn find(
    ws: &Workspace,
    from_file: &Path,
    from_at: Option<&Resolved>,
    written: &str,
) -> Result<PathBuf, String> {
    let rp = ResPath::parse(written).map_err(|e| format!("\"{written}\": {e}"))?;
    match from_at {
        Some(at) => match ws.locate(&rp.resolve(&at.content_path, &at.scope)) {
            Location::Found(p) => Ok(p),
            Location::Missing(p) => {
                if crate::validate::swap_texture_ext(&p).is_some_and(|a| a.is_file()) {
                    Ok(p)
                } else {
                    Err(format!(
                        "\"{written}\" not found (looked for {})",
                        p.display()
                    ))
                }
            }
            Location::Unknown(why) => Err(format!("\"{written}\" can't be looked up: {why}")),
        },
        None => {
            // A loose model outside any mod: relative paths still work.
            if rp.scope == Scope::Current && !rp.absolute {
                let p = from_file.parent().unwrap_or(Path::new(".")).join(&rp.path);
                if p.is_file() || crate::validate::swap_texture_ext(&p).is_some_and(|a| a.is_file())
                {
                    return Ok(p);
                }
                return Err(format!(
                    "\"{written}\" not found (looked for {})",
                    p.display()
                ));
            }
            Err(format!(
                "\"{written}\" can't be looked up because this model isn't inside a mod or the game folder"
            ))
        }
    }
}

/// Where a found file sits, so paths inside it can be resolved in turn.
fn located(ws: &Workspace, file: &Path) -> Option<Resolved> {
    let roots = std::iter::once((Scope::Current, ws.current.content_dir()))
        .chain(ws.base_content.clone().map(|c| (Scope::BaseGame, c)))
        .chain(
            ws.other_mods
                .iter()
                .map(|(id, c)| (Scope::Mod(id.clone()), c.clone())),
        );
    for (scope, root) in roots {
        if let Ok(rel) = file.strip_prefix(&root) {
            if root.as_os_str().is_empty() {
                continue;
            }
            return Some(Resolved {
                scope,
                content_path: rel.to_string_lossy().replace('\\', "/"),
            });
        }
    }
    None
}

fn transform(m: &[f64; 16], p: [f32; 3], w: f64) -> [f32; 3] {
    let v = [p[0] as f64, p[1] as f64, p[2] as f64, w];
    let mut o = [0.0f32; 3];
    for (r, out) in o.iter_mut().enumerate() {
        *out = (0..4).map(|k| m[k * 4 + r] * v[k]).sum::<f64>() as f32;
    }
    o
}

/// Assemble LOD `lod` of `mdl`.
pub fn build(ws: &Workspace, model: &ModelLocation, mdl: &Mdl, lod: usize) -> Scene {
    let mut sc = Scene {
        lod,
        lod_count: mdl.lods().len(),
        ..Default::default()
    };
    sc.watched.push((model.file.clone(), mtime(&model.file)));
    if sc.lod_count == 0 {
        sc.problems.push("the model has no LODs".into());
        return sc;
    }
    let at = model.at.as_ref();
    let mut meshes: BTreeMap<PathBuf, Result<MeshGeom, String>> = BTreeMap::new();
    let mut mat_index: BTreeMap<String, usize> = BTreeMap::new();

    for node in mdl.placed_nodes(lod) {
        if node.unreadable_transf {
            sc.problems.push(format!(
                "node \"{}\": its transf isn't 16 plain numbers, so it's drawn unmoved",
                node.node_path
            ));
        }
        let mesh_file = match find(ws, &model.file, at, &node.mesh) {
            Ok(p) => p,
            Err(e) => {
                sc.problems
                    .push(format!("node \"{}\" mesh {e}", node.node_path));
                continue;
            }
        };
        let geom = meshes.entry(mesh_file.clone()).or_insert_with(|| {
            let blob_file = PathBuf::from(msh::blob_path(&mesh_file.to_string_lossy()));
            let src = std::fs::read_to_string(&mesh_file)
                .map_err(|e| format!("can't read {}: {e}", mesh_file.display()))?;
            let blob = std::fs::read(&blob_file)
                .map_err(|e| format!("can't read {}: {e}", blob_file.display()))?;
            msh::load_geometry(&src, &blob).map_err(|e| format!("{}: {e}", mesh_file.display()))
        });
        let geom = match geom {
            Ok(g) => g.clone(),
            Err(e) => {
                sc.problems
                    .push(format!("node \"{}\": {e}", node.node_path));
                continue;
            }
        };
        if geom.submeshes.len() != node.materials.len() {
            sc.problems.push(format!(
                "node \"{}\" lists {} material(s) but its mesh has {} part(s)",
                node.node_path,
                node.materials.len(),
                geom.submeshes.len()
            ));
        }
        // Normals move with the rotation part only. Good enough for the
        // rigid, uniformly scaled transforms vehicles use.
        for (si, sub) in geom.submeshes.into_iter().enumerate() {
            let material = node.materials.get(si).map(|m| {
                *mat_index.entry(m.clone()).or_insert_with(|| {
                    sc.materials
                        .push(load_material(ws, model, at, m, &mut sc.problems));
                    sc.materials.len() - 1
                })
            });
            let w = &node.world;
            sc.parts.push(Part {
                node_path: node.node_path.clone(),
                mesh_path: node.mesh.clone(),
                submesh: si,
                material,
                positions: sub
                    .positions
                    .iter()
                    .map(|p| transform(w, *p, 1.0))
                    .collect(),
                normals: sub
                    .normals
                    .iter()
                    .map(|n| {
                        let v = transform(w, *n, 0.0);
                        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
                        [v[0] / l, v[1] / l, v[2] / l]
                    })
                    .collect(),
                uvs: sub.uvs,
            });
        }
    }
    for f in meshes.keys() {
        let blob = PathBuf::from(msh::blob_path(&f.to_string_lossy()));
        sc.watched.push((f.clone(), mtime(f)));
        sc.watched.push((blob.clone(), mtime(&blob)));
    }

    // Textures.
    for m in &mut sc.materials {
        if let Some(f) = &m.file {
            sc.watched.push((f.clone(), mtime(f)));
        }
        let Some(want) = m.albedo.clone() else {
            continue;
        };
        match texture::load(&want) {
            Ok((img, actual)) => {
                sc.watched.push((actual.clone(), mtime(&actual)));
                sc.textures.insert(actual.clone(), img);
                m.albedo = Some(actual);
            }
            Err(e) => {
                sc.problems
                    .push(format!("material \"{}\" base colour: {e}", m.path));
                sc.watched.push((want.clone(), mtime(&want)));
                m.albedo = None;
            }
        }
    }

    // Bounds from the geometry itself; the .mdl's boundingInfo is often loose.
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in sc.parts.iter().flat_map(|p| &p.positions) {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if lo[0] > hi[0] {
        let (a, b) = mdl.bounding_box().unwrap_or(([-1.0; 3], [1.0; 3]));
        lo = a.map(|v| v as f32);
        hi = b.map(|v| v as f32);
    }
    sc.bb_min = lo;
    sc.bb_max = hi;
    sc.triangles = sc.parts.iter().map(|p| p.positions.len() / 3).sum();
    sc
}

fn load_material(
    ws: &Workspace,
    model: &ModelLocation,
    at: Option<&Resolved>,
    written: &str,
    problems: &mut Vec<String>,
) -> SceneMaterial {
    let mut m = SceneMaterial {
        path: written.to_string(),
        file: None,
        kind: None,
        transparent: false,
        albedo: None,
    };
    let file = match find(ws, &model.file, at, written) {
        Ok(f) => f,
        Err(e) => {
            problems.push(format!("material {e}"));
            return m;
        }
    };
    m.file = Some(file.clone());
    let mtl = match std::fs::read_to_string(&file)
        .map_err(|e| e.to_string())
        .and_then(|t| Mtl::parse(t).map_err(|e| e.to_string()))
    {
        Ok(x) => x,
        Err(e) => {
            problems.push(format!("material {}: can't read: {e}", file.display()));
            return m;
        }
    };
    m.kind = mtl.material_type().map(str::to_string);
    m.transparent = m.kind.as_deref().is_some_and(|k| k.contains("TRANSPARENT"));
    let textures = mtl.textures();
    let Some(t) = ALBEDO_MAPS
        .iter()
        .find_map(|name| textures.iter().find(|t| t.map == *name))
    else {
        return m;
    };
    let mtl_at = located(ws, &file);
    match find(ws, &file, mtl_at.as_ref(), &t.path) {
        Ok(p) => m.albedo = Some(p),
        Err(e) => problems.push(format!("material \"{written}\" base colour {e}")),
    }
    m
}
