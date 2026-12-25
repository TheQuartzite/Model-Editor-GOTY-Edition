//! Pan wells: a box-shaped recess cut down into a vehicle's roof, for a
//! pantograph to sit in.
//!
//! The well is a rectangle seen from above plus a depth. For every roof surface
//! that is picked, the part inside the box is removed (triangles on the edge are
//! split, with every vertex attribute carried along), then walls are built from
//! the cut edge down to a flat floor, so the walls meet a curved roof exactly.
//!
//! The original mesh files are never changed: the cut meshes are new files in
//! the open mod and the `.mdl` is pointed at them, so other models that share
//! the mesh keep their roof. See [`plan`].

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::decal::art::to_dds;
use crate::mdl::Mdl;
use crate::mdl_edit::{self, NodeMeshEdit};
use crate::msh::{self, RawAttr, RawMesh, RawSubMesh};
use crate::mtl::{self, Mtl};
use crate::path::{reference_to, ResPath, Resolved, Scope};
use crate::scene::{self, invert, ModelLocation};
use crate::texture::{encode_tga, Rgba};
use crate::workspace::{Location, Workspace};

/// Where the well goes, in model space (metres; X along the vehicle, Z up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Well {
    /// Centre along and across the vehicle.
    pub x: f64,
    pub y: f64,
    pub length: f64,
    pub width: f64,
    /// From the roof's height down to the floor.
    pub depth: f64,
}

impl Default for Well {
    fn default() -> Self {
        Well {
            x: 0.0,
            y: 0.0,
            length: 3.0,
            width: 1.8,
            depth: 0.4,
        }
    }
}

impl Well {
    pub fn lo(&self) -> [f64; 2] {
        [self.x - self.length / 2.0, self.y - self.width / 2.0]
    }
    pub fn hi(&self) -> [f64; 2] {
        [self.x + self.length / 2.0, self.y + self.width / 2.0]
    }
}

/// One node that draws a mesh, with the mesh as it can be edited.
#[derive(Debug, Clone)]
pub struct NodeMesh {
    /// Index of the node in [`Mdl::nodes`] for its LOD.
    pub node: usize,
    pub node_path: String,
    pub mesh: String,
    pub file: PathBuf,
    pub world: [f64; 16],
    pub raw: Arc<RawMesh>,
    pub materials: Vec<String>,
    /// Every sub-mesh's triangle corners in model space.
    corners: Vec<Vec<[f64; 3]>>,
}

/// Every LOD's meshes, loaded once so the well can be moved about freely.
#[derive(Debug, Clone, Default)]
pub struct CutModel {
    pub lods: Vec<Vec<NodeMesh>>,
    pub problems: Vec<String>,
}

/// What a part is called when the user ticks or unticks it: the node's own name
/// and the material. The same part has the same key in every LOD that names it alike.
pub type PartKey = (String, String);

/// A surface found where the well goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Index into the LOD's [`NodeMesh`] list.
    pub mesh: usize,
    pub submesh: usize,
    pub key: PartKey,
    /// How much of the well's outline this surface covers, 0 to 1.
    pub coverage: f64,
    /// Highest point inside the outline.
    pub top: f64,
    /// Picked: it gets cut.
    pub cut: bool,
    /// Sample heights, by grid point.
    heights: Vec<Option<f64>>,
}

/// The surfaces at the well, and the heights they give it.
#[derive(Debug, Clone, PartialEq)]
pub struct Survey {
    pub candidates: Vec<Candidate>,
    pub roof_z: f64,
    pub floor_z: f64,
    /// How much of the outline the picked surfaces cover, 0 to 1.
    pub coverage: f64,
    /// The candidate that makes up most of the roof here.
    main: usize,
}

impl Survey {
    /// The part that makes up most of the roof here.
    pub fn main_part(&self) -> Option<&PartKey> {
        self.candidates.get(self.main).map(|c| &c.key)
    }
}

/// How the walls and floor look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Finish {
    /// A texture of their own, drawn in this colour, that can be painted on.
    Own([u8; 3]),
    /// The roof's own materials: the walls continue the colours at the cut edge
    /// and the floor is the piece of roof that was cut out.
    Roof,
}

/// One LOD with the well cut into it.
#[derive(Debug, Clone)]
pub struct LodCut {
    /// Changed meshes, by index into the LOD's [`NodeMesh`] list.
    pub meshes: Vec<(usize, RawMesh)>,
    /// With [`Finish::Own`]: the mesh whose last sub-mesh is the well.
    pub host: Option<usize>,
    pub floor_z: f64,
    /// Metres of the outline where no roof edge was found to hang a wall from.
    pub open_edge: f64,
    pub removed_triangles: usize,
}

const GRID: (usize, usize) = (15, 9);
/// Coordinates closer than this to a cutting plane are on it.
pub(crate) const EPS: f64 = 1e-6;
/// Names of things that stand on a roof rather than being part of it.
const EQUIPMENT: &[&str] = &["panto", "insulat", "antenna", "stromabnehmer", "horn"];

/// Parts reaching no higher above the roof than this are part of it.
const LIES_ON: f64 = 0.12;

/// The part's node, mesh or material has one of these words in its name.
fn named(m: &NodeMesh, material: &str, words: &[&str]) -> bool {
    let s = format!("{} {} {}", m.node_path, m.mesh, material).to_lowercase();
    words.iter().any(|w| s.contains(w))
}

// ---- Loading ----

fn apply(m: &[f64; 16], p: [f64; 3], w: f64) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r] * w)
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt().max(1e-12);
    a.map(|v| v / l)
}

/// The index list a sub-mesh uses for attribute `a`. One that isn't listed goes
/// by the positions' list, as long as that fits; `None` means it's unused here.
fn index_list<'a>(s: &'a RawSubMesh, a: &RawAttr) -> Option<&'a Vec<u32>> {
    s.get(&a.name).or_else(|| {
        s.get("position")
            .filter(|l| l.iter().all(|i| (*i as usize) < a.len()))
    })
}

fn attr_pos(raw: &RawMesh, name: &str) -> Option<usize> {
    raw.attrs.iter().position(|a| a.name == name)
}

/// The attribute the preview textures from, as [`msh::load_geometry`] picks it.
fn uv_attr(raw: &RawMesh) -> Option<usize> {
    ["uv0", "uv", "texCoord0", "texcoord0", "uv1"]
        .iter()
        .find_map(|n| attr_pos(raw, n).filter(|i| raw.attrs[*i].num_comp >= 2))
}

/// Reasons a mesh can't be cut (its index lists were checked when it was read).
fn check(raw: &RawMesh) -> Result<(), String> {
    let pos = raw.attr("position").ok_or("it has no positions")?;
    if pos.num_comp != 3 {
        return Err("its positions aren't 3 numbers each".into());
    }
    if raw.attrs.iter().any(|a| is_joint(&a.name)) {
        return Err("it bends with a skeleton, which can't be cut".into());
    }
    raw.check()
}

fn corners_of(raw: &RawMesh, world: &[f64; 16]) -> Vec<Vec<[f64; 3]>> {
    let Some(data) = raw.attr("position").map(|a| &a.data) else {
        return Vec::new();
    };
    raw.submeshes
        .iter()
        .map(|s| {
            s.get("position")
                .into_iter()
                .flatten()
                .map(|i| {
                    let i = *i as usize * 3;
                    let p = [data[i], data[i + 1], data[i + 2]].map(f64::from);
                    apply(world, p, 1.0)
                })
                .collect()
        })
        .collect()
}

impl NodeMesh {
    /// Every sub-mesh's triangle corners in model space, three to a triangle.
    pub fn corners(&self) -> &[Vec<[f64; 3]>] {
        &self.corners
    }

    pub fn new(
        node: usize,
        node_path: String,
        mesh: String,
        file: PathBuf,
        world: [f64; 16],
        raw: Arc<RawMesh>,
        materials: Vec<String>,
    ) -> Result<Self, String> {
        check(&raw)?;
        if invert(&world).is_none() {
            return Err("its node is scaled to nothing".into());
        }
        let corners = corners_of(&raw, &world);
        Ok(NodeMesh {
            node,
            node_path,
            mesh,
            file,
            world,
            raw,
            materials,
            corners,
        })
    }

    pub fn key(&self, submesh: usize) -> PartKey {
        (
            self.node_path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
            self.materials.get(submesh).cloned().unwrap_or_default(),
        )
    }
}

impl CutModel {
    /// Read every mesh of every LOD. What can't be read is listed in `problems`
    /// and left out.
    pub fn load(ws: &Workspace, model: &ModelLocation, mdl: &Mdl) -> CutModel {
        let mut out = CutModel::default();
        let mut cache: HashMap<PathBuf, Result<Arc<RawMesh>, String>> = HashMap::new();
        for lod in 0..mdl.lods().len() {
            let mut list = Vec::new();
            for n in mdl.placed_nodes(lod) {
                let r =
                    scene::find_ref(ws, &model.file, model.at.as_ref(), &n.mesh).and_then(|file| {
                        let raw = cache
                            .entry(file.clone())
                            .or_insert_with(|| {
                                let src =
                                    std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                                let blob = std::fs::read(msh::blob_path(&file.to_string_lossy()))
                                    .map_err(|e| format!("its .blob: {e}"))?;
                                RawMesh::read(&src, &blob).map(Arc::new)
                            })
                            .clone()?;
                        NodeMesh::new(
                            n.node,
                            n.node_path.clone(),
                            n.mesh.clone(),
                            file,
                            n.world,
                            raw,
                            n.materials.clone(),
                        )
                    });
                match r {
                    Ok(m) => list.push(m),
                    Err(e) => out
                        .problems
                        .push(format!("LOD {lod}, \"{}\": {e}", n.node_path)),
                }
            }
            out.lods.push(list);
        }
        out
    }

    /// Lowest and highest corner of one LOD.
    pub fn bounds(&self, lod: usize) -> Option<([f64; 3], [f64; 3])> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in self
            .lods
            .get(lod)?
            .iter()
            .flat_map(|m| &m.corners)
            .flatten()
        {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        lo[0].is_finite().then_some((lo, hi))
    }

    /// A well to start from: round the pantograph if the model has one that can
    /// be told by its name, else in the middle of the roof.
    pub fn suggest(&self, lod: usize) -> Well {
        let mut w = Well::default();
        let Some((lo, hi)) = self.bounds(lod) else {
            return w;
        };
        let round = |v: f64| (v * 100.0).round() / 100.0;
        let across = hi[1] - lo[1];
        w.x = round((lo[0] + hi[0]) / 2.0);
        w.y = round((lo[1] + hi[1]) / 2.0);
        w.width = round((across * 0.6).clamp(0.2, 2.2));
        w.length = round(((hi[0] - lo[0]) * 0.3).clamp(0.2, 3.0));
        // The first pantograph along the vehicle: everything named so near it.
        let mut boxes: Vec<[f64; 2]> = self.lods[lod]
            .iter()
            .filter(|m| m.node_path.to_lowercase().contains("panto"))
            .filter_map(|m| {
                let xs = || m.corners.iter().flatten().map(|p| p[0]);
                let b = [
                    xs().fold(f64::INFINITY, f64::min),
                    xs().fold(f64::NEG_INFINITY, f64::max),
                ];
                b[0].is_finite().then_some(b)
            })
            .collect();
        boxes.sort_by(|a, b| b[1].total_cmp(&a[1]));
        if let Some(first) = boxes.first().copied() {
            let mut b = first;
            for o in &boxes {
                if o[1] >= b[0] {
                    b = [b[0].min(o[0]), b[1].max(o[1])];
                }
            }
            if b[1] - b[0] < (hi[0] - lo[0]) * 0.5 {
                w.x = round((b[0] + b[1]) / 2.0);
                w.length = round(b[1] - b[0] + 0.4);
            }
        }
        // Already a well there: the next one is probably for the other end.
        let taken = self.lods[lod].iter().any(|m| {
            m.materials
                .iter()
                .zip(&m.corners)
                .filter(|(mat, _)| mat.contains("_panwell"))
                .any(|(_, c)| c.iter().any(|p| p[0] < w.x) && c.iter().any(|p| p[0] > w.x))
        });
        if taken {
            w.x = round(lo[0] + hi[0] - w.x);
        }
        w
    }

    /// The nearest surface a ray hits in one LOD.
    pub fn pick(&self, lod: usize, from: [f64; 3], dir: [f64; 3]) -> Option<[f64; 3]> {
        let mut best = f64::INFINITY;
        for t in self
            .lods
            .get(lod)?
            .iter()
            .flat_map(|m| &m.corners)
            .flat_map(|c| c.as_chunks::<3>().0)
        {
            let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
            let p = cross(dir, e2);
            let det = dot(e1, p);
            if det.abs() < 1e-14 {
                continue;
            }
            let s = sub(from, t[0]);
            let u = dot(s, p) / det;
            let q = cross(s, e1);
            let v = dot(dir, q) / det;
            let d = dot(e2, q) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && d > 0.0 && d < best {
                best = d;
            }
        }
        best.is_finite()
            .then(|| [0, 1, 2].map(|k| from[k] + dir[k] * best))
    }

    // ---- Finding the roof ----

    /// Find the surfaces at the well. `choices` are the parts the user ticked or
    /// unticked; the rest are judged by how much of the outline they cover, so a
    /// roof is cut and a pantograph standing on it is kept.
    pub fn survey(
        &self,
        lod: usize,
        well: &Well,
        choices: &BTreeMap<PartKey, bool>,
        floor: Option<f64>,
    ) -> Result<Survey, String> {
        let nowhere = || "There is no roof under the outline here.".to_string();
        let (blo, bhi) = self.bounds(lod).ok_or("This LOD has no readable meshes.")?;
        // Seats and floors are below this; a roof is above it.
        let mid = (blo[2] + bhi[2]) / 2.0;
        let (lo, hi) = (well.lo(), well.hi());
        let (nx, ny) = GRID;
        let step = [well.length / nx as f64, well.width / ny as f64];
        let mut candidates = Vec::new();
        for (mi, m) in self.lods[lod].iter().enumerate() {
            for (si, corners) in m.corners.iter().enumerate() {
                let mut heights: Vec<Option<f64>> = vec![None; nx * ny];
                let mut top = f64::NEG_INFINITY;
                for t in corners.as_chunks::<3>().0 {
                    let min = |k: usize| t[0][k].min(t[1][k]).min(t[2][k]);
                    let max = |k: usize| t[0][k].max(t[1][k]).max(t[2][k]);
                    if max(2) < mid
                        || max(0) < lo[0]
                        || min(0) > hi[0]
                        || max(1) < lo[1]
                        || min(1) > hi[1]
                    {
                        continue;
                    }
                    // The highest corner, once the triangle is cut to the outline.
                    let mut poly: Vec<Vert> = t.iter().map(|p| Vert::bare(*p)).collect();
                    for (axis, at, keep_above) in sides(lo, hi) {
                        poly = split(&poly, &[], axis, at, keep_above).0;
                    }
                    for v in &poly {
                        top = top.max(v.p[2]);
                    }
                    if poly.len() < 3 {
                        continue;
                    }
                    let cell = |v: f64, k: usize, n: usize| {
                        (((v - lo[k]) / step[k]).floor().max(0.0) as usize).min(n - 1)
                    };
                    for ix in cell(min(0), 0, nx)..=cell(max(0), 0, nx) {
                        for iy in cell(min(1), 1, ny)..=cell(max(1), 1, ny) {
                            let p = [
                                lo[0] + (ix as f64 + 0.5) * step[0],
                                lo[1] + (iy as f64 + 0.5) * step[1],
                            ];
                            if let Some(z) = height_at(t, p).filter(|z| *z >= mid) {
                                let h = &mut heights[ix * ny + iy];
                                *h = Some(h.map_or(z, |old| old.max(z)));
                            }
                        }
                    }
                }
                if top < mid {
                    continue;
                }
                let coverage = heights.iter().flatten().count() as f64 / heights.len() as f64;
                let key = m.key(si);
                let cut = choices
                    .get(&key)
                    .copied()
                    .unwrap_or_else(|| coverage >= 0.25 && !named(m, &key.1, EQUIPMENT));
                candidates.push(Candidate {
                    mesh: mi,
                    submesh: si,
                    key,
                    coverage,
                    top,
                    cut,
                    heights,
                });
            }
        }
        // Grilles, hatches and other small parts lying on the roof, or under it, go
        // with it: left alone they'd hang in the air over the well. Only what
        // stands up from the roof is kept.
        let equipment = |c: &Candidate| {
            let m = &self.lods[lod][c.mesh];
            named(m, &c.key.1, EQUIPMENT)
        };
        let highest = |cut_only: bool| {
            candidates
                .iter()
                .filter(|c| if cut_only { c.cut } else { !equipment(c) })
                .flat_map(|c| c.heights.iter().flatten().copied())
                .max_by(f64::total_cmp)
        };
        let level = highest(true).or_else(|| highest(false));
        let small: Vec<usize> = (0..candidates.len())
            .filter(|i| {
                let c = &candidates[*i];
                !choices.contains_key(&c.key)
                    && !equipment(c)
                    && level.is_some_and(|z| c.top <= z + LIES_ON)
            })
            .collect();
        for i in small {
            candidates[i].cut = true;
        }
        // The roof as seen from above, over every picked part.
        let mut sheet: Vec<f64> = Vec::new();
        let mut wins = vec![0usize; candidates.len()];
        for i in 0..nx * ny {
            let best = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| c.cut)
                .filter_map(|(ci, c)| c.heights[i].map(|z| (ci, z)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((ci, z)) = best {
                wins[ci] += 1;
                sheet.push(z);
            }
        }
        if sheet.is_empty() {
            return Err(nowhere());
        }
        let coverage = sheet.len() as f64 / (nx * ny) as f64;
        sheet.sort_by(f64::total_cmp);
        // Not the very top: one bolt or rib shouldn't set the height.
        let roof_z = sheet[(sheet.len() - 1) * 9 / 10];
        let floor_z = floor.unwrap_or(roof_z - well.depth);
        let main = (0..wins.len()).max_by_key(|i| wins[*i]).unwrap_or(0);
        let main_part = (candidates[main].mesh, candidates[main].submesh);
        candidates.retain(|c| c.top > floor_z + EPS);
        let main = candidates
            .iter()
            .position(|c| (c.mesh, c.submesh) == main_part)
            .ok_or_else(nowhere)?;
        Ok(Survey {
            candidates,
            roof_z,
            floor_z,
            coverage,
            main,
        })
    }

    // ---- Cutting ----

    /// The well with any side that runs exactly along corners of the mesh moved
    /// in by a hair. A triangle that only touches the side isn't cut, so its edge
    /// would get no corners where its neighbour's does.
    fn off_corners(&self, lod: usize, well: &Well, picked: &[&Candidate]) -> Well {
        const HAIR: f64 = 5e-5;
        let (mut lo, mut hi) = (well.lo(), well.hi());
        for k in 0..2 {
            let clear = |at: f64| {
                picked
                    .iter()
                    .flat_map(|c| &self.lods[lod][c.mesh].corners[c.submesh])
                    .all(|p| (p[k] - at).abs() > HAIR / 5.0)
            };
            for _ in 0..20 {
                if clear(lo[k]) {
                    break;
                }
                lo[k] += HAIR;
            }
            for _ in 0..20 {
                if clear(hi[k]) {
                    break;
                }
                hi[k] -= HAIR;
            }
        }
        Well {
            x: (lo[0] + hi[0]) / 2.0,
            y: (lo[1] + hi[1]) / 2.0,
            length: hi[0] - lo[0],
            width: hi[1] - lo[1],
            depth: well.depth,
        }
    }

    /// Cut the well into one LOD.
    pub fn cut(
        &self,
        lod: usize,
        well: &Well,
        survey: &Survey,
        finish: Finish,
    ) -> Result<LodCut, String> {
        let list = &self.lods[lod];
        let picked: Vec<&Candidate> = survey.candidates.iter().filter(|c| c.cut).collect();
        if picked.is_empty() {
            return Err("No part is ticked to be cut.".into());
        }
        let well = &self.off_corners(lod, well, &picked);
        let floor = survey.floor_z;
        let main = &survey.candidates[survey.main];
        let mut edited: BTreeMap<usize, RawMesh> = BTreeMap::new();
        let mut rim: Vec<RimSegment> = Vec::new();
        let mut cut_out: Vec<(Vec<Vert>, usize)> = Vec::new();
        let mut removed_triangles = 0;
        // All the picked parts first, then the triangles left standing: a new
        // corner on an edge has to go into the triangle on its other side too,
        // whichever part that belongs to.
        let mut seams = Seams::default();
        let mut carved = Vec::new();
        for c in &picked {
            let m = &list[c.mesh];
            let corners = &m.corners[c.submesh];
            carved.push(carve(
                &m.raw,
                c.submesh,
                corners,
                [well.lo()[0], well.lo()[1], floor],
                [well.hi()[0], well.hi()[1], f64::INFINITY],
                &mut seams,
            ));
        }
        let mut new = NewValues::default();
        for (pi, (c, carved)) in picked.iter().zip(carved).enumerate() {
            let m = &list[c.mesh];
            let inv = invert(&m.world).ok_or("A node is scaled to nothing.")?;
            let raw = edited
                .entry(c.mesh)
                .or_insert_with(|| m.raw.as_ref().clone());
            stitch(
                raw,
                c.submesh,
                &m.corners[c.submesh],
                &inv,
                &carved,
                &seams,
                new.of(c.mesh),
            );
            for t in carved.into_values().filter(|t| !t.inside.is_empty()) {
                removed_triangles += 1;
                rim_segments(&t.inside, well, pi, &mut rim);
                cut_out.push((t.inside, pi));
            }
        }
        if removed_triangles == 0 {
            return Err("Nothing of the ticked parts is inside the recess.".into());
        }

        let mut faces: Vec<(usize, [WellVert; 3])> = Vec::new();
        let (open_edge, feet) = build_walls(&rim, well, floor, finish, &mut faces);
        let main_pick = picked
            .iter()
            .position(|c| (c.mesh, c.submesh) == (main.mesh, main.submesh))
            .unwrap_or(0);
        build_floor(
            &cut_out, &rim, &feet, well, floor, finish, main_pick, &mut faces,
        );

        let mut host = None;
        match finish {
            Finish::Own(_) => {
                let m = &list[main.mesh];
                if m.materials.len() != m.raw.submeshes.len() {
                    return Err(format!(
                        "\"{}\" lists {} materials for a mesh of {} parts, so a new material can't be added after them. Use the roof's own material instead.",
                        m.node_path,
                        m.materials.len(),
                        m.raw.submeshes.len()
                    ));
                }
                let raw = edited
                    .entry(main.mesh)
                    .or_insert_with(|| m.raw.as_ref().clone());
                raw.submeshes.push(RawSubMesh {
                    indices: raw
                        .attrs
                        .iter()
                        .map(|a| (a.name.clone(), Vec::new()))
                        .collect(),
                    extra: Vec::new(),
                });
                let si = raw.submeshes.len() - 1;
                let facing = facing(m, main.submesh);
                for (_, f) in &faces {
                    add_face(raw, si, f, &m.world, facing, new.of(main.mesh));
                }
                host = Some(main.mesh);
            }
            Finish::Roof => {
                let facings: Vec<f64> = picked
                    .iter()
                    .map(|c| facing(&list[c.mesh], c.submesh))
                    .collect();
                for (pi, f) in &faces {
                    let c = picked[*pi];
                    let m = &list[c.mesh];
                    let raw = edited.get_mut(&c.mesh).expect("picked parts are edited");
                    add_face(raw, c.submesh, f, &m.world, facings[*pi], new.of(c.mesh));
                }
            }
        }
        // The game may not like a part without triangles: leave one with no area.
        for raw in edited.values_mut() {
            for s in &mut raw.submeshes {
                for (_, ix) in s.indices.iter_mut().filter(|(_, ix)| ix.is_empty()) {
                    ix.extend([0, 0, 0]);
                }
            }
        }
        Ok(LodCut {
            meshes: edited
                .into_iter()
                .filter(|(i, r)| *r != *list[*i].raw)
                .collect(),
            host,
            floor_z: floor,
            open_edge,
            removed_triangles,
        })
    }
}

/// The four sides of the outline as (axis, position, keep what's above it).
fn sides(lo: [f64; 2], hi: [f64; 2]) -> [(usize, f64, bool); 4] {
    [
        (0, lo[0], true),
        (0, hi[0], false),
        (1, lo[1], true),
        (1, hi[1], false),
    ]
}

/// Height of a triangle straight above `p`, if it covers it.
fn height_at(t: &[[f64; 3]; 3], p: [f64; 2]) -> Option<f64> {
    let d = (t[1][1] - t[2][1]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][1] - t[2][1]);
    if d.abs() < 1e-12 {
        return None;
    }
    let a = ((t[1][1] - t[2][1]) * (p[0] - t[2][0]) + (t[2][0] - t[1][0]) * (p[1] - t[2][1])) / d;
    let b = ((t[2][1] - t[0][1]) * (p[0] - t[2][0]) + (t[0][0] - t[2][0]) * (p[1] - t[2][1])) / d;
    let c = 1.0 - a - b;
    (a >= -1e-9 && b >= -1e-9 && c >= -1e-9).then(|| a * t[0][2] + b * t[1][2] + c * t[2][2])
}

/// A corner while cutting: its place in model space and all its attribute
/// values, one attribute after another in the mesh's order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Vert {
    pub(crate) p: [f64; 3],
    pub(crate) a: Vec<f32>,
    /// The mesh's own index per attribute, while this is an untouched corner.
    ix: Option<Vec<u32>>,
    /// Which edges of the triangle being cut it lies on, one bit each; edge `i`
    /// runs from corner `i` to the next.
    on: u8,
}

impl Vert {
    fn bare(p: [f64; 3]) -> Vert {
        Vert {
            p,
            a: Vec::new(),
            ix: None,
            on: 0,
        }
    }

    /// The place `p` on the line from `a` to `b`, with the values it has there.
    fn between(a: &Vert, b: &Vert, p: [f64; 3], on: u8) -> Vert {
        let d = sub(b.p, a.p);
        let t = (dot(sub(p, a.p), d) / dot(d, d).max(1e-300)).clamp(0.0, 1.0);
        Vert {
            p,
            a: blend(&a.a, &b.a, t),
            ix: None,
            on,
        }
    }

    fn mix(a: &Vert, b: &Vert, axis: usize, at: f64) -> Vert {
        // Always from the same end, so two triangles sharing an edge get the
        // same new corner to the last bit and no crack opens between them.
        let (a, b) = if a.p.partial_cmp(&b.p) == Some(std::cmp::Ordering::Greater) {
            (b, a)
        } else {
            (a, b)
        };
        let t = ((at - a.p[axis]) / (b.p[axis] - a.p[axis])).clamp(0.0, 1.0);
        let mut p = [0, 1, 2].map(|k| a.p[k] + (b.p[k] - a.p[k]) * t);
        p[axis] = at;
        Vert {
            p,
            a: blend(&a.a, &b.a, t),
            ix: None,
            on: a.on & b.on,
        }
    }
}

fn blend(a: &[f32], b: &[f32], t: f64) -> Vec<f32> {
    a.iter()
        .zip(b)
        .map(|(x, y)| (*x as f64 + (*y as f64 - *x as f64) * t) as f32)
        .collect()
}

/// Split a convex polygon by the plane `axis = at` into (kept side, other side).
/// Corners on the plane go to both. `whole` is the triangle it's a piece of:
/// corners on its edges are worked out from the full edge, as they will be for
/// the triangle on the other side of it.
fn split(
    poly: &[Vert],
    whole: &[Vert],
    axis: usize,
    at: f64,
    keep_above: bool,
) -> (Vec<Vert>, Vec<Vert>) {
    let side = |v: &Vert| {
        let d = v.p[axis] - at;
        let d = if d.abs() < EPS { 0.0 } else { d };
        if keep_above {
            d
        } else {
            -d
        }
    };
    if poly.iter().all(|v| side(v) >= 0.0) {
        return (poly.to_vec(), Vec::new());
    }
    if poly.iter().all(|v| side(v) <= 0.0) {
        return (Vec::new(), poly.to_vec());
    }
    let (mut inn, mut out) = (Vec::new(), Vec::new());
    for (i, a) in poly.iter().enumerate() {
        let b = &poly[(i + 1) % poly.len()];
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            inn.push(a.clone());
        }
        if da <= 0.0 {
            out.push(a.clone());
        }
        if da * db < 0.0 {
            let v = match (a.on & b.on).trailing_zeros() as usize {
                e if e < 3 => Vert {
                    on: 1 << e,
                    ..Vert::mix(&whole[e], &whole[(e + 1) % 3], axis, at)
                },
                _ => Vert::mix(a, b, axis, at),
            };
            inn.push(v.clone());
            out.push(v);
        }
    }
    (inn, out)
}

fn is_joint(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("joint") || n.contains("bone")
}

/// A place to a hundredth of a millimetre, to recognise the same corner in
/// triangles of different parts.
type Place = [i64; 3];

fn place(p: [f64; 3]) -> Place {
    p.map(|v| (v * 1e5).round() as i64)
}

/// The new corners put on edges of the model's triangles, by the edge's ends.
#[derive(Default)]
pub(crate) struct Seams {
    edges: HashMap<[Place; 2], Vec<[f64; 3]>>,
    /// The box around them all.
    lo: [f64; 3],
    hi: [f64; 3],
}

impl Seams {
    fn key(a: [f64; 3], b: [f64; 3]) -> [Place; 2] {
        let (a, b) = (place(a), place(b));
        if a < b {
            [a, b]
        } else {
            [b, a]
        }
    }

    fn add(&mut self, a: [f64; 3], b: [f64; 3], p: [f64; 3]) {
        if self.edges.is_empty() {
            (self.lo, self.hi) = (p, p);
        }
        for (k, v) in p.iter().enumerate() {
            self.lo[k] = self.lo[k].min(*v);
            self.hi[k] = self.hi[k].max(*v);
        }
        let l = self.edges.entry(Self::key(a, b)).or_default();
        if l.iter().all(|o| dist2(*o, p) > EPS * EPS) {
            l.push(p);
        }
    }

    fn on(&self, a: [f64; 3], b: [f64; 3]) -> &[[f64; 3]] {
        self.edges
            .get(&Self::key(a, b))
            .map_or(&[], |l| l.as_slice())
    }

    /// The triangle comes near any of the new corners.
    fn near(&self, t: &[[f64; 3]; 3]) -> bool {
        !self.edges.is_empty()
            && (0..3).all(|k| {
                let v = t.map(|p| p[k]);
                v[0].max(v[1]).max(v[2]) >= self.lo[k] - 1e-4
                    && v[0].min(v[1]).min(v[2]) <= self.hi[k] + 1e-4
            })
    }
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

/// A triangle the well cuts into.
pub(crate) struct CutTriangle {
    pub(crate) whole: [Vert; 3],
    /// What stays, as convex polygons.
    pub(crate) kept: Vec<Vec<Vert>>,
    /// What's taken out, a convex polygon.
    pub(crate) inside: Vec<Vert>,
}

/// Values added to a mesh by the cut, so that triangles meeting at a new corner
/// share it as the rest of the mesh does.
pub(crate) type Values = HashMap<(usize, Vec<u32>), u32>;

#[derive(Default)]
pub(crate) struct NewValues(BTreeMap<usize, Values>);

impl NewValues {
    pub(crate) fn of(&mut self, mesh: usize) -> &mut Values {
        self.0.entry(mesh).or_default()
    }
}

pub(crate) fn push_value(a: &mut RawAttr, ai: usize, vals: &[f32], new: &mut Values) -> u32 {
    *new.entry((ai, vals.iter().map(|v| v.to_bits()).collect()))
        .or_insert_with(|| a.push(vals))
}

/// The attributes a part uses, by their place in the mesh's list, and its index
/// list for each.
pub(crate) fn used_attrs(raw: &RawMesh, submesh: usize) -> (Vec<usize>, Vec<Vec<u32>>) {
    raw.attrs
        .iter()
        .enumerate()
        .filter_map(|(i, a)| Some((i, index_list(&raw.submeshes[submesh], a)?.clone())))
        .unzip()
}

/// The three corners of a triangle with all their values.
pub(crate) fn whole_triangle(
    raw: &RawMesh,
    used: &[usize],
    lists: &[Vec<u32>],
    ti: usize,
    t: &[[f64; 3]; 3],
) -> [Vert; 3] {
    [0, 1, 2].map(|c| {
        let ix: Vec<u32> = lists.iter().map(|l| l[ti * 3 + c]).collect();
        let mut a = Vec::new();
        for (ai, at) in raw.attrs.iter().enumerate() {
            match used.iter().position(|u| *u == ai) {
                Some(k) => {
                    let s = ix[k] as usize * at.num_comp;
                    a.extend_from_slice(&at.data[s..s + at.num_comp]);
                }
                None => a.extend(vec![0.0; at.num_comp]),
            }
        }
        Vert {
            p: t[c],
            a,
            ix: Some(ix),
            on: (1 << c) | (1 << ((c + 2) % 3)),
        }
    })
}

/// Cut the box from `lo` to `hi` out of every triangle of one part that reaches
/// into it, and note the new corners this puts on their edges. A well has no top:
/// its `hi` is infinite there.
///
/// The pieces are what a modeller would make: a cut right across the triangle at
/// each end of the well, then along its sides between those.
pub(crate) fn carve(
    raw: &RawMesh,
    submesh: usize,
    corners: &[[f64; 3]],
    lo: [f64; 3],
    hi: [f64; 3],
    seams: &mut Seams,
) -> BTreeMap<usize, CutTriangle> {
    let (used, lists) = used_attrs(raw, submesh);
    let mut done = BTreeMap::new();
    for (ti, t) in corners.as_chunks::<3>().0.iter().enumerate() {
        let max = |k: usize| t[0][k].max(t[1][k]).max(t[2][k]);
        let min = |k: usize| t[0][k].min(t[1][k]).min(t[2][k]);
        if max(0) <= lo[0] + EPS
            || min(0) >= hi[0] - EPS
            || max(1) <= lo[1] + EPS
            || min(1) >= hi[1] - EPS
            || max(2) <= lo[2] + EPS
            || min(2) >= hi[2] - EPS
        {
            continue;
        }
        let whole = whole_triangle(raw, &used, &lists, ti, t);
        let mut inside = whole.to_vec();
        let mut kept = Vec::new();
        let around = sides([lo[0], lo[1]], [hi[0], hi[1]]);
        for (axis, at, above) in around
            .into_iter()
            .chain([(2, lo[2], true), (2, hi[2], false)])
            .filter(|(_, at, _)| at.is_finite())
        {
            let (i, o) = split(&inside, &whole, axis, at, above);
            inside = i;
            if o.len() > 2 {
                kept.push(o);
            }
        }
        tidy(&mut inside);
        if inside.len() < 3 {
            // It only passed by a corner of the box.
            continue;
        }
        for v in kept.iter().flatten().chain(&inside) {
            if v.ix.is_none() && v.on != 0 {
                let e = v.on.trailing_zeros() as usize;
                seams.add(whole[e].p, whole[(e + 1) % 3].p, v.p);
            }
        }
        done.insert(
            ti,
            CutTriangle {
                whole,
                kept,
                inside,
            },
        );
    }
    done
}

/// Rewrite a part's triangles: the cut ones as their pieces, and those beside
/// them with the new corners on their shared edges, so no pinholes open there.
pub(crate) fn stitch(
    raw: &mut RawMesh,
    submesh: usize,
    corners: &[[f64; 3]],
    inv: &[f64; 16],
    carved: &BTreeMap<usize, CutTriangle>,
    seams: &Seams,
    new: &mut Values,
) {
    let (used, lists) = used_attrs(raw, submesh);
    let mut out: Vec<Vec<u32>> = lists.iter().map(|l| Vec::with_capacity(l.len())).collect();
    let mut changed = false;
    for (ti, t) in corners.as_chunks::<3>().0.iter().enumerate() {
        let cut = carved.get(&ti);
        let beside = cut.is_none()
            && seams.near(t)
            && (0..3).any(|e| !seams.on(t[e], t[(e + 1) % 3]).is_empty());
        if cut.is_none() && !beside {
            for (o, l) in out.iter_mut().zip(&lists) {
                o.extend_from_slice(&l[ti * 3..ti * 3 + 3]);
            }
            continue;
        }
        changed = true;
        let alone;
        let (whole, pieces, others): (_, &[Vec<Vert>], _) = match cut {
            Some(c) => {
                let all: Vec<&Vert> = c.kept.iter().flatten().chain(&c.inside).collect();
                (&c.whole, &c.kept, all)
            }
            None => {
                let whole = whole_triangle(raw, &used, &lists, ti, t);
                alone = (whole.clone(), [whole.to_vec()]);
                (&alone.0, &alone.1, Vec::new())
            }
        };
        let normal = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        for piece in pieces {
            let poly = with_seams(piece, whole, &others, seams);
            let points: Vec<[f64; 3]> = poly.iter().map(|v| v.p).collect();
            let faces = triangulate(&points, normal)
                .unwrap_or_else(|| (1..poly.len() - 1).map(|i| [0, i, i + 1]).collect());
            let ids: Vec<Vec<u32>> = poly
                .iter()
                .map(|v| store(raw, &used, v, inv, new))
                .collect();
            for i in faces.iter().flatten() {
                for (o, v) in out.iter_mut().zip(&ids[*i]) {
                    o.push(*v);
                }
            }
        }
    }
    if changed {
        raw.submeshes[submesh].indices = used
            .iter()
            .map(|u| raw.attrs[*u].name.clone())
            .zip(out)
            .collect();
    }
}

/// A piece of a triangle with every corner that others have on its edges.
pub(crate) fn with_seams(
    piece: &[Vert],
    whole: &[Vert; 3],
    others: &[&Vert],
    seams: &Seams,
) -> Vec<Vert> {
    let mut poly = Vec::with_capacity(piece.len());
    for (i, a) in piece.iter().enumerate() {
        let b = &piece[(i + 1) % piece.len()];
        poly.push(a.clone());
        let (from, d) = (a.p, sub(b.p, a.p));
        let long = dot(d, d);
        if long < EPS * EPS {
            continue;
        }
        let on = a.on & b.on;
        let mut extra: Vec<(f64, Vert)> = Vec::new();
        let mut add = |v: Vert| {
            let t = dot(sub(v.p, from), d) / long;
            let ends = dist2(v.p, a.p).min(dist2(v.p, b.p));
            if t > 0.0
                && t < 1.0
                && ends > EPS * EPS
                && extra.iter().all(|(_, o)| dist2(o.p, v.p) > EPS * EPS)
            {
                extra.push((t, v));
            }
        };
        if on != 0 {
            let e = on.trailing_zeros() as usize;
            let (p, q) = (&whole[e], &whole[(e + 1) % 3]);
            for s in seams.on(p.p, q.p) {
                add(Vert::between(p, q, *s, on));
            }
        } else {
            for v in others {
                let c = cross(sub(v.p, from), d);
                if dot(c, c) < long * 1e-14 {
                    add((*v).clone());
                }
            }
        }
        extra.sort_by(|a, b| a.0.total_cmp(&b.0));
        poly.extend(extra.into_iter().map(|(_, v)| v));
    }
    poly
}

/// Drop corners that repeat the one before.
fn tidy(poly: &mut Vec<Vert>) {
    let near = |a: &Vert, b: &Vert| (0..3).all(|k| (a.p[k] - b.p[k]).abs() < EPS);
    poly.dedup_by(|b, a| near(a, b));
    while poly.len() > 1 && near(&poly[0], &poly[poly.len() - 1]) {
        poly.pop();
    }
}

/// Divide a flat outline into triangles that are as far from slivers as its
/// corners allow. It needn't be convex, and may have corners along its straight
/// edges. `normal` is the side it runs anticlockwise on. None if it can't be
/// done, or has so many corners that it would take too long.
pub(crate) fn triangulate(p: &[[f64; 3]], normal: [f64; 3]) -> Option<Vec<[usize; 3]>> {
    const MOST: usize = 260;
    let n = p.len();
    if !(3..=MOST).contains(&n) {
        return None;
    }
    let up = unit(normal);
    // How thin a triangle is; none if it has no area or is the wrong way round.
    // When every triangle runs the right way they can't overlap or stick out.
    let thin = |a: usize, b: usize, c: usize| {
        let area = dot(cross(sub(p[b], p[a]), sub(p[c], p[a])), up);
        let long = dist2(p[a], p[b])
            .max(dist2(p[b], p[c]))
            .max(dist2(p[c], p[a]));
        (area > 1e-13 && area > long * 1e-9).then_some(long / area)
    };
    if n == 3 {
        return Some(thin(0, 1, 2).map(|_| [0, 1, 2]).into_iter().collect());
    }
    // The best way to fill corners i..=j, built up from the shortest stretches.
    let mut best = vec![(0.0f64, 0usize); n * n];
    for span in 2..n {
        for i in 0..n - span {
            let j = i + span;
            let mut b = (f64::INFINITY, 0);
            for k in i + 1..j {
                let sum = best[i * n + k].0 + best[k * n + j].0;
                if sum < b.0 {
                    if let Some(t) = thin(i, k, j) {
                        if sum + t < b.0 {
                            b = (sum + t, k);
                        }
                    }
                }
            }
            best[i * n + j] = b;
        }
    }
    if !best[n - 1].0.is_finite() {
        return None;
    }
    let mut faces = Vec::with_capacity(n - 2);
    let mut todo = vec![(0, n - 1)];
    while let Some((i, j)) = todo.pop() {
        if j - i > 1 {
            let k = best[i * n + j].1;
            faces.push([i, k, j]);
            todo.extend([(i, k), (k, j)]);
        }
    }
    Some(faces)
}

/// The attribute indices of a corner, adding its values to the mesh if it's new.
fn store(
    raw: &mut RawMesh,
    used: &[usize],
    v: &Vert,
    inv: &[f64; 16],
    new: &mut Values,
) -> Vec<u32> {
    if let Some(ix) = &v.ix {
        return ix.clone();
    }
    let mut off = 0;
    let mut ids = Vec::with_capacity(used.len());
    for (ai, a) in raw.attrs.iter_mut().enumerate() {
        let mut vals = v.a[off..off + a.num_comp].to_vec();
        off += a.num_comp;
        if !used.contains(&ai) {
            continue;
        }
        if a.name == "position" {
            // The same sum as for the walls, so they meet to the last bit.
            vals = apply(inv, v.p, 1.0).map(|v| v as f32).to_vec();
        }
        if (a.name == "normal" || a.name == "tangent") && a.num_comp >= 3 {
            let n = unit([vals[0], vals[1], vals[2]].map(f64::from));
            for k in 0..3 {
                vals[k] = n[k] as f32;
            }
            if let Some(w) = vals.get_mut(3) {
                *w = if *w < 0.0 { -1.0 } else { 1.0 };
            }
        }
        ids.push(push_value(a, ai, &vals, new));
    }
    ids
}

// ---- Walls and floor ----

/// Part of the cut edge along one side of the outline.
#[derive(Debug, Clone)]
struct RimSegment {
    side: usize,
    /// Which picked part it belongs to.
    pick: usize,
    a: Vert,
    b: Vert,
}

fn rim_segments(poly: &[Vert], well: &Well, pick: usize, out: &mut Vec<RimSegment>) {
    for (side, (axis, at, _)) in sides(well.lo(), well.hi()).into_iter().enumerate() {
        let along = 1 - axis;
        for (i, a) in poly.iter().enumerate() {
            let b = &poly[(i + 1) % poly.len()];
            let on = |v: &Vert| (v.p[axis] - at).abs() < EPS * 2.0;
            if !on(a) || !on(b) || (a.p[along] - b.p[along]).abs() < EPS {
                continue;
            }
            let (a, b) = if a.p[along] < b.p[along] {
                (a, b)
            } else {
                (b, a)
            };
            out.push(RimSegment {
                side,
                pick,
                a: a.clone(),
                b: b.clone(),
            });
        }
    }
}

/// A corner of a wall or the floor, in model space.
#[derive(Debug, Clone)]
struct WellVert {
    p: [f64; 3],
    n: [f64; 3],
    t: [f64; 3],
    uv: Option<[f64; 2]>,
    /// The values of the roof corner this one continues.
    like: Option<Vec<f32>>,
}

type Face = (usize, [WellVert; 3]);

/// One wall in one piece, given its top edge from low to high along the side.
/// Returns its bottom corners and its triangles.
#[allow(clippy::type_complexity)]
fn wall_piece(
    top: &[(usize, WellVert)],
    along: usize,
    floor: f64,
    low: &dyn Fn(&WellVert) -> WellVert,
) -> Option<([[f64; 2]; 2], Vec<Face>)> {
    let (pick, first) = top.first()?;
    let (_, last) = top.last()?;
    // Along the floor, then back over the top. Facing the wall from the side
    // where that runs anticlockwise.
    let mut round = vec![low(first), low(last)];
    for (_, v) in top.iter().rev() {
        let old = &round[round.len() - 1];
        if dist2(old.p, v.p) > EPS * EPS && v.p[2] > floor + EPS {
            round.push(v.clone());
        }
    }
    let feet = [first, last].map(|v| [v.p[0], v.p[1]]);
    let points: Vec<[f64; 3]> = round.iter().map(|v| v.p).collect();
    let normal = if along == 0 {
        [0.0, -1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let faces = triangulate(&points, normal)?;
    Some((
        feet,
        faces
            .into_iter()
            .map(|f| (*pick, f.map(|i| round[i].clone())))
            .collect(),
    ))
}

/// Walls in upright strips, for tops with too many corners for [`wall_piece`].
fn wall_strips(
    top: &[(usize, WellVert)],
    low: &dyn Fn(&WellVert) -> WellVert,
) -> (Vec<[f64; 2]>, Vec<Face>) {
    let (mut feet, mut faces) = (Vec::new(), Vec::new());
    for pair in top.as_chunks::<2>().0 {
        let [(pick, d), (_, c)] = pair;
        let (a, b) = (low(d), low(c));
        feet.extend([[a.p[0], a.p[1]], [b.p[0], b.p[1]]]);
        faces.push((*pick, [a.clone(), b, c.clone()]));
        faces.push((*pick, [a, c.clone(), d.clone()]));
    }
    (feet, faces)
}

/// Walls from the cut edge to the floor. Returns the length of outline that has
/// no edge above the floor, and where each side's walls stand on the floor.
fn build_walls(
    rim: &[RimSegment],
    well: &Well,
    floor: f64,
    finish: Finish,
    out: &mut Vec<(usize, [WellVert; 3])>,
) -> (f64, [Vec<[f64; 2]>; 4]) {
    let layout = Layout::new(well);
    let (lo, hi) = (well.lo(), well.hi());
    let mut open = 0.0;
    let mut feet: [Vec<[f64; 2]>; 4] = Default::default();
    for (side, (axis, at, above)) in sides(lo, hi).into_iter().enumerate() {
        let along = 1 - axis;
        let segs: Vec<&RimSegment> = rim.iter().filter(|s| s.side == side).collect();
        let mut stops = vec![lo[along], hi[along]];
        let z_at = |s: &RimSegment, x: f64| {
            let (a, b) = (s.a.p, s.b.p);
            a[2] + (b[2] - a[2]) * ((x - a[along]) / (b[along] - a[along])).clamp(0.0, 1.0)
        };
        for (i, s) in segs.iter().enumerate() {
            stops.push(s.a.p[along]);
            stops.push(s.b.p[along]);
            for o in &segs[i + 1..] {
                // Two surfaces crossing on this side: the higher one changes there.
                let from = s.a.p[along].max(o.a.p[along]);
                let to = s.b.p[along].min(o.b.p[along]);
                if to - from < EPS {
                    continue;
                }
                let d0 = z_at(s, from) - z_at(o, from);
                let d1 = z_at(s, to) - z_at(o, to);
                if d0 * d1 < 0.0 {
                    stops.push(from + (to - from) * d0 / (d0 - d1));
                }
            }
        }
        stops.sort_by(f64::total_cmp);
        stops.dedup_by(|b, a| *b - *a < EPS * 4.0);
        let mut n = [0.0; 3];
        n[axis] = if above { 1.0 } else { -1.0 };
        let mut t = [0.0; 3];
        t[along] = 1.0;
        // One wall panel per piece of edge: neighbouring stretches under the same
        // piece are joined, so walls, roof and floor share all their corners.
        let mut panels: Vec<(f64, f64, Option<&RimSegment>)> = Vec::new();
        for w in stops.windows(2) {
            let mid = (w[0] + w[1]) / 2.0;
            let top = segs
                .iter()
                .copied()
                .filter(|s| s.a.p[along] <= mid && mid <= s.b.p[along])
                .max_by(|a, b| z_at(a, mid).total_cmp(&z_at(b, mid)))
                .filter(|s| z_at(s, mid) > floor + EPS);
            match panels.last_mut() {
                Some(p) if p.2.map(std::ptr::from_ref) == top.map(std::ptr::from_ref) => {
                    p.1 = w[1];
                }
                _ => panels.push((w[0], w[1], top)),
            }
        }
        // With a texture of its own a wall is one flat piece from corner to corner,
        // and only its top follows the roof. In the roof's material every stretch
        // carries the colours above it down to the floor.
        let one_piece = matches!(finish, Finish::Own(_));
        let mut outline: Vec<(usize, WellVert)> = Vec::new();
        for (x0, x1, top) in panels.into_iter().chain([(hi[along], hi[along], None)]) {
            let Some(s) = top else {
                open += x1 - x0;
                let top = std::mem::take(&mut outline);
                let low = |v: &WellVert| WellVert {
                    p: [v.p[0], v.p[1], floor],
                    uv: Some(layout.wall(side, v.p[along] - lo[along], 0.0)),
                    ..v.clone()
                };
                if let Some((ends, faces)) = wall_piece(&top, along, floor, &low) {
                    feet[side].extend(ends);
                    out.extend(faces);
                } else {
                    let (ends, faces) = wall_strips(&top, &low);
                    feet[side].extend(ends);
                    out.extend(faces);
                }
                continue;
            };
            // The edge's own corners where the panel ends at one.
            let edge = |x: f64| {
                [&s.a, &s.b]
                    .into_iter()
                    .find(|v| (v.p[along] - x).abs() < EPS * 10.0)
                    .cloned()
                    .unwrap_or_else(|| Vert::mix(&s.a, &s.b, along, x))
            };
            let vert = |v: &Vert, z: f64| {
                let mut p = v.p;
                p[axis] = at;
                p[2] = z;
                WellVert {
                    p,
                    n,
                    t,
                    uv: matches!(finish, Finish::Own(_))
                        .then(|| layout.wall(side, p[along] - lo[along], z - floor)),
                    like: matches!(finish, Finish::Roof).then(|| v.a.clone()),
                }
            };
            let (e0, e1) = (edge(x0), edge(x1));
            let (z0, z1) = (e0.p[2].max(floor), e1.p[2].max(floor));
            let (a, b) = (vert(&e0, floor), vert(&e1, floor));
            let (c, d) = (vert(&e1, z1), vert(&e0, z0));
            if one_piece {
                outline.extend([(s.pick, d), (s.pick, c)]);
                continue;
            }
            feet[side].extend([[a.p[0], a.p[1]], [b.p[0], b.p[1]]]);
            if z1 - floor > EPS {
                out.push((s.pick, [a.clone(), b, c.clone()]));
            }
            if z0 - floor > EPS {
                out.push((s.pick, [a, c, d]));
            }
        }
    }
    (open, feet)
}

#[allow(clippy::too_many_arguments)]
fn build_floor(
    cut_out: &[(Vec<Vert>, usize)],
    rim: &[RimSegment],
    feet: &[Vec<[f64; 2]>; 4],
    well: &Well,
    floor: f64,
    finish: Finish,
    main: usize,
    out: &mut Vec<(usize, [WellVert; 3])>,
) {
    let (lo, hi) = (well.lo(), well.hi());
    let layout = Layout::new(well);
    // Its corners are the well's and those of any wall that stands on it.
    let plate = |z: f64, like: Option<Vec<f32>>| {
        let v = |p: [f64; 2]| WellVert {
            p: [p[0], p[1], z],
            n: [0.0, 0.0, 1.0],
            t: [1.0, 0.0, 0.0],
            uv: like
                .is_none()
                .then(|| layout.floor(p[0] - lo[0], p[1] - lo[1])),
            like: like.clone(),
        };
        // Anticlockwise: along -y, +x, +y and -x.
        let mut round: Vec<[f64; 2]> = Vec::new();
        for (side, corner, k, up) in [
            (2, [lo[0], lo[1]], 0, true),
            (1, [hi[0], lo[1]], 1, true),
            (3, [hi[0], hi[1]], 0, false),
            (0, [lo[0], hi[1]], 1, false),
        ] {
            let mut f = feet[side].clone();
            f.sort_by(|a, b| a[k].total_cmp(&b[k]));
            if !up {
                f.reverse();
            }
            round.push(corner);
            round.extend(f);
        }
        round.dedup_by(|b, a| (a[0] - b[0]).abs() < EPS && (a[1] - b[1]).abs() < EPS);
        round.pop_if(|p| (p[0] - lo[0]).abs() < EPS && (p[1] - lo[1]).abs() < EPS);
        let n = round.len();
        let points: Vec<[f64; 3]> = round.iter().map(|p| [p[0], p[1], z]).collect();
        match triangulate(&points, [0.0, 0.0, 1.0]) {
            Some(f) => f.into_iter().map(|f| f.map(|i| v(round[i]))).collect(),
            // Very many: a fan from the middle.
            None => (0..n)
                .map(|i| [v([well.x, well.y]), v(round[i]), v(round[(i + 1) % n])])
                .collect::<Vec<_>>(),
        }
    };
    if let Finish::Own(_) = finish {
        out.extend(plate(floor, None).into_iter().map(|t| (main, t)));
        return;
    }
    // The roof's material: lay the piece of roof that was cut out on the floor.
    // Where surfaces lie over one another (a roof and the ceiling under it) only
    // the top one is used.
    let flat_area = |p: &[Vert]| {
        (1..p.len() - 1)
            .map(|i| {
                let (u, v) = (sub(p[i].p, p[0].p), sub(p[i + 1].p, p[0].p));
                (u[0] * v[1] - u[1] * v[0]) / 2.0
            })
            .sum::<f64>()
            .abs()
    };
    let tris: Vec<[[f64; 3]; 3]> = cut_out
        .iter()
        .flat_map(|(p, _)| (1..p.len() - 1).map(|i| [p[0].p, p[i].p, p[i + 1].p]))
        .collect();
    // Sorted into squares seen from above, so each piece is only compared with
    // the few that can be over it.
    const SQUARES: usize = 48;
    let square = |v: f64, k: usize| {
        let f = (v - lo[k]) / (hi[k] - lo[k]) * SQUARES as f64;
        (f.max(0.0) as usize).min(SQUARES - 1)
    };
    let mut over: Vec<Vec<usize>> = vec![Vec::new(); SQUARES * SQUARES];
    for (i, t) in tris.iter().enumerate() {
        let range = |k: usize| {
            let v = t.map(|p| p[k]);
            square(v[0].min(v[1]).min(v[2]), k)..=square(v[0].max(v[1]).max(v[2]), k)
        };
        for x in range(0) {
            for y in range(1) {
                over[x * SQUARES + y].push(i);
            }
        }
    }
    let covered = |c: [f64; 3]| {
        over[square(c[0], 0) * SQUARES + square(c[1], 1)]
            .iter()
            .any(|i| height_at(&tris[*i], [c[0], c[1]]).is_some_and(|z| z > c[2] + 1e-4))
    };
    let mut area = 0.0;
    for (poly, pick) in cut_out {
        let a = flat_area(poly);
        if a < 1e-9 {
            continue;
        }
        let k = poly.len() as f64;
        let centre = [0, 1, 2].map(|i| poly.iter().map(|v| v.p[i]).sum::<f64>() / k);
        if covered(centre) {
            continue;
        }
        area += a;
        let v = |v: &Vert| WellVert {
            p: [v.p[0], v.p[1], floor],
            n: [0.0, 0.0, 1.0],
            t: [1.0, 0.0, 0.0],
            uv: None,
            like: Some(v.a.clone()),
        };
        for i in 1..poly.len() - 1 {
            out.push((*pick, [v(&poly[0]), v(&poly[i]), v(&poly[i + 1])]));
        }
    }
    if area < well.length * well.width * 0.999 {
        // Holes in it: something plain just underneath, in a colour of the edge.
        if let Some(s) = rim.iter().find(|s| s.pick == main).or(rim.first()) {
            out.extend(
                plate(floor - 0.004, Some(s.a.a.clone()))
                    .into_iter()
                    .map(|t| (s.pick, t)),
            );
        }
    }
}

/// +1 if the part's triangles run anticlockwise seen from the side their
/// normals point to, -1 if clockwise. New faces follow the same rule, or the
/// game would draw them inside out.
fn facing(m: &NodeMesh, submesh: usize) -> f64 {
    let raw = &m.raw;
    let (Some(pa), Some(na)) = (raw.attr("position"), raw.attr("normal")) else {
        return 1.0;
    };
    let s = &raw.submeshes[submesh];
    let (Some(p), Some(n)) = (index_list(s, pa), index_list(s, na)) else {
        return 1.0;
    };
    if na.num_comp != 3 {
        return 1.0;
    }
    let at = |d: &[f32], i: u32| {
        let i = i as usize * 3;
        [d[i], d[i + 1], d[i + 2]].map(f64::from)
    };
    let mut sum = 0.0;
    for (p, n) in p.as_chunks::<3>().0.iter().zip(n.as_chunks::<3>().0) {
        let [a, b, c] = p.map(|i| at(&pa.data, i));
        sum += dot(cross(sub(b, a), sub(c, a)), at(&na.data, n[0])).signum();
    }
    if sum < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// Add one wall or floor triangle to a sub-mesh, moved into the mesh's own space.
fn add_face(
    raw: &mut RawMesh,
    submesh: usize,
    f: &[WellVert; 3],
    world: &[f64; 16],
    facing: f64,
    new: &mut Values,
) {
    let Some(inv) = invert(world) else { return };
    let local = f.each_ref().map(|v| apply(&inv, v.p, 1.0));
    // Normals go the other way round through a matrix: transpose of `world`.
    let n = unit([0, 1, 2].map(|k| {
        world[k * 4] * f[0].n[0] + world[k * 4 + 1] * f[0].n[1] + world[k * 4 + 2] * f[0].n[2]
    }));
    let t = unit(apply(&inv, f[0].t, 0.0));
    let turn = dot(cross(sub(local[1], local[0]), sub(local[2], local[0])), n) * facing;
    let order = if turn < 0.0 { [0, 2, 1] } else { [0, 1, 2] };
    let uv = uv_attr(raw);
    let mut ids: Vec<Vec<u32>> = vec![Vec::with_capacity(3); raw.attrs.len()];
    for i in order {
        let v = &f[i];
        let mut off = 0;
        for (ai, a) in raw.attrs.iter_mut().enumerate() {
            let k = a.num_comp;
            let mut vals = match &v.like {
                Some(l) => l[off..off + k].to_vec(),
                None => vec![
                    if a.name.to_ascii_lowercase().contains("col") {
                        1.0
                    } else {
                        0.0
                    };
                    k
                ],
            };
            off += k;
            let mut put = |s: &[f64]| {
                for (d, s) in vals.iter_mut().zip(s) {
                    *d = *s as f32;
                }
            };
            match a.name.as_str() {
                "position" => put(&local[i]),
                "normal" => put(&n),
                "tangent" => put(&[t[0], t[1], t[2], 1.0]),
                _ if Some(ai) == uv => {
                    if let Some(uv) = v.uv {
                        put(&uv);
                    }
                }
                _ => {}
            }
            ids[ai].push(push_value(a, ai, &vals, new));
        }
    }
    let names: Vec<String> = raw.attrs.iter().map(|a| a.name.clone()).collect();
    let s = &mut raw.submeshes[submesh];
    for (name, ids) in names.iter().zip(ids) {
        if let Some(l) = s.get_mut(name) {
            l.extend(ids);
        }
    }
}

// ---- The well's own texture ----

/// Where the floor and walls sit on the well's own texture. The floor is on top,
/// then the two long walls, then the two short ones side by side; everything is
/// to scale, with the walls' feet at the bottom of their strips.
#[derive(Debug, Clone, Copy)]
struct Layout {
    size: [u32; 2],
    /// Pixels per metre.
    scale: f64,
    length: f64,
    width: f64,
    wall: f64,
}

/// Pixels kept free round each piece, so mipmaps don't mix neighbours.
const PAD: f64 = 8.0;

impl Layout {
    fn new(w: &Well) -> Layout {
        // A curved roof's middle stands a little higher than its measured height.
        let wall = w.depth * 1.15 + 0.02;
        let across = w.length.max(2.0 * w.width);
        let down = w.width + 3.0 * wall;
        let side = |m: f64| ((m * 200.0) as u32).next_power_of_two().clamp(256, 1024);
        let size = [side(across), side(down)];
        let scale =
            ((size[0] as f64 - 3.0 * PAD) / across).min((size[1] as f64 - 5.0 * PAD) / down);
        Layout {
            size,
            scale,
            length: w.length,
            width: w.width,
            wall,
        }
    }

    /// Top-left corner (pixels) and size (metres) of a piece: 0 to 3 are the
    /// walls in the order of [`sides`], 4 the floor.
    fn piece(&self, i: usize) -> ([f64; 2], [f64; 2]) {
        let (floor_h, wall_h) = (self.width * self.scale + PAD, self.wall * self.scale + PAD);
        let y = PAD + floor_h;
        match i {
            2 => ([PAD, y], [self.length, self.wall]),
            3 => ([PAD, y + wall_h], [self.length, self.wall]),
            0 => ([PAD, y + 2.0 * wall_h], [self.width, self.wall]),
            1 => (
                [2.0 * PAD + self.width * self.scale, y + 2.0 * wall_h],
                [self.width, self.wall],
            ),
            _ => ([PAD, PAD], [self.length, self.width]),
        }
    }

    fn uv(&self, piece: usize, x: f64, y: f64) -> [f64; 2] {
        let (at, size) = self.piece(piece);
        [
            (at[0] + x.clamp(0.0, size[0]) * self.scale) / self.size[0] as f64,
            (at[1] + y.clamp(0.0, size[1]) * self.scale) / self.size[1] as f64,
        ]
    }

    fn wall(&self, side: usize, along: f64, up: f64) -> [f64; 2] {
        self.uv(side, along, self.wall - up)
    }

    fn floor(&self, x: f64, y: f64) -> [f64; 2] {
        self.uv(4, x, y)
    }
}

/// The well's own textures, by the material map they are for.
#[derive(Debug, Clone)]
pub struct WellTextures {
    pub colour: Rgba,
    pub normal: Rgba,
    pub metal_gloss_ao: Rgba,
    /// All black: no recolouring, dirt or rust.
    pub cblend: Rgba,
}

pub(crate) fn plain(size: [u32; 2], px: [u8; 4]) -> Rgba {
    Rgba {
        width: size[0],
        height: size[1],
        pixels: px.repeat((size[0] * size[1]) as usize),
    }
}

/// Draw the well's textures: a plain painted box with sheet seams, darker
/// towards the corners. Meant as a starting point to paint over.
pub fn draw_textures(well: &Well, colour: [u8; 3]) -> WellTextures {
    let l = Layout::new(well);
    let [r, g, b] = colour;
    let mut out = WellTextures {
        colour: plain(l.size, [r, g, b, 255]),
        normal: plain(l.size, [128, 128, 255, 255]),
        metal_gloss_ao: plain(l.size, [0, 90, 255, 255]),
        cblend: plain(l.size, [0, 0, 0, 255]),
    };
    for piece in 0..5 {
        let (at, size) = l.piece(piece);
        let is_wall = piece < 4;
        let sheets = (size[0] / 0.8).round().max(1.0);
        let sheet = size[0] / sheets;
        let (w, h) = ((size[0] * l.scale) as u32, (size[1] * l.scale) as u32);
        for py in 0..h {
            for px in 0..w {
                let (x, y) = ((px as f64 + 0.5) / l.scale, (py as f64 + 0.5) / l.scale);
                // Distance to the nearest corner the box makes with another side.
                let ends = x.min(size[0] - x);
                let other = if is_wall {
                    size[1] - y
                } else {
                    y.min(size[1] - y)
                };
                let shade = 1.0 - 0.30 * (-ends / 0.10).exp() - 0.35 * (-other / 0.12).exp();
                let seam = (x - (x / sheet).round() * sheet).abs();
                let inner = x > sheet / 2.0 && x < size[0] - sheet / 2.0;
                let line = if inner && seam < 0.006 { 0.62 } else { 1.0 };
                let i = (((at[1] as u32 + py) * l.size[0] + at[0] as u32 + px) * 4) as usize;
                for (k, c) in colour.iter().enumerate() {
                    out.colour.pixels[i + k] = (*c as f64 * shade.max(0.25) * line).round() as u8;
                }
                out.metal_gloss_ao.pixels[i + 2] = (255.0 * shade.max(0.25)).round() as u8;
            }
        }
    }
    out
}

// ---- Preview ----

/// A part of the model as the preview draws it: corners in model space.
#[derive(Debug, Clone, Default)]
pub struct DrawnPart {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
}

/// One sub-mesh of a (cut) mesh, placed where its node puts it.
pub fn drawn(node: &NodeMesh, raw: &RawMesh, submesh: usize) -> DrawnPart {
    let mut out = DrawnPart::default();
    let Some(s) = raw.submeshes.get(submesh) else {
        return out;
    };
    let f32s = |p: [f64; 3]| p.map(|v| v as f32);
    let items = |a: Option<&RawAttr>, n: usize| -> Vec<[f64; 3]> {
        let Some((a, l)) = a
            .filter(|a| a.num_comp >= n)
            .and_then(|a| Some((a, index_list(s, a)?)))
        else {
            return Vec::new();
        };
        l.iter()
            .map(|i| {
                let i = *i as usize * a.num_comp;
                let mut v = [0.0; 3];
                for (d, s) in v.iter_mut().zip(&a.data[i..i + n]) {
                    *d = *s as f64;
                }
                v
            })
            .collect()
    };
    out.positions = items(raw.attr("position"), 3)
        .into_iter()
        .map(|p| f32s(apply(&node.world, p, 1.0)))
        .collect();
    out.normals = items(raw.attr("normal"), 3)
        .into_iter()
        .map(|p| f32s(unit(apply(&node.world, p, 0.0))))
        .collect();
    out.uvs = items(uv_attr(raw).map(|i| &raw.attrs[i]), 2)
        .into_iter()
        .map(|p| [p[0] as f32, p[1] as f32])
        .collect();
    out
}

// ---- Files ----

/// Everything that cutting the well writes.
#[derive(Debug, Clone, Default)]
pub struct WellPlan {
    /// New files (none of them exists yet).
    pub files: Vec<(PathBuf, Vec<u8>)>,
    /// The `.mdl` with the cut meshes in place of the old ones.
    pub mdl_text: String,
    pub cut_lods: Vec<usize>,
    pub notes: Vec<String>,
}

/// What to cut, as set in the window.
#[derive(Debug, Clone)]
pub struct Request {
    pub well: Well,
    pub choices: BTreeMap<PartKey, bool>,
    pub finish: Finish,
    /// The LOD the well was placed in; its floor height is used in all of them.
    pub lod: usize,
    pub every_lod: bool,
}

/// A file name in the model's folder that nothing uses yet, for `make(n)`.
pub(crate) fn free_name(dir: &Path, make: impl Fn(usize) -> Vec<String>) -> usize {
    (1..)
        .find(|n| make(*n).iter().all(|f| !dir.join(f).exists()))
        .expect("some number is free")
}

/// A model's name as the start of a file name that TPF3's mod upload takes: only
/// lowercase letters, digits and `_`, and short.
pub(crate) fn short_stem(name: &str) -> String {
    const LONGEST: usize = 16;
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.truncate(LONGEST);
    let out = out.trim_end_matches('_');
    if out.is_empty() {
        "model".into()
    } else {
        out.into()
    }
}

/// Work out every file for the well. Nothing is written.
///
/// `model.at` must be a file of the open mod. New files go in `msh/`, `mat/` and
/// `mat/tex/` next to the `.mdl`.
pub fn plan(
    ws: &Workspace,
    model: &ModelLocation,
    mdl: &Mdl,
    cm: &CutModel,
    req: &Request,
) -> Result<WellPlan, String> {
    let at = model
        .at
        .as_ref()
        .filter(|a| ws.is_current(&a.scope))
        .ok_or("This model isn't in the open mod, so nothing can be saved beside it.")?;
    let at = Resolved {
        scope: Scope::Current,
        content_path: at.content_path.clone(),
    };
    let dir = model.file.parent().ok_or("The model has no folder.")?;
    let folder = at.content_path.rsplit_once('/').map_or("", |(d, _)| d);
    let content = |rel: &str| Resolved {
        scope: Scope::Current,
        content_path: if folder.is_empty() {
            rel.to_string()
        } else {
            format!("{folder}/{rel}")
        },
    };
    let stem = short_stem(
        &model
            .file
            .file_stem()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default(),
    );
    let main = cm.survey(req.lod, &req.well, &req.choices, None)?;

    let mut out = WellPlan::default();
    let lods: Vec<usize> = if req.every_lod {
        (0..cm.lods.len()).collect()
    } else {
        vec![req.lod]
    };
    // The cut meshes, each once: LODs often share a mesh.
    let mut meshes: Vec<RawMesh> = Vec::new();
    let mut uses: Vec<(usize, usize, usize, bool)> = Vec::new();
    for lod in lods {
        let cut = cm
            .survey(lod, &req.well, &req.choices, Some(main.floor_z))
            .and_then(|s| cm.cut(lod, &req.well, &s, req.finish));
        let cut = match cut {
            Ok(c) => c,
            Err(e) if lod != req.lod => {
                out.notes.push(format!("LOD {lod} is left as it was: {e}"));
                continue;
            }
            Err(e) => return Err(e),
        };
        for (mi, raw) in cut.meshes {
            let id = meshes.iter().position(|m| *m == raw).unwrap_or_else(|| {
                meshes.push(raw);
                meshes.len() - 1
            });
            uses.push((lod, cm.lods[lod][mi].node, id, cut.host == Some(mi)));
        }
        out.cut_lods.push(lod);
    }

    let suffix = |n: usize| {
        if n == 1 {
            String::new()
        } else {
            n.to_string()
        }
    };
    let mesh_name = |n: usize, i: usize| format!("msh/{stem}_panwell{}_{i}.msh", suffix(n));
    let mat_name = |n: usize| format!("mat/{stem}_panwell{}.mtl", suffix(n));
    let n = free_name(dir, |n| {
        let mut v = vec![mat_name(n), mesh_name(n, 0)];
        v.extend((1..meshes.len()).map(|i| mesh_name(n, i)));
        v
    });
    for (i, m) in meshes.iter().enumerate() {
        m.check().map_err(|e| format!("The cut mesh came out wrong ({e}). Nothing was written; please send me the crash log."))?;
        let (text, blob) = m.write();
        let f = dir.join(mesh_name(n, i));
        out.files
            .push((PathBuf::from(msh::blob_path(&f.to_string_lossy())), blob));
        out.files.push((f, text.into_bytes()));
    }
    let mut new_material = None;
    if let Finish::Own(colour) = req.finish {
        let mat = mat_name(n);
        let host = &cm.lods[req.lod][main.candidates[main.main].mesh];
        let (text, note) = own_material(
            ws,
            model,
            host,
            main.candidates[main.main].submesh,
            &content(&mat),
            &format!("tex/{stem}_panwell{}", suffix(n)),
        );
        out.notes.extend(note);
        let tex = draw_textures(&req.well, colour);
        let maps = [
            ("alb", tex.colour),
            ("nrm", tex.normal),
            ("mga", tex.metal_gloss_ao),
            ("cblend", tex.cblend),
        ];
        for (name, img) in maps {
            let file = format!("tex/{stem}_panwell{}_{}", suffix(n), texture_file(name));
            if text.contains(&file) {
                out.files
                    .push((dir.join("mat").join(file), encode(name, &img)));
            }
        }
        out.files.push((dir.join(&mat), text.into_bytes()));
        new_material = Some(reference_to(&at, &content(&mat)));
    }
    let edits: Vec<NodeMeshEdit> = uses
        .into_iter()
        .map(|(lod, node, id, host)| NodeMeshEdit {
            lod,
            node,
            mesh: reference_to(&at, &content(&mesh_name(n, id))),
            add_material: new_material.clone().filter(|_| host),
        })
        .collect();
    out.mdl_text = mdl_edit::set_node_meshes(mdl, &edits).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The well's `.mtl`: the roof's own material with every texture swapped for the
/// well's, so it has the shape the game already accepts for this vehicle. Falls
/// back to a plain material when the roof's needs things the well hasn't got.
pub(crate) fn own_material(
    ws: &Workspace,
    model: &ModelLocation,
    host: &NodeMesh,
    submesh: usize,
    to: &Resolved,
    tex: &str,
) -> (String, Option<String>) {
    let ours = |map: &str| {
        Some(match map {
            "map_albedo_opacity" | "map_albedo" => "alb",
            "map_normal" => "nrm",
            "map_metal_gloss_ao" => "mga",
            "map_cblend_dirt_rust" | "map_cblend" => "cblend",
            _ => return None,
        })
    };
    let from_roof = || -> Option<String> {
        let written = host.materials.get(submesh)?;
        let file = scene::find_ref(ws, &model.file, model.at.as_ref(), written).ok()?;
        let from = ws.resolve_file(&file)?;
        let m = Mtl::parse(std::fs::read_to_string(&file).ok()?).ok()?;
        let kind = m.material_type()?;
        if !kind.starts_with("PHYSICAL") || mtl::type_needs_uv1(kind) || kind.contains("LIGHT") {
            return None;
        }
        let maps = m.textures();
        // TPF2-style materials look textures up elsewhere: don't build on those.
        if maps.iter().any(|t| t.sampler.is_empty())
            || !maps.iter().any(|t| ours(&t.map) == Some("alb"))
        {
            return None;
        }
        m.rewrite_textures(|t| {
            if let Some(name) = ours(&t.map) {
                return Some(format!("{tex}_{}", texture_file(name)));
            }
            // Anything else keeps pointing at the file it used.
            let target = ResPath::parse(&t.path)
                .ok()?
                .resolve(&from.content_path, &from.scope);
            match ws.locate(&target) {
                Location::Found(_) => Some(reference_to(to, &target)),
                _ => None,
            }
        })
        .ok()
    };
    if let Some(t) = from_roof() {
        return (t, None);
    }
    (
        plain_material(tex),
        Some("The roof's material couldn't be used as a pattern, so the recess has a plain PHYSICAL material.".into()),
    )
}

/// `alb.dds` and so on. The game wants `.dds` for models. A flat normal map stays a
/// `.tga`: compressing it would tilt the surface a little.
pub(crate) fn texture_file(name: &str) -> String {
    format!("{name}.{}", if name == "nrm" { "tga" } else { "dds" })
}

pub(crate) fn encode(name: &str, img: &Rgba) -> Vec<u8> {
    match image::RgbaImage::from_raw(img.width, img.height, img.pixels.clone()) {
        Some(i) if name != "nrm" => to_dds(&i),
        _ => encode_tga(img),
    }
}

/// A plain solid material, made like the solid test decal that the game shows.
/// Solid types take their colour from `map_albedo`; `map_albedo_opacity` is for
/// types with a mask or see-through ones, and elsewhere the game ignores it.
fn plain_material(tex: &str) -> String {
    let map = |param: &str, sampler: &str, name: &str| {
        format!(
            "\t\t\t{param} = {{\n\t\t\t\tfragmentSamplers = {{\n\t\t\t\t\t{sampler} = {{\n\
             \t\t\t\t\t\tfileName = \"{tex}_{}\",\n\t\t\t\t\t\ttype = \"TWOD\",\n\
             \t\t\t\t\t\tmagFilter = \"LINEAR\",\n\t\t\t\t\t\tminFilter = \"LINEAR_MIPMAP_LINEAR\",\n\
             \t\t\t\t\t\twrapS = \"CLAMP_TO_EDGE\",\n\t\t\t\t\t\twrapT = \"CLAMP_TO_EDGE\",\n\
             \t\t\t\t\t}},\n\t\t\t\t}},\n\t\t\t}},\n",
            texture_file(name)
        )
    };
    format!(
        "function data()\nreturn {{\n\t\t__version = \"\",\n\t\torder = 0,\n\t\tparams = {{\n\
         \t\t\tlight_receiver = {{\n\t\t\t\tfragmentProperties = {{\n\
         \t\t\t\t\t{{ isLegacyMaterial = false, lightMask = 2, }},\n\t\t\t\t}},\n\t\t\t}},\n\
         {}{}\t\t}},\n\t\ttype = \"PHYSICAL\",\n\t}}\nend\n",
        map("map_albedo", "albedoTex", "alb"),
        map("map_metal_gloss_ao", "metalGlossAoTex", "mga"),
    )
}

/// What puts a well's lost texture right.
#[derive(Debug, Clone, Default)]
pub struct Mend {
    /// Each `.mtl`: the file, its text now, and its new text.
    pub materials: Vec<(PathBuf, String, String)>,
    /// New `.dds` files, made from the well's own `.tga` ones.
    pub files: Vec<(PathBuf, Vec<u8>)>,
}

/// The materials of wells cut by 0.5.13 to 0.5.28 that show the game's checker
/// pattern: a solid type whose colour was named `map_albedo_opacity`.
pub fn broken_materials(ws: &Workspace, model: &ModelLocation, mdl: &Mdl) -> Vec<PathBuf> {
    let mut written: Vec<String> = (0..mdl.lods().len())
        .flat_map(|l| mdl.placed_nodes(l))
        .flat_map(|n| n.materials)
        .filter(|m| m.contains("_panwell"))
        .collect();
    written.sort();
    written.dedup();
    written
        .iter()
        .filter_map(|m| scene::find_ref(ws, &model.file, model.at.as_ref(), m).ok())
        .filter(|f| {
            ws.resolve_file(f).is_some_and(|r| ws.is_current(&r.scope))
                && std::fs::read_to_string(f)
                    .ok()
                    .and_then(|s| Mtl::parse(s).ok())
                    .is_some_and(|m| {
                        let maps = m.textures();
                        m.material_type() == Some("PHYSICAL_NRML_MAP")
                            && maps.iter().any(|t| t.map == "map_albedo_opacity")
                            && !maps.iter().any(|t| t.map == "map_albedo")
                    })
        })
        .collect()
}

/// Work out how to mend those. Nothing is written. Pictures painted over since the
/// cut are kept: the `.dds` files are made from what's in the `.tga` ones now.
pub fn mend(broken: &[PathBuf]) -> Result<Mend, String> {
    let mut out = Mend::default();
    for f in broken {
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = f.parent().ok_or("The material has no folder.")?;
        let old = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        for name in ["alb", "mga"] {
            let to = dir.join(format!("tex/{stem}_{name}.dds"));
            if !to.exists() {
                let (img, _) = crate::texture::load(&dir.join(format!("tex/{stem}_{name}.tga")))?;
                out.files.push((to, encode(name, &img)));
            }
        }
        out.materials
            .push((f.clone(), old, plain_material(&format!("tex/{stem}"))));
    }
    Ok(out)
}
