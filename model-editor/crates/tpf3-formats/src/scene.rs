//! Put a whole model together for the 3D preview: every node of one LOD with its
//! transform, the mesh it draws, and each part's material and base-colour texture,
//! all looked up through the same paths the game uses.
//!
//! Nothing here stops at the first problem. Whatever can't be found or read is
//! listed in [`Scene::problems`] and the rest of the model is still shown.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::anim::{self, AnimSource, Track};
use crate::mdl::{mat_mul, Mdl, IDENTITY};
use crate::msh::{self, MeshGeom};
use crate::mtl::Mtl;
use crate::path::{ResPath, Resolved, Scope};
use crate::texture::{self, Compressed, GpuFormats, GpuTexture, Rgba};
use crate::workspace::{Location, Workspace};

/// Base-colour maps, in the order we look for them.
pub const ALBEDO_MAPS: &[&str] = &[
    "map_albedo_opacity",
    "map_albedo",
    "map_albedo_gloss",
    "map_color_alpha",
    "map_color",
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
    /// Drawn blended (glass, windows) rather than solid: a `PHYS_TRANSPARENT…` type.
    pub transparent: bool,
    /// An opaque type that still cuts holes where the texture's alpha is low
    /// (`alpha_test.cutout`, or a `map_color_alpha`), e.g. railings.
    pub cutout: bool,
    /// The base-colour texture as found on disk (may be the `.tga` beside a missing `.dds`).
    /// For a light material, its `map_emissive`.
    pub albedo: Option<PathBuf>,
    /// A light (`EMISSIVE…` type): drawn glowing when its lights are on.
    pub emissive: bool,
    /// `light_receiver.lightMask` has the interior bit (32): lit by interior lights.
    pub interior: bool,
    /// `map_metal_gloss_ao`: R metal, G gloss, B ambient occlusion.
    pub mga: Option<PathBuf>,
    /// `map_cblend_dirt_rust` (or `map_cblend`): R colour blend (where the player
    /// can recolour), G dirt, B rust (the TPF2 layout; unconfirmed for TPF3). Used by
    /// the icon maker's masks and, when asked for, the colour blend / dirt / rust
    /// preview.
    pub cblend: Option<PathBuf>,
    /// `map_normal`: small surface detail, in red and green.
    pub normal: Option<PathBuf>,
    /// No `map_metal_gloss_ao`: the gloss is the alpha of `map_albedo_gloss`.
    pub gloss_in_alpha: bool,
    pub look: MaterialLook,
}

/// The numbers of a material that change how its textures look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialLook {
    /// `albedo_scale.albedoScale`: multiplies the base colour. Can be above 1.
    pub albedo_scale: [f32; 3],
    /// `alpha_scale.alphaScale`: multiplies the opacity.
    pub alpha_scale: f32,
    /// `normal_scale.normalScale`: how strong the normal map is.
    pub normal_scale: f32,
    /// `emissive_scale.emissiveScale` with its largest part made 1: only the colour
    /// matters here, brightness is the preview's own.
    pub emissive_color: [f32; 3],
}

impl Default for MaterialLook {
    fn default() -> Self {
        MaterialLook {
            albedo_scale: [1.0; 3],
            alpha_scale: 1.0,
            normal_scale: 1.0,
            emissive_color: [1.0; 3],
        }
    }
}

impl MaterialLook {
    pub fn read(mtl: &Mtl) -> MaterialLook {
        let one = |setting, key| {
            numbers(mtl, setting, key)
                .and_then(|v| v.first().copied())
                .unwrap_or(1.0)
        };
        let three = |setting, key| match numbers(mtl, setting, key).as_deref() {
            Some([r, g, b, ..]) => [*r, *g, *b],
            Some([all]) => [*all; 3],
            _ => [1.0; 3],
        };
        let glow = three("emissive_scale", "emissiveScale");
        let max = glow.iter().copied().fold(1e-6, f32::max);
        MaterialLook {
            albedo_scale: three("albedo_scale", "albedoScale"),
            alpha_scale: one("alpha_scale", "alphaScale"),
            normal_scale: one("normal_scale", "normalScale"),
            emissive_color: glow.map(|v| v / max),
        }
    }
}

/// The number or list of numbers at `params.<setting>…<key>`, in TPF3's layout or
/// TPF2's flat one. None if any of them isn't a number or a fraction like `50/255`.
fn numbers(mtl: &Mtl, setting: &str, key: &str) -> Option<Vec<f32>> {
    let t = mtl.table().get_table("params")?.get_table(setting)?;
    let t = t
        .get_table("fragmentProperties")
        .and_then(|f| f.array().next())
        .and_then(|f| f.as_table())
        .unwrap_or(t);
    let v = crate::material::number_list(&mtl.file.src, t.get(key)?)?;
    Some(v.into_iter().map(|v| v as f32).collect())
}

/// Which switch a light part belongs to in the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LightKind {
    Head,
    Tail,
    Brake,
    Blink,
    Interior,
    Other,
}

impl LightKind {
    pub const ALL: [LightKind; 6] = [
        LightKind::Head,
        LightKind::Tail,
        LightKind::Brake,
        LightKind::Blink,
        LightKind::Interior,
        LightKind::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LightKind::Head => "Headlights",
            LightKind::Tail => "Tail lights",
            LightKind::Brake => "Brake lights",
            LightKind::Blink => "Blinkers",
            LightKind::Interior => "Interior",
            LightKind::Other => "Other lights",
        }
    }

    /// Guess from the node, mesh and material names and the events that switch it.
    /// TPF3 has no field for this; base-game and mod files name them consistently
    /// enough (`headlights`, `train_red_lights.mtl`, `brake_lights_on`, …).
    pub fn guess(words: &[&str]) -> LightKind {
        let text = words.join(" ").to_lowercase();
        let has = |ks: &[&str]| ks.iter().any(|k| text.contains(k));
        if has(&["blink", "indicator", "turn_signal"]) {
            LightKind::Blink
        } else if has(&["brake", "stop_light"]) {
            LightKind::Brake
        } else if has(&[
            "interior",
            "inner_light",
            "cabin",
            "salon",
            "ceiling",
            "int_light",
        ]) {
            LightKind::Interior
        } else if has(&["tail", "red_light", "rear", "marker"])
            // A headlight at the back shines when driving backwards.
            || (has(&["back_forward_parts", "back_backward_parts"]) && !has(&["headlight"]))
        {
            LightKind::Tail
        } else if has(&["head", "front", "fwd", "all_lights", "main_light", "beam"]) {
            LightKind::Head
        } else {
            LightKind::Other
        }
    }
}

/// One drawable piece: one sub-mesh of one node, already moved into place.
#[derive(Debug, Clone)]
pub struct Part {
    pub node_path: String,
    /// Index into [`Scene::nodes`] of the node that draws it.
    pub node: usize,
    pub mesh_path: String,
    pub submesh: usize,
    /// Index into [`Scene::materials`], or `None` if the node lists too few materials.
    pub material: Option<usize>,
    /// For a part with a light material: which light switch it belongs to.
    pub light: Option<LightKind>,
    /// Model-space triangle list.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Model-space tangent directions (empty if the mesh has none).
    pub tangents: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub lod: usize,
    pub lod_count: usize,
    pub parts: Vec<Part>,
    pub materials: Vec<SceneMaterial>,
    /// Decoded textures by file.
    pub textures: BTreeMap<PathBuf, Rgba>,
    /// Textures kept block-compressed for the GPU, by file (see [`build_for_gpu`]).
    pub gpu_textures: BTreeMap<PathBuf, Compressed>,
    /// Every file read, with its modification time, for live reload.
    pub watched: Vec<(PathBuf, Option<SystemTime>)>,
    pub bb_min: [f32; 3],
    pub bb_max: [f32; 3],
    pub triangles: usize,
    /// What every LOD of the model takes to draw. Empty for a whole train set.
    pub costs: Vec<crate::budget::LodCost>,
    pub problems: Vec<String>,
    /// Every node of the LOD, parents first (for animation).
    pub nodes: Vec<SceneNode>,
    /// Animations by event name (`open_doors_left`, `forever`…), each the nodes it moves.
    pub animations: BTreeMap<String, Vec<(usize, Track)>>,
    /// Helpers the Options panel can draw over the model.
    pub overlays: Overlays,
    /// `lightSourceList.lights` that cast light, for lighting the preview.
    pub lights: Vec<LightSource>,
    /// `labelList.labels`: text such as destination boards.
    pub labels: Vec<Label>,
}

/// Shape of a light source (`type`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightShape {
    /// A cone along the light's local +X.
    Spot,
    Point,
    /// `CYLINDRICAL` and `CHEAP_CYLINDRICAL`: out from a line along the light's local
    /// X, `length` long. The docs don't name the axis; a cone goes along X too.
    Tube,
    /// `PARALLEL`: drawn as a point with the same reach, which is close enough for
    /// judging brightness.
    Other,
}

/// One `lightSourceList` light, placed in model space at rest.
#[derive(Debug, Clone)]
pub struct LightSource {
    /// The node it follows (`meshId`), if found.
    pub node: Option<usize>,
    /// Rest placement (column-major). Spots shine along its +X column.
    pub transf: [f32; 16],
    pub shape: LightShape,
    pub kind: LightKind,
    pub color: [f32; 3],
    pub strength: f32,
    /// Reach in metres (`radius`, or `length` for cylinders).
    pub radius: f32,
    /// Of a tube, in metres.
    pub length: f32,
    /// Spot cone half-angles in degrees: full strength inside `angle_min`,
    /// fading to nothing at `angle_max`.
    pub angle_min: f32,
    pub angle_max: f32,
    /// Lights only interior materials (`mask` 32 without `invertMask`).
    pub interior_only: bool,
    pub back_face_lit: bool,
}

/// One `labelList` label.
#[derive(Debug, Clone, Default)]
pub struct Label {
    /// Its place in the model's `labelList.labels`, counted from 1. Labels that
    /// aren't drawn (type `NONE`) count too.
    pub number: usize,
    /// In a multiple unit: the car whose model has it ([`ConsistCar::label`]).
    pub car: Option<String>,
    pub node: Option<usize>,
    /// Lower-left corner; text runs along +X, up is +Y (column-major).
    pub transf: [f32; 16],
    pub size: [f32; 2],
    /// `LINE_NAME`, `NEXT_STOP`, `NAME`, …
    pub kind: String,
    pub color: [f32; 3],
    pub alpha: f32,
    pub emissive: bool,
    /// -1 left, 0 centre, 1 right.
    pub align: i8,
    /// -1 bottom, 0 centre, 1 top.
    pub valign: i8,
    /// `NONE`, `CUT` or `SCALE`.
    pub fitting: String,
    pub lines: u32,
    /// `NONE`, `NUMBER` or `CUSTOM`.
    pub filter: String,
    /// `params.expr` and `params.replace` of a `CUSTOM` filter.
    pub filter_expr: Option<String>,
    pub filter_replace: Option<String>,
}

/// A cargo bay locator: node placement, bbMin, bbMax, and whether it's `LEVEL`.
pub type CargoBay = ([f32; 16], [f32; 3], [f32; 3], bool);

/// Things from the `.mdl` that aren't meshes but can be drawn as guides, all in
/// model space (column-major 4×4 where a matrix is given).
#[derive(Debug, Clone, Default)]
pub struct Overlays {
    /// `boundingInfo` (bbMin, bbMax).
    pub bounding_box: Option<([f32; 3], [f32; 3])>,
    /// A `BOX` collider: its placement and half extents.
    pub collider: Option<([f32; 16], [f32; 3])>,
    /// A collider of another type, named so the user knows it's there.
    pub collider_other: Option<String>,
    /// `seatProvider.seats`: placement, and whether it's a crew seat.
    pub seats: Vec<([f32; 16], bool)>,
    /// `transportVehicle.entrances[].path`: the points passengers walk along.
    pub entrances: Vec<Vec<[f32; 3]>>,
    /// `lightSourceList.lights`: placement.
    pub light_sources: Vec<[f32; 16]>,
    /// `particleSystem.emitters`: where each emits from.
    pub particles: Vec<[f32; 3]>,
    /// `waterVehicle.waterLine`: hull outline at water level (x, y).
    pub waterline: Vec<[f32; 2]>,
    /// `<kind>Vehicle.config.axles`: node placement and wheel radius.
    pub axles: Vec<([f32; 16], f32)>,
    /// `<kind>Vehicle.config.wheels` (they roll and steer).
    pub wheels: Vec<([f32; 16], f32)>,
    /// `config.steeringParts` and `config.bogies`: parts that turn.
    pub bogies: Vec<[f32; 16]>,
    /// `config.fakeBogies` of this LOD: the point on the lane and the pivot.
    pub fake_bogies: Vec<([f32; 3], [f32; 3])>,
    /// `loadIndicator.configs.*.cargoBay`: node placement, bbMin, bbMax, and
    /// whether it's a `LEVEL` bay (bulk surface) rather than `DISCRETE`.
    pub cargo_bays: Vec<CargoBay>,
    /// `loadIndicator.slots`: where each cargo slot sits.
    pub cargo_slots: Vec<[f32; 16]>,
}

fn nums(t: Option<&crate::lua::Table>) -> Option<Vec<f64>> {
    t?.array().map(|n| n.as_number()).collect()
}

fn mat_of(t: Option<&crate::lua::Table>) -> Option<[f64; 16]> {
    nums(t)?.try_into().ok()
}

fn f32m(m: &[f64; 16]) -> [f32; 16] {
    m.map(|v| v as f32)
}

/// Read the overlay helpers from the `.mdl`, placing node-relative ones with the
/// nodes' rest positions.
fn read_overlays(mdl: &Mdl, nodes: &[SceneNode], lod: usize) -> Overlays {
    let t = mdl.table();
    let mut o = Overlays {
        bounding_box: mdl
            .bounding_box()
            .map(|(a, b)| (a.map(|v| v as f32), b.map(|v| v as f32))),
        ..Default::default()
    };
    let node_world = |name: Option<&str>| -> [f64; 16] {
        name.and_then(|n| {
            nodes
                .iter()
                .find(|x| x.path.rsplit('/').next() == Some(n))
                .map(|x| x.rest_world)
        })
        .unwrap_or(IDENTITY)
    };
    if let Some(c) = t.get_table("collider") {
        let kind = c.get_str("type").unwrap_or("");
        let half = nums(
            c.get_table("params")
                .and_then(|p| p.get_table("halfExtents")),
        )
        .filter(|v| v.len() == 3);
        match (kind, half) {
            ("BOX", Some(h)) => {
                let m = mat_of(c.get_table("transf")).unwrap_or(IDENTITY);
                o.collider = Some((f32m(&m), [h[0] as f32, h[1] as f32, h[2] as f32]));
            }
            ("", _) => {}
            (k, _) => o.collider_other = Some(k.to_string()),
        }
    }
    let Some(meta) = t.get_table("metadata") else {
        return o;
    };
    if let Some(seats) = meta
        .get_table("seatProvider")
        .and_then(|s| s.get_table("seats"))
    {
        for seat in seats.array().filter_map(|n| n.as_table()) {
            let local = mat_of(seat.get_table("transf")).unwrap_or(IDENTITY);
            let w = mat_mul(&node_world(seat.get_str("group")), &local);
            let crew = matches!(
                seat.get("crew").map(|n| &n.value),
                Some(crate::lua::Value::Bool(true))
            );
            o.seats.push((f32m(&w), crew));
        }
    }
    if let Some(ents) = meta
        .get_table("transportVehicle")
        .and_then(|s| s.get_table("entrances"))
    {
        for e in ents.array().filter_map(|n| n.as_table()) {
            let pts: Vec<[f32; 3]> = e
                .get_table("path")
                .map(|p| {
                    p.array()
                        .filter_map(|q| nums(q.as_table()))
                        .filter(|v| v.len() == 3)
                        .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32])
                        .collect()
                })
                .unwrap_or_default();
            if !pts.is_empty() {
                o.entrances.push(pts);
            }
        }
    }
    if let Some(ls) = meta.get_table("lightSourceList") {
        let list_mesh = ls.get_str("meshId");
        if let Some(lights) = ls.get_table("lights") {
            for l in lights.array().filter_map(|n| n.as_table()) {
                let local = mat_of(l.get_table("transf")).unwrap_or(IDENTITY);
                let w = mat_mul(&node_world(l.get_str("meshId").or(list_mesh)), &local);
                o.light_sources.push(f32m(&w));
            }
        }
    }
    if let Some(em) = meta
        .get_table("particleSystem")
        .and_then(|p| p.get_table("emitters"))
    {
        for e in em.array().filter_map(|n| n.as_table()) {
            let w = node_world(e.get_str("child"));
            let pos = e
                .get_table("position")
                .and_then(|p| nums(p.get_table("value")).or_else(|| nums(Some(p))))
                .filter(|v| v.len() == 3)
                .unwrap_or(vec![0.0; 3]);
            let p = [0, 1, 2].map(|r| {
                (w[r] * pos[0] + w[4 + r] * pos[1] + w[8 + r] * pos[2] + w[12 + r]) as f32
            });
            o.particles.push(p);
        }
    }
    for block in ["roadVehicle", "railVehicle", "airVehicle", "waterVehicle"] {
        let Some(cfg) = meta.get_table(block).and_then(|b| b.get_table("config")) else {
            continue;
        };
        let names = |k: &str| -> Vec<String> {
            cfg.get_table(k)
                .map(|t| {
                    t.array()
                        .filter_map(|n| n.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let radii = |k: &str| nums(cfg.get_table(k)).unwrap_or_default();
        let (ar, wr) = (radii("axleRadii"), radii("wheelRadii"));
        for (i, n) in names("axles").iter().enumerate() {
            let r = ar.get(i).copied().unwrap_or(0.5) as f32;
            o.axles.push((f32m(&node_world(Some(n))), r));
        }
        for (i, n) in names("wheels").iter().enumerate() {
            let r = wr.get(i).copied().unwrap_or(0.5) as f32;
            o.wheels.push((f32m(&node_world(Some(n))), r));
        }
        for n in names("steeringParts").iter().chain(names("bogies").iter()) {
            o.bogies.push(f32m(&node_world(Some(n))));
        }
        if let Some(list) = cfg
            .get_table("fakeBogies")
            .and_then(|f| f.array().nth(lod))
            .and_then(|n| n.as_table())
        {
            for b in list.array().filter_map(|n| n.as_table()) {
                let pos = b.get_number("position").unwrap_or(0.0) as f32;
                let off = b.get_number("offset").unwrap_or(0.0) as f32;
                o.fake_bogies.push(([pos, 0.0, 0.0], [pos + off, 0.0, 0.0]));
            }
        }
    }
    if let Some(li) = meta.get_table("loadIndicator") {
        if let Some(cfgs) = li.get_table("configs") {
            for (_, c) in cfgs.named() {
                let Some(bay) = c.as_table().and_then(|c| c.get_table("cargoBay")) else {
                    continue;
                };
                let v3 = |k: &str| {
                    nums(bay.get_table(k))
                        .filter(|v| v.len() == 3)
                        .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32])
                };
                if let (Some(lo), Some(hi)) = (v3("bbMin"), v3("bbMax")) {
                    let w = node_world(bay.get_str("childId"));
                    o.cargo_bays
                        .push((f32m(&w), lo, hi, bay.get_str("type") == Some("LEVEL")));
                }
            }
        }
        if let Some(slots) = li.get_table("slots") {
            for sl in slots.array().filter_map(|n| n.as_table()) {
                let local = mat_of(sl.get_table("transf")).unwrap_or(IDENTITY);
                o.cargo_slots
                    .push(f32m(&mat_mul(&node_world(sl.get_str("group")), &local)));
            }
        }
    }
    if let Some(wl) = meta
        .get_table("waterVehicle")
        .and_then(|w| w.get_table("waterLine"))
    {
        let flat: Vec<f64> = wl.array().filter_map(|n| n.as_number()).collect();
        if !flat.is_empty() {
            o.waterline = flat
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| [c[0] as f32, c[1] as f32])
                .collect();
        } else {
            o.waterline = wl
                .array()
                .filter_map(|n| nums(n.as_table()))
                .filter(|v| v.len() >= 2)
                .map(|v| [v[0] as f32, v[1] as f32])
                .collect();
        }
    }
    o
}

fn node_index(nodes: &[SceneNode], name: Option<&str>) -> Option<usize> {
    let n = name.filter(|n| !n.is_empty())?;
    nodes
        .iter()
        .position(|x| x.path.rsplit('/').next() == Some(n))
}

fn rgb(t: Option<&crate::lua::Table>, or: [f32; 3]) -> [f32; 3] {
    nums(t)
        .filter(|v| v.len() >= 3)
        .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32])
        .unwrap_or(or)
}

/// The light sources and labels, placed with the nodes' rest positions.
fn read_lights_labels(mdl: &Mdl, nodes: &[SceneNode]) -> (Vec<LightSource>, Vec<Label>) {
    let mut lights = Vec::new();
    let mut labels = Vec::new();
    let Some(meta) = mdl.table().get_table("metadata") else {
        return (lights, labels);
    };
    let place = |node: Option<usize>, t: Option<&crate::lua::Table>| -> [f32; 16] {
        let local = mat_of(t).unwrap_or(IDENTITY);
        let w = node.map_or(IDENTITY, |i| nodes[i].rest_world);
        f32m(&mat_mul(&w, &local))
    };
    let is_true = |t: &crate::lua::Table, k: &str| {
        matches!(
            t.get(k).map(|n| &n.value),
            Some(crate::lua::Value::Bool(true))
        )
    };
    if let Some(ls) = meta.get_table("lightSourceList") {
        let list_mesh = ls.get_str("meshId");
        for l in ls
            .get_table("lights")
            .into_iter()
            .flat_map(|t| t.array())
            .filter_map(|n| n.as_table())
        {
            if l.get_str("mode").is_some_and(|m| m != "LIGHT") {
                continue;
            }
            let mesh = l.get_str("meshId").filter(|s| !s.is_empty()).or(list_mesh);
            let node = node_index(nodes, mesh);
            let transf = place(node, l.get_table("transf"));
            let shape = match l.get_str("type").unwrap_or("POINT") {
                "SPOT" => LightShape::Spot,
                "POINT" => LightShape::Point,
                "CYLINDRICAL" | "CHEAP_CYLINDRICAL" => LightShape::Tube,
                _ => LightShape::Other,
            };
            let color = rgb(l.get_table("color"), [1.0; 3]);
            let mask = l.get_number("mask").unwrap_or(0.0) as i64;
            let interior_only = !is_true(l, "invertMask") && mask & 32 != 0 && mask & 2 == 0;
            let id = l.get_str("lightId").unwrap_or("");
            let mut kind = LightKind::guess(&[id, mesh.unwrap_or("")]);
            if interior_only {
                kind = LightKind::Interior;
            } else if kind == LightKind::Other {
                let reddish = color[0] > 0.5 && color[1] < color[0] * 0.6;
                kind = if reddish {
                    LightKind::Tail
                } else if shape == LightShape::Spot {
                    // A white spot on a vehicle is nearly always a headlight.
                    LightKind::Head
                } else {
                    LightKind::Other
                };
            }
            let radius = l
                .get_number("radius")
                .or_else(|| l.get_number("length"))
                .unwrap_or(if shape == LightShape::Spot { 25.0 } else { 5.0 })
                as f32;
            let amax = l.get_number("angleMax").unwrap_or(45.0) as f32;
            lights.push(LightSource {
                node,
                transf,
                shape,
                kind,
                color,
                strength: l.get_number("strength").unwrap_or(1.0) as f32,
                radius: radius.max(0.1),
                length: l.get_number("length").unwrap_or(0.0) as f32,
                angle_min: (l.get_number("angleMin").unwrap_or(0.0) as f32).min(amax),
                angle_max: amax.clamp(1.0, 89.0),
                interior_only,
                back_face_lit: is_true(l, "backFaceLit"),
            });
        }
    }
    if let Some(ll) = meta.get_table("labelList") {
        for (i, l) in ll
            .get_table("labels")
            .into_iter()
            .flat_map(|t| t.array())
            .enumerate()
            .filter_map(|(i, n)| Some((i, n.as_table()?)))
        {
            let kind = l.get_str("type").unwrap_or("NONE").to_string();
            let size = nums(l.get_table("size")).unwrap_or_default();
            if kind == "NONE" || size.len() < 2 || size[0] <= 0.0 || size[1] <= 0.0 {
                continue;
            }
            let node = node_index(nodes, l.get_str("childId"));
            let three = |k: &str, a: &str, b: &str| match l.get_str(k) {
                Some(s) if s == a => -1,
                Some(s) if s == b => 1,
                _ => 0,
            };
            labels.push(Label {
                number: i + 1,
                car: None,
                node,
                transf: place(node, l.get_table("transf")),
                size: [size[0] as f32, size[1] as f32],
                kind,
                color: rgb(l.get_table("color"), [1.0; 3]),
                alpha: l.get_number("alpha").unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                emissive: l.get_str("renderMode") == Some("EMISSIVE"),
                align: three("alignment", "LEFT", "RIGHT"),
                valign: three("verticalAlignment", "BOTTOM", "TOP"),
                fitting: l.get_str("fitting").unwrap_or("NONE").to_string(),
                lines: l.get_number("nLines").unwrap_or(1.0).max(1.0) as u32,
                filter: l.get_str("filter").unwrap_or("NONE").to_string(),
                filter_expr: l
                    .get_table("params")
                    .and_then(|p| p.get_str("expr"))
                    .map(str::to_string),
                filter_replace: l
                    .get_table("params")
                    .and_then(|p| p.get_str("replace"))
                    .map(str::to_string),
            });
        }
    }
    (lights, labels)
}

#[derive(Debug, Clone)]
pub struct SceneNode {
    pub path: String,
    pub parent: Option<usize>,
    pub local: [f64; 16],
    /// Where the node sits when nothing plays.
    pub rest_world: [f64; 16],
}

impl Scene {
    /// Length of an animation in milliseconds (its longest track).
    pub fn animation_length(&self, event: &str) -> f64 {
        self.animations.get(event).map_or(0.0, |t| {
            t.iter().map(|(_, t)| t.duration()).fold(0.0, f64::max)
        })
    }

    /// For each part, the matrix that moves it from its rest place to where
    /// `event` has it at `t` milliseconds. `None` when nothing moves.
    pub fn pose(&self, event: &str, t: f64) -> Option<Vec<[f32; 16]>> {
        let nodes = self.node_pose(event, t)?;
        Some(self.parts.iter().map(|p| nodes[p.node]).collect())
    }

    /// Like [`Scene::pose`], but for each node.
    pub fn node_pose(&self, event: &str, t: f64) -> Option<Vec<[f32; 16]>> {
        let tracks = self.animations.get(event)?;
        let mut world: Vec<[f64; 16]> = Vec::with_capacity(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            let mut local = n.local;
            for (_, tr) in tracks.iter().filter(|(ni, _)| *ni == i) {
                local = mat_mul(&local, &tr.sample(t));
            }
            let w = match n.parent {
                Some(p) => mat_mul(&world[p], &local),
                None => local,
            };
            world.push(w);
        }
        Some(
            self.nodes
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let m = match invert(&n.rest_world) {
                        Some(inv) => mat_mul(&world[i], &inv),
                        None => IDENTITY,
                    };
                    m.map(|v| v as f32)
                })
                .collect(),
        )
    }
}

/// Inverse of a 4×4 matrix, `None` if it has none (e.g. scaled to zero).
pub fn invert(m: &[f64; 16]) -> Option<[f64; 16]> {
    let mut a = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            a[r][c] = m[c * 4 + r];
        }
        a[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let piv = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        let d = a[col][col];
        a[col].iter_mut().for_each(|v| *v /= d);
        for r in 0..4 {
            if r != col {
                let f = a[r][col];
                let row = a[col];
                a[r].iter_mut().zip(row).for_each(|(v, p)| *v -= f * p);
            }
        }
    }
    let mut o = [0.0; 16];
    for r in 0..4 {
        for c in 0..4 {
            o[c * 4 + r] = a[r][4 + c];
        }
    }
    Some(o)
}

pub fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Find `written` (a path inside the file `from_file`) on disk, the way the
/// preview does.
pub fn find_ref(
    ws: &Workspace,
    from_file: &Path,
    from_at: Option<&Resolved>,
    written: &str,
) -> Result<PathBuf, String> {
    find(ws, from_file, from_at, written)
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
        Some(at) => {
            let resolved = rp.resolve(&at.content_path, &at.scope);
            match ws.locate(&resolved) {
                Location::Found(p) => Ok(p),
                Location::Missing(p) => {
                    if crate::validate::swap_texture_ext(&p).is_some_and(|a| a.is_file()) {
                        Ok(p)
                    } else if let Some((p, _)) =
                        ws.locate_loosely(&resolved, (!rp.absolute).then_some(rp.path.as_str()))
                    {
                        Ok(p)
                    } else {
                        Err(format!(
                            "\"{written}\" not found (looked for {})",
                            p.display()
                        ))
                    }
                }
                Location::Unknown(why) => Err(format!("\"{written}\" can't be looked up: {why}")),
            }
        }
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
    ws.resolve_file(file)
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
    build_for_gpu(ws, model, mdl, lod, GpuFormats::default())
}

/// Like [`build`], but DDS textures in a format `gpu` takes stay block-compressed
/// (in [`Scene::gpu_textures`]) instead of being decoded.
pub fn build_for_gpu(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    lod: usize,
    gpu: GpuFormats,
) -> Scene {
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
    sc.costs = crate::budget::costs(mdl, &mut Default::default(), |p| {
        find(ws, &model.file, at, p).ok()
    });
    load_nodes(ws, model, mdl, lod, &mut sc);
    sc.overlays = read_overlays(mdl, &sc.nodes, lod);
    (sc.lights, sc.labels) = read_lights_labels(mdl, &sc.nodes);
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
                light: None,
                node_path: node.node_path.clone(),
                node: node.node,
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
                tangents: sub
                    .tangents
                    .iter()
                    .map(|n| {
                        let v = transform(w, *n, 0.0);
                        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
                        [v[0] / l, v[1] / l, v[2] / l]
                    })
                    .collect(),
            });
        }
    }
    for f in meshes.keys() {
        let blob = PathBuf::from(msh::blob_path(&f.to_string_lossy()));
        sc.watched.push((f.clone(), mtime(f)));
        sc.watched.push((blob.clone(), mtime(&blob)));
    }

    // Textures: each file once, all at the same time.
    let mut wanted: Vec<PathBuf> = Vec::new();
    for m in &sc.materials {
        if let Some(f) = &m.file {
            sc.watched.push((f.clone(), mtime(f)));
        }
        for t in [&m.mga, &m.albedo, &m.normal].into_iter().flatten() {
            if !wanted.contains(t) {
                wanted.push(t.clone());
            }
        }
    }
    let loaded: BTreeMap<PathBuf, Result<PathBuf, String>> = wanted
        .iter()
        .cloned()
        .zip(texture::load_many(&wanted, gpu))
        .map(|(want, r)| {
            let r = r.map(|(tex, actual)| {
                if !sc.textures.contains_key(&actual) && !sc.gpu_textures.contains_key(&actual) {
                    sc.watched.push((actual.clone(), mtime(&actual)));
                    match tex {
                        GpuTexture::Pixels(img) => {
                            sc.textures.insert(actual.clone(), img);
                        }
                        GpuTexture::Blocks(c) => {
                            sc.gpu_textures.insert(actual.clone(), c);
                        }
                    }
                }
                actual
            });
            (want, r)
        })
        .collect();
    for m in &mut sc.materials {
        if let Some(want) = m.mga.take() {
            match &loaded[&want] {
                Ok(actual) => m.mga = Some(actual.clone()),
                Err(e) => sc
                    .problems
                    .push(format!("material \"{}\" metal/gloss/AO: {e}", m.path)),
            }
        }
        if let Some(want) = m.normal.take() {
            match &loaded[&want] {
                Ok(actual) => m.normal = Some(actual.clone()),
                Err(e) => sc
                    .problems
                    .push(format!("material \"{}\" normal map: {e}", m.path)),
            }
        }
        if let Some(want) = m.albedo.take() {
            match &loaded[&want] {
                Ok(actual) => m.albedo = Some(actual.clone()),
                Err(e) => {
                    sc.problems
                        .push(format!("material \"{}\" base colour: {e}", m.path));
                    sc.watched.push((want.clone(), mtime(&want)));
                }
            }
        }
    }

    // A texture needs texture coordinates to be placed on the mesh.
    let mut no_uvs: Vec<&str> = sc
        .parts
        .iter()
        .filter(|p| {
            p.uvs.is_empty() && p.material.is_some_and(|i| sc.materials[i].albedo.is_some())
        })
        .map(|p| p.mesh_path.as_str())
        .collect();
    no_uvs.sort();
    no_uvs.dedup();
    let no_uvs: Vec<String> = no_uvs.into_iter().map(str::to_string).collect();
    for m in no_uvs {
        sc.problems.push(format!(
            "mesh \"{m}\" has no texture coordinates (vertexAttr.uv0), so its textures can't be placed and it's drawn in one flat colour"
        ));
    }

    // Lights: name each light part's switch from its names and events.
    let node_events: Vec<Vec<String>> = {
        let infos = mdl.nodes(lod);
        let mut v: Vec<Vec<String>> = Vec::with_capacity(infos.len());
        for n in &infos {
            let mut e: Vec<String> = n.parent.map(|p| v[p].clone()).unwrap_or_default();
            e.extend(n.animations.iter().map(|(k, _)| k.clone()));
            v.push(e);
        }
        v
    };
    for p in &mut sc.parts {
        let Some(m) = p.material.map(|i| &sc.materials[i]) else {
            continue;
        };
        if !m.emissive {
            continue;
        }
        let mut words: Vec<&str> = vec![&p.node_path, &p.mesh_path, &m.path];
        if let Some(ev) = node_events.get(p.node) {
            words.extend(ev.iter().map(String::as_str));
        }
        p.light = Some(LightKind::guess(&words));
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

/// One car of a multiple unit, for [`build_consist`].
#[derive(Debug, Clone)]
pub struct ConsistCar {
    /// Shown in problems, e.g. `2: ice1_coach.mdl`.
    pub label: String,
    pub model: ModelLocation,
    pub mdl: Mdl,
    /// `false`: turned round.
    pub forward: bool,
}

/// A whole train: every car's scene, placed one behind the other (front car
/// first, facing +x, cars touching at the ends of their geometry, the whole
/// train centred on the origin), as one scene.
/// Animations of the same name play on every car at once.
pub fn build_consist(ws: &Workspace, cars: &[ConsistCar], lod: usize, gpu: GpuFormats) -> Scene {
    let built: Vec<Scene> = std::thread::scope(|s| {
        let handles: Vec<_> = cars
            .iter()
            .map(|c| {
                s.spawn(move || {
                    let l = lod.min(c.mdl.lods().len().saturating_sub(1));
                    build_for_gpu(ws, &c.model, &c.mdl, l, gpu)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let lengths: Vec<Option<(f64, f64)>> = built
        .iter()
        .map(|sc| {
            (!sc.parts.is_empty() && sc.bb_min[0] < sc.bb_max[0])
                .then(|| (sc.bb_min[0] as f64, sc.bb_max[0] as f64))
        })
        .collect();
    let forward: Vec<bool> = cars.iter().map(|c| c.forward).collect();
    let mut offsets = crate::mu::layout(&lengths, &forward, 0.0, 10.0);
    // Centre the train on the origin, where the ground grid is.
    let back = lengths
        .iter()
        .zip(&forward)
        .zip(&offsets)
        .map(|((l, f), o)| {
            let (min_x, max_x) = l.unwrap_or((-5.0, 5.0));
            o + if *f { min_x } else { -max_x }
        })
        .fold(0.0f64, f64::min);
    offsets.iter_mut().for_each(|o| *o -= back / 2.0);
    let placements: Vec<[f64; 16]> = offsets
        .iter()
        .zip(&forward)
        .map(|(o, f)| crate::mu::placement(*o, *f))
        .collect();
    merge_scenes(cars, &placements, built, lod)
}

fn merge_scenes(
    cars: &[ConsistCar],
    placements: &[[f64; 16]],
    built: Vec<Scene>,
    lod: usize,
) -> Scene {
    let mut out = Scene {
        lod,
        ..Default::default()
    };
    for ((car, sc), p) in cars.iter().zip(built).zip(placements) {
        let pf = f32m(p);
        let node0 = out.nodes.len();
        let mat0 = out.materials.len();
        out.lod_count = out.lod_count.max(sc.lod_count);
        out.problems.extend(
            sc.problems
                .into_iter()
                .map(|e| format!("car {}: {e}", car.label)),
        );
        out.watched.extend(sc.watched);
        out.textures.extend(sc.textures);
        out.gpu_textures.extend(sc.gpu_textures);
        out.materials.extend(sc.materials);
        for n in sc.nodes {
            out.nodes.push(SceneNode {
                path: n.path,
                parent: n.parent.map(|i| i + node0),
                local: if n.parent.is_none() {
                    mat_mul(p, &n.local)
                } else {
                    n.local
                },
                rest_world: mat_mul(p, &n.rest_world),
            });
        }
        for part in sc.parts {
            out.parts.push(Part {
                node: part.node + node0,
                material: part.material.map(|m| m + mat0),
                positions: part
                    .positions
                    .iter()
                    .map(|v| transform(p, *v, 1.0))
                    .collect(),
                normals: part.normals.iter().map(|v| transform(p, *v, 0.0)).collect(),
                tangents: part
                    .tangents
                    .iter()
                    .map(|v| transform(p, *v, 0.0))
                    .collect(),
                ..part
            });
        }
        for (event, tracks) in sc.animations {
            out.animations
                .entry(event)
                .or_default()
                .extend(tracks.into_iter().map(|(n, t)| (n + node0, t)));
        }
        let place_m = |m: [f32; 16]| -> [f32; 16] { mul32(&pf, &m) };
        let place_v = |v: [f32; 3]| -> [f32; 3] { transform(p, v, 1.0) };
        for l in sc.lights {
            out.lights.push(LightSource {
                node: l.node.map(|n| n + node0),
                transf: place_m(l.transf),
                ..l
            });
        }
        for l in sc.labels {
            out.labels.push(Label {
                car: Some(car.label.clone()),
                node: l.node.map(|n| n + node0),
                transf: place_m(l.transf),
                ..l
            });
        }
        let o = sc.overlays;
        if let Some((m, h)) = o.collider {
            out.overlays.collider.get_or_insert((place_m(m), h));
        }
        if out.overlays.collider_other.is_none() {
            out.overlays.collider_other = o.collider_other;
        }
        out.overlays
            .seats
            .extend(o.seats.into_iter().map(|(m, crew)| (place_m(m), crew)));
        out.overlays.entrances.extend(
            o.entrances
                .into_iter()
                .map(|path| path.into_iter().map(place_v).collect()),
        );
        out.overlays
            .light_sources
            .extend(o.light_sources.into_iter().map(place_m));
        out.overlays
            .particles
            .extend(o.particles.into_iter().map(place_v));
    }
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in out.parts.iter().flat_map(|p| &p.positions) {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    if lo[0] > hi[0] {
        (lo, hi) = ([-1.0; 3], [1.0; 3]);
    }
    out.bb_min = lo;
    out.bb_max = hi;
    out.overlays.bounding_box = Some((lo, hi));
    out.triangles = out.parts.iter().map(|p| p.positions.len() / 3).sum();
    out
}

fn mul32(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut o = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

/// The node tree and every animation on it, with `.ani` files read.
fn load_nodes(ws: &Workspace, model: &ModelLocation, mdl: &Mdl, lod: usize, sc: &mut Scene) {
    let at = model.at.as_ref();
    let mut files: BTreeMap<PathBuf, Result<anim::MatrixKeys, String>> = BTreeMap::new();
    for (i, n) in mdl.nodes(lod).into_iter().enumerate() {
        let rest_world = match n.parent {
            Some(p) => mat_mul(&sc.nodes[p].rest_world, &n.local),
            None => n.local,
        };
        for (event, src) in &n.animations {
            let keys = match src {
                AnimSource::File { id, .. } => match find(ws, &model.file, at, id) {
                    Ok(f) => {
                        let r = files
                            .entry(f.clone())
                            .or_insert_with(|| {
                                std::fs::read_to_string(&f)
                                    .map_err(|e| format!("can't read {}: {e}", f.display()))
                                    .and_then(|t| anim::parse_ani(&t))
                            })
                            .clone();
                        match r {
                            Ok(k) => Some(k),
                            Err(e) => {
                                sc.problems.push(format!(
                                    "node \"{}\" animation \"{event}\": {e}",
                                    n.node_path
                                ));
                                continue;
                            }
                        }
                    }
                    Err(e) => {
                        sc.problems.push(format!(
                            "node \"{}\" animation \"{event}\" {e}",
                            n.node_path
                        ));
                        continue;
                    }
                },
                AnimSource::Unknown(kind) => {
                    sc.problems.push(format!(
                        "node \"{}\" animation \"{event}\": type \"{kind}\" can't be previewed",
                        n.node_path
                    ));
                    continue;
                }
                _ => None,
            };
            if let Some(t) = Track::new(src, keys) {
                sc.animations.entry(event.clone()).or_default().push((i, t));
            }
        }
        sc.nodes.push(SceneNode {
            path: n.node_path,
            parent: n.parent,
            local: n.local,
            rest_world,
        });
    }
    for f in files.keys() {
        sc.watched.push((f.clone(), mtime(f)));
    }
}

pub(crate) fn load_material(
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
        cutout: false,
        albedo: None,
        emissive: false,
        interior: false,
        mga: None,
        cblend: None,
        normal: None,
        gloss_in_alpha: false,
        look: MaterialLook::default(),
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
    // `alpha_test.cutout = true`, or a colour map with on/off alpha.
    let cutout_flag = mtl
        .table()
        .get_table("params")
        .and_then(|p| p.get_table("alpha_test"))
        .and_then(|a| a.get_table("fragmentProperties"))
        .and_then(|f| f.array().next())
        .and_then(|f| f.as_table())
        .and_then(|f| f.get("cutout"))
        .is_some_and(|c| matches!(c.value, crate::lua::Value::Bool(true)));
    let textures_ = mtl.textures();
    m.cutout =
        !m.transparent && (cutout_flag || textures_.iter().any(|t| t.map == "map_color_alpha"));
    let textures = textures_;
    let params = mtl.table().get_table("params");
    let first_props = |param: &str| {
        params
            .and_then(|p| p.get_table(param))
            .and_then(|a| {
                a.get_table("fragmentProperties")
                    .or_else(|| a.get_table("vertexProperties"))
            })
            .and_then(|f| f.array().next())
            .and_then(|f| f.as_table())
    };
    m.emissive = m.kind.as_deref().is_some_and(|k| k.contains("EMISSIVE"));
    m.look = MaterialLook::read(&mtl);
    m.interior = first_props("light_receiver")
        .and_then(|t| t.get_number("lightMask"))
        .is_some_and(|v| (v as i64) & 32 != 0);
    let wanted: &[&str] = if m.emissive {
        &["map_emissive"]
    } else {
        ALBEDO_MAPS
    };
    let t = wanted
        .iter()
        .find_map(|name| textures.iter().find(|t| t.map == *name))
        .or_else(|| {
            // Any other colour-looking slot, e.g. `map_color` or a renamed albedo.
            textures.iter().find(|t| {
                ["map_albedo", "map_color", "map_diffuse"]
                    .iter()
                    .any(|p| t.map.starts_with(p))
            })
        });
    let Some(t) = t else {
        if !m.emissive {
            let maps: Vec<&str> = textures.iter().map(|t| t.map.as_str()).collect();
            problems.push(if maps.is_empty() {
                format!("material \"{written}\" has no textures at all, so it's drawn plain grey")
            } else {
                format!(
                    "material \"{written}\" has no base colour texture the preview knows (it has: {}), so it's drawn plain grey",
                    maps.join(", ")
                )
            });
        }
        return m;
    };
    let mtl_at = located(ws, &file);
    match find(ws, &file, mtl_at.as_ref(), &t.path) {
        Ok(p) => m.albedo = Some(p),
        Err(e) => problems.push(format!("material \"{written}\" base colour {e}")),
    }
    if let Some(t) = textures.iter().find(|t| t.map == "map_metal_gloss_ao") {
        match find(ws, &file, mtl_at.as_ref(), &t.path) {
            Ok(p) => m.mga = Some(p),
            Err(e) => problems.push(format!("material \"{written}\" metal/gloss/AO {e}")),
        }
    }
    m.gloss_in_alpha = m.mga.is_none() && t.map == "map_albedo_gloss";
    // A light is drawn unshaded, so its normal map would do nothing.
    if let Some(t) = textures
        .iter()
        .find(|t| t.map == "map_normal")
        .filter(|_| !m.emissive)
    {
        match find(ws, &file, mtl_at.as_ref(), &t.path) {
            Ok(p) => m.normal = Some(p),
            Err(e) => problems.push(format!("material \"{written}\" normal map {e}")),
        }
    }
    if let Some(t) = ["map_cblend_dirt_rust", "map_cblend"]
        .iter()
        .find_map(|name| textures.iter().find(|t| t.map == *name))
    {
        match find(ws, &file, mtl_at.as_ref(), &t.path) {
            Ok(p) => m.cblend = Some(p),
            Err(e) => problems.push(format!("material \"{written}\" recolour mask {e}")),
        }
    }
    m
}

#[cfg(test)]
mod light_tests {
    use super::LightKind;

    #[test]
    fn guesses_light_switches_from_names() {
        let g = LightKind::guess;
        assert_eq!(
            g(&["led_headlights_2", "back_backward_parts_on"]),
            LightKind::Head
        );
        assert_eq!(g(&["lamp", "back_backward_parts_on"]), LightKind::Tail);
        assert_eq!(
            g(&[
                "root/headlights",
                "msh/hl.msh",
                "::/vehicle/train/emissive/train_all_lights.mtl"
            ]),
            LightKind::Head
        );
        assert_eq!(
            g(&[
                "root/l2",
                "msh/x.msh",
                "::/vehicle/train/emissive/train_red_lights.mtl"
            ]),
            LightKind::Tail
        );
        assert_eq!(
            g(&["root/bl", "msh/x.msh", "m.mtl", "brake_lights_on"]),
            LightKind::Brake
        );
        assert_eq!(g(&["root/blinklights_lft", "", ""]), LightKind::Blink);
        assert_eq!(g(&["root/interior_lamps", "", ""]), LightKind::Interior);
        assert_eq!(
            g(&["root/x", "", "", "back_forward_parts_on"]),
            LightKind::Tail
        );
    }
}

#[cfg(test)]
mod light_label_tests {
    use super::*;

    #[test]
    fn reads_light_sources_and_labels() {
        let src = r#"function data() return {
            lods = { { node = { name = "RootNode", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 },
                children = { { name = "headlights_fw", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 5,0,1,1 } } } },
                visibleFrom = 0, visibleTo = 100 } },
            metadata = {
                lightSourceList = { lights = {
                    { meshId = "headlights_fw", transf = { 0.966,0,-0.258,0, 0,1,0,0, 0.258,0,0.966,0, 0,0,0,1 },
                      mask = 0, invertMask = true, mode = "LIGHT", color = { 0.9, 0.85, 0.65 },
                      strength = 3, type = "SPOT", angleMax = 35, angleMin = 5 },
                    { meshId = "", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -5,0,1,1 },
                      mode = "LIGHT", color = { 1, 0.1, 0.05 }, strength = 1, type = "POINT", radius = 3 },
                    { meshId = "", mode = "DISCARD", type = "POINT" },
                    { mask = 32, invertMask = false, mode = "LIGHT", type = "POINT", radius = 2 },
                } },
                labelList = { labels = {
                    { type = "NONE", size = { 1, 1 } },
                    { childId = "RootNode", type = "LINE_NAME", size = { 0.7, 0.17 },
                      transf = { 0,1,0,0, 0,0,1,0, 1,0,0,0, 4.31,-0.85,2.79,1 },
                      color = { 0, 0, 0, 1 }, renderMode = "EMISSIVE", alignment = "LEFT", fitting = "SCALE",
                      filter = "CUSTOM", params = { expr = "^(\\d+).*", replace = "\\1" } },
                } },
            },
        } end"#;
        let mdl = Mdl::parse(src).unwrap();
        let mut sc = Scene::default();
        let infos = mdl.nodes(0);
        assert!(!infos.is_empty());
        // Nodes as load_nodes would give them, enough for placing.
        for n in &infos {
            let local = n.local;
            let rest_world = match n.parent {
                Some(p) => mat_mul(&sc.nodes[p].rest_world, &local),
                None => local,
            };
            sc.nodes.push(SceneNode {
                path: n.node_path.clone(),
                parent: n.parent,
                local,
                rest_world,
            });
        }
        let (lights, labels) = read_lights_labels(&mdl, &sc.nodes);
        assert_eq!(lights.len(), 3, "the DISCARD one is left out");
        let head = &lights[0];
        assert_eq!(head.kind, LightKind::Head);
        assert_eq!(head.shape, LightShape::Spot);
        assert!((head.transf[12] - 5.0).abs() < 1e-4, "follows its node");
        assert!(head.transf[2] < 0.0, "points a little down");
        assert_eq!(lights[1].kind, LightKind::Tail, "red point light");
        assert_eq!(lights[2].kind, LightKind::Interior);
        assert!(lights[2].interior_only);
        assert_eq!(labels.len(), 1);
        let l = &labels[0];
        assert_eq!(l.number, 2, "the NONE one before it counts");
        assert_eq!(l.kind, "LINE_NAME");
        assert!(l.emissive);
        assert_eq!(l.align, -1);
        assert_eq!(l.size, [0.7, 0.17]);
        assert_eq!(l.filter, "CUSTOM");
        assert_eq!(l.filter_expr.as_deref(), Some("^(\\d+).*"));
        assert_eq!(l.filter_replace.as_deref(), Some("\\1"));
    }
}
