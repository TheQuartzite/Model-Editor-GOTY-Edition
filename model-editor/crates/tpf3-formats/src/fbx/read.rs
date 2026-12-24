//! Reading an `.fbx` file into plain nodes, meshes, materials and animations,
//! in metres with Z up. Nothing here knows about TPF3 yet.
//!
//! The parsing is done by [ufbx](https://github.com/ufbx/ufbx).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::anim::MatrixKeys;
use crate::mdl::IDENTITY;

pub type M4 = [f64; 16];

/// What an `.fbx` file holds.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub file: PathBuf,
    /// Parents come before their children.
    pub nodes: Vec<Node>,
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    /// Names of the animations (Blender's NLA strips), as written.
    pub clips: Vec<String>,
    /// What was left behind, in plain words.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Node {
    /// As written in the file, tags and comments included.
    pub name: String,
    pub parent: Option<usize>,
    pub local: M4,
    pub mesh: Option<usize>,
    /// The material of each material slot of the mesh, by index.
    pub materials: Vec<Option<usize>>,
    pub light: Option<Light>,
    /// A bone, a camera or another helper that is never worth a node of its own.
    pub helper: bool,
    /// Its placement over time, for each clip that moves it.
    pub moves: Vec<(usize, MatrixKeys)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightKind {
    Point,
    Spot,
    Parallel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub kind: LightKind,
    pub color: [f64; 3],
    pub strength: f64,
    /// Full angles of the cone, in degrees.
    pub inner: f64,
    pub outer: f64,
    /// Which way it shines, in its node's space.
    pub direction: [f64; 3],
}

/// A triangulated mesh. Each corner has an index into every list that isn't empty.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    /// The mesh's own name, which Blender keeps apart from the object's.
    pub name: String,
    pub positions: Vec<[f64; 3]>,
    pub normals: Vec<[f64; 3]>,
    /// v runs down the image, as in TPF3.
    pub uvs: Vec<[f64; 2]>,
    pub uvs1: Vec<[f64; 2]>,
    pub parts: Vec<Part>,
}

/// The triangles with one material: three corners each.
#[derive(Debug, Clone, Default)]
pub struct Part {
    pub slot: usize,
    /// Position, normal, first UV and second UV.
    pub corners: Vec<[u32; 4]>,
}

#[derive(Debug, Clone, Default)]
pub struct Material {
    pub name: String,
    pub colour: [f64; 3],
    pub alpha: f64,
    pub metal: f64,
    pub rough: f64,
    pub colour_map: Option<Texture>,
    pub alpha_map: Option<Texture>,
    pub normal_map: Option<Texture>,
    pub metal_map: Option<Texture>,
    pub rough_map: Option<Texture>,
}

/// A picture that a material uses: a file, or one packed inside the `.fbx`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Texture {
    /// File name without its folder.
    pub name: String,
    /// Where the file may be, best guess first.
    pub places: Vec<PathBuf>,
    pub packed: Option<Arc<Vec<u8>>>,
}

fn matrix(m: &ufbx::Matrix) -> M4 {
    [
        m.m00, m.m10, m.m20, 0.0, m.m01, m.m11, m.m21, 0.0, m.m02, m.m12, m.m22, 0.0, m.m03, m.m13,
        m.m23, 1.0,
    ]
}

/// Read `file`.
pub fn read(file: &Path) -> Result<Scene, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("can't read {}: {e}", file.display()))?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let load = |space| {
        ufbx::load_memory(
            &bytes,
            ufbx::LoadOpts {
                file_format: ufbx::FileFormat::Fbx,
                use_blender_pbr_material: true,
                generate_missing_normals: true,
                normalize_normals: true,
                geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
                inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
                space_conversion: space,
                target_axes: ufbx::CoordinateAxes::right_handed_z_up(),
                target_unit_meters: 1.0,
                ..Default::default()
            },
        )
        .map_err(|e| format!("{name} can't be read as an FBX file: {}", e.description))
    };
    // Turning the scene to Z up can be done to the objects or to what's in them.
    // Blender leaves its meshes Z up and turns the objects; most others do neither.
    // The right one is the one that leaves the objects upright, so that a wheel
    // keeps the axis it turns about.
    let by_objects = load(ufbx::SpaceConversion::AdjustTransforms)?;
    let (upright, tops) = upright(&by_objects);
    let scene = if upright == tops {
        by_objects
    } else {
        let by_meshes = load(ufbx::SpaceConversion::ModifyGeometry)?;
        if self::upright(&by_meshes).0 > upright {
            by_meshes
        } else {
            by_objects
        }
    };
    Ok(convert(&scene, file))
}

/// How many of the objects at the top stand upright and at their own size.
fn upright(s: &ufbx::Scene) -> (usize, usize) {
    let tops = s.root_node.children.iter();
    let ok = tops.filter(|n| {
        let m = matrix(&n.node_to_parent);
        m[8].abs() < 1e-3 && m[9].abs() < 1e-3 && (m[10] - 1.0).abs() < 1e-3
    });
    (ok.count(), s.root_node.children.len())
}

fn convert(s: &ufbx::Scene, file: &Path) -> Scene {
    let mut out = Scene {
        file: file.to_path_buf(),
        ..Default::default()
    };
    let mut notes = std::collections::BTreeSet::new();
    // ufbx sorts nodes by depth, so parents come first. Node 0 is the scene itself.
    let mut index: HashMap<u32, usize> = HashMap::new();
    for n in s.nodes.iter().filter(|n| !n.is_root) {
        let parent = n
            .parent
            .as_ref()
            .and_then(|p| index.get(&p.element.typed_id).copied());
        index.insert(n.element.typed_id, out.nodes.len());
        let mesh = n.mesh.as_ref().filter(|m| m.num_triangles > 0);
        if let Some(m) = mesh {
            if m.skin_deformers.iter().next().is_some() {
                notes.insert(
                    "Bones aren't brought over: meshes that bend with bones come in stiff, in the shape they were exported in."
                        .to_string(),
                );
            }
            if m.blend_deformers.iter().next().is_some() {
                notes.insert("Shape keys aren't brought over.".to_string());
            }
        }
        out.nodes.push(Node {
            name: n.element.name.to_string(),
            parent,
            local: matrix(&n.node_to_parent),
            mesh: mesh.map(|m| m.element.typed_id as usize),
            materials: n
                .materials
                .iter()
                .map(|m| Some(m.element.typed_id as usize))
                .collect(),
            light: n.light.as_ref().map(|l| Light {
                kind: match l.type_ {
                    ufbx::LightType::Directional => LightKind::Parallel,
                    ufbx::LightType::Spot => LightKind::Spot,
                    _ => LightKind::Point,
                },
                color: [l.color.x, l.color.y, l.color.z],
                strength: l.intensity * 100.0,
                inner: l.inner_angle,
                outer: l.outer_angle,
                direction: [
                    l.local_direction.x,
                    l.local_direction.y,
                    l.local_direction.z,
                ],
            }),
            helper: n.bone.is_some() || n.camera.is_some(),
            moves: Vec::new(),
        });
    }
    out.meshes = s.meshes.iter().map(|m| mesh(m)).collect();
    let dir = file.parent().unwrap_or(Path::new("."));
    out.materials = s.materials.iter().map(|m| material(m, dir)).collect();
    for stack in &s.anim_stacks {
        let moves = clip(s, stack);
        if moves.is_empty() {
            continue;
        }
        let at = out.clips.len();
        out.clips.push(stack.element.name.to_string());
        for (id, keys) in moves {
            if let Some(&i) = index.get(&id) {
                out.nodes[i].moves.push((at, keys));
            }
        }
    }
    out.notes = notes.into_iter().collect();
    out
}

/// Gathers values, each kept once.
struct Once<const N: usize> {
    list: Vec<[f64; N]>,
    seen: HashMap<[u32; N], u32>,
}

impl<const N: usize> Once<N> {
    fn new() -> Self {
        Once {
            list: Vec::new(),
            seen: HashMap::new(),
        }
    }

    fn add(&mut self, v: [f64; N]) -> u32 {
        // Told apart as the 32-bit numbers they end up as. Adding 0 makes -0 a 0.
        let key = v.map(|x| (x as f32 + 0.0).to_bits());
        *self.seen.entry(key).or_insert_with(|| {
            self.list.push(v);
            (self.list.len() - 1) as u32
        })
    }
}

fn mesh(m: &ufbx::Mesh) -> Mesh {
    let mut pos = Once::new();
    let mut nrm = Once::new();
    let mut uv = [Once::new(), Once::new()];
    let sets: Vec<&ufbx::UvSet> = m.uv_sets.iter().take(2).collect();
    let uv_of = |set: Option<&&ufbx::UvSet>, i: usize| {
        let s = set?;
        let v = &s.vertex_uv.values[s.vertex_uv.indices[i] as usize];
        Some([v.x, 1.0 - v.y])
    };
    let mut ids = vec![0u32; m.max_face_triangles * 3];
    let mut parts = Vec::new();
    for p in &m.material_parts {
        let mut corners = Vec::with_capacity(p.num_triangles * 3);
        for &f in &p.face_indices {
            let n = ufbx::triangulate_face(&mut ids, m, m.faces[f as usize]) as usize;
            for tri in ids[..n * 3].as_chunks::<3>().0 {
                let c = tri.map(|i| {
                    let i = i as usize;
                    let v = &m.vertex_position.values[m.vertex_position.indices[i] as usize];
                    let n = &m.vertex_normal.values[m.vertex_normal.indices[i] as usize];
                    [
                        pos.add([v.x, v.y, v.z]),
                        nrm.add([n.x, n.y, n.z]),
                        uv_of(sets.first(), i).map_or(0, |v| uv[0].add(v)),
                        uv_of(sets.get(1), i).map_or(0, |v| uv[1].add(v)),
                    ]
                });
                // One squeezed to a line or a point shows nothing.
                if c[0][0] != c[1][0] && c[1][0] != c[2][0] && c[2][0] != c[0][0] {
                    corners.extend(c);
                }
            }
        }
        if !corners.is_empty() {
            parts.push(Part {
                slot: p.index as usize,
                corners,
            });
        }
    }
    let [uv0, uv1] = uv;
    Mesh {
        name: m.element.name.to_string(),
        positions: pos.list,
        normals: nrm.list,
        uvs: uv0.list,
        uvs1: uv1.list,
        parts,
    }
}

fn texture(t: &ufbx::Texture, dir: &Path) -> Option<Texture> {
    // A layered texture is made of others; the first with a file stands for it.
    let t = match t.has_file {
        true => t,
        false => t.file_textures.iter().next()?,
    };
    let written = [&t.absolute_filename, &t.relative_filename, &t.filename];
    let name = written
        .iter()
        .find_map(|p| p.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()))?
        .to_string();
    let mut places = Vec::new();
    for p in written.iter().filter(|p| !p.is_empty()) {
        // `join` keeps an absolute path as it is.
        places.push(dir.join(p.replace('\\', "/")));
        places.push(dir.join(&***p));
    }
    // Files are often moved together with the .fbx but keep their old path in it.
    for sub in ["", "textures", "Textures", "tex", "../textures", "../tex"] {
        places.push(dir.join(sub).join(&name));
    }
    let packed = (!t.content.is_empty()).then(|| Arc::new(t.content.to_vec()));
    Some(Texture {
        name,
        places,
        packed,
    })
}

fn material(m: &ufbx::Material, dir: &Path) -> Material {
    let map = |a: &ufbx::MaterialMap| {
        let t = a.texture.as_ref().filter(|_| a.texture_enabled)?;
        texture(t, dir)
    };
    let value = |a: &ufbx::MaterialMap, or: f64| match a.has_value {
        true => a.value_vec4.x,
        false => or,
    };
    let c = &m.pbr.base_color.value_vec4;
    let factor = value(&m.pbr.base_factor, 1.0);
    let colour = match m.pbr.base_color.has_value {
        true => [c.x, c.y, c.z].map(|v| (v * factor).clamp(0.0, 1.0)),
        false => [0.6; 3],
    };
    Material {
        name: m.element.name.to_string(),
        colour,
        alpha: value(&m.pbr.opacity, 1.0).clamp(0.0, 1.0),
        metal: value(&m.pbr.metalness, 0.0).clamp(0.0, 1.0),
        rough: value(&m.pbr.roughness, 0.5).clamp(0.0, 1.0),
        colour_map: map(&m.pbr.base_color),
        alpha_map: map(&m.pbr.opacity),
        normal_map: map(&m.pbr.normal_map).or_else(|| map(&m.fbx.bump)),
        metal_map: map(&m.pbr.metalness),
        rough_map: map(&m.pbr.roughness),
    }
}

/// The value at `t` between the keys on either side of it.
fn between<K, V>(
    keys: &[K],
    t: f64,
    time: impl Fn(&K) -> f64,
    mix: impl Fn(&K, &K, f64) -> V,
) -> V {
    let i = keys.partition_point(|k| time(k) <= t);
    let a = &keys[i.saturating_sub(1)];
    let b = &keys[i.min(keys.len() - 1)];
    let gap = time(b) - time(a);
    let f = if gap > 1e-9 {
        ((t - time(a)) / gap).clamp(0.0, 1.0)
    } else {
        0.0
    };
    mix(a, b, f)
}

/// The nodes that a clip moves, with their placements over time in milliseconds.
fn clip(s: &ufbx::Scene, stack: &ufbx::AnimStack) -> Vec<(u32, MatrixKeys)> {
    let opts = ufbx::BakeOpts {
        key_reduction_enabled: true,
        key_reduction_rotation: true,
        ..Default::default()
    };
    let Ok(baked) = ufbx::bake_anim(s, &stack.anim, opts) else {
        return Vec::new();
    };
    let (from, to) = (stack.time_begin, stack.time_end);
    let mut out = Vec::new();
    for n in &baked.nodes {
        let (tk, rk, sk) = (&n.translation_keys, &n.rotation_keys, &n.scale_keys);
        if tk.is_empty() || rk.is_empty() || sk.is_empty() {
            continue;
        }
        let vec = |keys: &[ufbx::BakedVec3], t: f64| {
            between(
                keys,
                t,
                |k| k.time,
                |a, b, f| ufbx::Vec3 {
                    x: a.value.x + (b.value.x - a.value.x) * f,
                    y: a.value.y + (b.value.y - a.value.y) * f,
                    z: a.value.z + (b.value.z - a.value.z) * f,
                },
            )
        };
        let turn = |t: f64| {
            between(
                rk,
                t,
                |k| k.time,
                |a, b, f| ufbx::quat_slerp(a.value, b.value, f),
            )
        };
        let mut times: Vec<f64> = tk
            .iter()
            .map(|k| k.time)
            .chain(rk.iter().map(|k| k.time))
            .chain(sk.iter().map(|k| k.time))
            .chain([from, to])
            .filter(|t| *t >= from - 1e-6 && *t <= to + 1e-6)
            .collect();
        times.sort_by(f64::total_cmp);
        times.dedup_by(|a, b| (*a - *b).abs() < 5e-4);
        // How the game goes from one key to the next isn't documented, so a turn
        // is given enough keys to come out right either way.
        let mut all: Vec<f64> = Vec::new();
        for t in times {
            if let Some(&last) = all.last() {
                let (a, b) = (turn(last), turn(t));
                let dot = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w)
                    .abs()
                    .min(1.0);
                let steps = (2.0 * dot.acos().to_degrees() / 15.0).ceil().max(1.0) as usize;
                all.extend((1..steps).map(|i| last + (t - last) * i as f64 / steps as f64));
            }
            all.push(t);
        }
        let keys: MatrixKeys = all
            .iter()
            .map(|&t| {
                let m = ufbx::transform_to_matrix(&ufbx::Transform {
                    translation: vec(tk, t),
                    rotation: turn(t),
                    scale: vec(sk, t),
                });
                (((t - from) * 1000.0).round().max(0.0), matrix(&m))
            })
            .collect();
        let rest = s
            .nodes
            .iter()
            .find(|x| x.element.typed_id == n.typed_id)
            .map_or(IDENTITY, |x| matrix(&x.node_to_parent));
        // Blender writes every object into every clip, moving or not.
        let moves = keys
            .iter()
            .any(|(_, m)| m.iter().zip(&rest).any(|(a, b)| (a - b).abs() > 1e-4));
        if moves {
            out.push((n.typed_id, keys));
        }
    }
    out
}
