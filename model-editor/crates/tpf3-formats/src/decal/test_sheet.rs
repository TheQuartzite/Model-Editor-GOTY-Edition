//! A sheet of numbered test decals, for finding out in one start of the game which
//! kind the game shows.
//!
//! Eight squares fill the place of the decal being placed, each with its number and
//! made another way ([`TILES`]). A copy of one of the model's own meshes also floats
//! over the roof: when not even that shows, the game isn't reading this `.mdl`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use image::{Rgba, RgbaImage};

use super::art::{self, Art};
use super::files::{self, Item, Plan};
use super::geom::{self, Tri};
use super::Decal;
use crate::mdl::Mdl;
use crate::mdl_edit::world_of;
use crate::scene::{invert, load_material, ModelLocation};
use crate::workspace::Workspace;

/// Every test node and file starts with this. Decals of the user's own start with
/// `decal_` or are called `decal`, so they can't be mistaken for one.
const PREFIX: &str = "decaltest_";

/// How a decal's material is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// What decals get.
    Normal,
    /// What decals got up to 0.5.19: drawn with a depth offset.
    Before,
    /// Seen from both sides, in case the triangles face the wrong way in the game.
    TwoSided,
    /// With a depth offset that's always drawn, like tram tracks in a street.
    Forced,
    /// Holes instead of see-through.
    Cutout,
    /// Not see-through at all.
    Solid,
    /// The bodyside's own material on the decal's mesh.
    Borrowed,
}

/// The squares: how each is made, how far it floats off the surface (metres) and
/// what it is, for the panel.
pub const TILES: [(Look, f32, &str); 8] = [
    (Look::Normal, 0.005, "the new material"),
    (Look::Before, 0.003, "as saved by 0.5.19"),
    (Look::Normal, 0.03, "3 cm off the surface"),
    (Look::TwoSided, 0.03, "seen from both sides"),
    (Look::Forced, 0.005, "always drawn"),
    (Look::Cutout, 0.03, "cut out, not see-through"),
    (Look::Solid, 0.03, "a solid material"),
    (
        Look::Borrowed,
        0.15,
        "a plate 15 cm off the side in the bodyside's own material, no number",
    ),
];

const COLOURS: [[u8; 3]; 8] = [
    [214, 40, 40],
    [30, 90, 200],
    [20, 140, 60],
    [230, 120, 0],
    [130, 40, 170],
    [0, 140, 150],
    [30, 30, 30],
    [200, 30, 120],
];

/// 5 × 7 dots per digit, a byte per row.
const DIGITS: [[u8; 7]; 8] = [
    [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
    [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
    [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e],
    [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
    [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
    [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
    [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
];

/// A white digit on a coloured square.
fn tile_picture(i: usize) -> RgbaImage {
    let [r, g, b] = COLOURS[i];
    RgbaImage::from_fn(256, 256, |x, y| {
        // 28 pixels a dot, in the middle.
        let (cx, cy) = (
            (x as i32 - 58).div_euclid(28),
            (y as i32 - 30).div_euclid(28),
        );
        let on = (0..5).contains(&cx)
            && (0..7).contains(&cy)
            && DIGITS[i][cy as usize] >> (4 - cx) & 1 == 1;
        Rgba(if on { [255; 4] } else { [r, g, b, 255] })
    })
}

fn is_test(node_path: &str) -> bool {
    files::leaf(node_path).starts_with(PREFIX)
}

/// The test sheet's meshes, as the `.mdl` writes them. Empty without one.
pub fn meshes(mdl: &Mdl) -> HashSet<String> {
    (0..mdl.lods().len())
        .flat_map(|l| mdl.placed_nodes(l))
        .filter(|n| is_test(&n.node_path) && n.mesh.contains(PREFIX))
        .map(|n| n.mesh)
        .collect()
}

/// Plan taking the test sheet off again, with its files.
pub fn remove(model: &ModelLocation, mdl: &Mdl) -> Result<files::Changes, String> {
    let text = files::drop_nodes(mdl, |n| is_test(&n.node_path))?;
    let mut changes = vec![(model.file.clone(), Some(text.into_bytes()))];
    for d in ["msh", "mat", "mat/tex"] {
        let Ok(dir) = std::fs::read_dir(files::model_dir(model).join(d)) else {
            continue;
        };
        let mut found: Vec<PathBuf> = dir
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(PREFIX))
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        found.sort();
        changes.extend(found.into_iter().map(|p| (p, None)));
    }
    Ok(changes)
}

/// Plan putting the sheet where `at` is, replacing an earlier one.
pub fn save(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    at: &Decal,
    hidden: &HashSet<String>,
) -> Result<Plan, String> {
    let mut changes = remove(model, mdl)?;
    let base = Mdl::parse(files::drop_nodes(mdl, |n| is_test(&n.node_path))?)
        .map_err(|e| e.to_string())?;
    let mut skip = hidden.clone();
    skip.extend(
        files::list(ws, model, &base)
            .into_iter()
            .flat_map(|s| s.meshes),
    );

    let (floating, own_material) = floating_copies(ws, model, &base, &skip);
    let own_material = own_material.ok_or("the model has no solid material to compare with")?;

    // Four by two squares in the decal's place.
    let frame = &at.frames()[0];
    let side = (at.width / 4.0).min(at.height / 2.0);
    let decals: Vec<Decal> = TILES
        .iter()
        .enumerate()
        .map(|(i, (_, offset, _))| {
            let (col, row) = ((i % 4) as f32 - 1.5, 0.5 - (i / 4) as f32);
            Decal {
                center: geom::add(
                    at.center,
                    geom::add(
                        geom::scale(frame.right, col * side),
                        geom::scale(frame.up, row * side),
                    ),
                ),
                width: side * 0.92,
                height: side * 0.92,
                mirror: false,
                offset: *offset,
                ..at.clone()
            }
        })
        .collect();
    let items: Vec<Item> = decals
        .iter()
        .enumerate()
        .map(|(i, decal)| {
            let stem = format!("{PREFIX}{}", i + 1);
            Item {
                decal,
                cover: vec![[0.0, 0.0, 1.0, 1.0]],
                material: match TILES[i].0 {
                    Look::Borrowed => own_material.clone(),
                    _ => format!("mat/{stem}.mtl"),
                },
                stem,
                shapes: None,
            }
        })
        .collect();
    let laid = files::lay(ws, model, &base, &items, &skip, &floating)?;

    let mut put = |path: PathBuf, bytes: Vec<u8>| match changes.iter_mut().find(|(p, _)| *p == path)
    {
        Some(slot) => slot.1 = Some(bytes),
        None => changes.push((path, Some(bytes))),
    };
    for (path, bytes) in laid.files {
        put(path, bytes);
    }
    let mga = art::to_dds(&art::finish_texture(at.gloss));
    for (i, item) in items.iter().enumerate() {
        let look = TILES[i].0;
        if look == Look::Borrowed {
            continue;
        }
        let mat = files::model_dir(model).join("mat");
        let mut picture = Art::new(tile_picture(i))?.texture(false, art::MAX_SIDE);
        if at.flip_v {
            image::imageops::flip_vertical_in_place(&mut picture);
        }
        let stem = &item.stem;
        put(
            mat.join(format!("{stem}.mtl")),
            files::material_text(stem, look).into_bytes(),
        );
        put(
            mat.join(format!("tex/{stem}_alb.dds")),
            art::to_dds(&picture),
        );
        put(mat.join(format!("tex/{stem}_mga.dds")), mga.clone());
    }
    Ok(Plan {
        changes,
        triangles: laid.triangles,
        notes: laid.notes,
    })
}

/// For each LOD, a node that shows the model's biggest solid mesh once more, just
/// over the roof (as [`files::lay`] takes them), and that mesh's material.
#[allow(clippy::type_complexity)]
fn floating_copies(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    skip: &HashSet<String>,
) -> (Vec<(usize, usize, String)>, Option<String>) {
    let mut out = Vec::new();
    let mut own = None;
    let mut lift = None;
    for lod in 0..mdl.lods().len() {
        let (tris, _) = files::surface(ws, model, mdl, lod, skip);
        let mut count: HashMap<usize, usize> = HashMap::new();
        for t in &tris {
            *count.entry(t.node).or_default() += 1;
        }
        let carriers = files::carriers(mdl, lod);
        let placed = mdl.placed_nodes(lod);
        let best = placed
            .iter()
            .filter(|n| !carriers[n.node].1 && !n.materials.is_empty())
            .filter(|n| {
                n.materials.iter().all(|m| {
                    !load_material(ws, model, model.at.as_ref(), m, &mut Vec::new()).transparent
                })
            })
            .max_by_key(|n| count.get(&n.node).copied().unwrap_or(0));
        let Some(n) = best else { continue };
        own.get_or_insert_with(|| n.materials[0].clone());
        let up = *lift.get_or_insert_with(|| height(&tris) + 0.5);
        let Some(inverse) = invert(&world_of(mdl, lod, 0)) else {
            continue;
        };
        let mut world = n.world;
        world[14] += up as f64;
        let list = |v: &[String]| v.iter().map(|m| format!("\"{m}\", ")).collect::<String>();
        let transf: String = (0..16)
            .map(|i| {
                let v: f64 = (0..4)
                    .map(|k| inverse[k * 4 + i % 4] * world[i / 4 * 4 + k])
                    .sum();
                format!("{}, ", v as f32)
            })
            .collect();
        out.push((
            lod,
            0,
            format!(
                "{{ materials = {{ {}}}, mesh = \"{}\", name = \"{PREFIX}copy\", transf = {{ {transf}}}, }},",
                list(&n.materials),
                n.mesh
            ),
        ));
    }
    (out, own)
}

fn height(tris: &[Tri]) -> f32 {
    let z = || tris.iter().flat_map(|t| t.p.iter().map(|p| p[2]));
    (z().fold(f32::MIN, f32::max) - z().fold(f32::MAX, f32::min)).max(0.0)
}
