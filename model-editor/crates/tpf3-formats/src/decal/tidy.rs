//! Clean triangles from a patchwork of polygons.
//!
//! Cutting a decal out of the model's surface leaves polygons with many sides, cut
//! up further along lines that mean nothing, and corners halfway along a
//! neighbour's side. [`tidy`] joins what lies in one plane into faces, keeps only
//! the corners that shape them, and splits each face into the most even triangles
//! its corners allow. Neighbours share their corners, so there are no gaps.

use std::collections::{BTreeSet, HashMap};

use spade::handles::{FaceHandle, InnerTag, VertexHandle};
use spade::{
    AngleLimit, ConstrainedDelaunayTriangulation, Point2, RefinementParameters, Triangulation,
};

type D3 = [f64; 3];

/// Corners this close together (metres) are one.
const SAME: f64 = 2e-5;
/// A corner this close to a side lies on it.
const ON_SIDE: f64 = 3e-5;
/// Polygons are in one plane while their corners stay this close to it.
const LEVEL: f64 = 1e-4;
/// Cosine up to which two normals count as the same.
const ALIKE: f64 = 0.999_99;

/// A polygon of the patchwork. Seen from the front (+z) its corners run anticlockwise.
pub(super) struct Patch {
    /// Places in metres, and unit normals.
    pub corners: Vec<(D3, D3)>,
    /// The triangle it was cut from. Its normals run evenly over that.
    pub from: usize,
    /// Unit vector out of that triangle.
    pub face: D3,
}

fn sub(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: D3, b: D3) -> D3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: D3) -> D3 {
    let l = dot(a, a).sqrt().max(1e-300);
    a.map(|v| v / l)
}

/// How far along a..b (0 to 1) `p` is, and how far off it (metres).
fn along(p: D3, a: D3, b: D3) -> (f64, f64) {
    let (d, r) = (sub(b, a), sub(p, a));
    let len2 = dot(d, d).max(1e-300);
    let t = dot(r, d) / len2;
    let off = [0, 1, 2].map(|k| r[k] - d[k] * t);
    (t, dot(off, off).sqrt())
}

/// Points, where ones in the same place are one.
#[derive(Default)]
struct Points {
    at: Vec<D3>,
    cells: HashMap<[i64; 3], Vec<u32>>,
}

impl Points {
    fn add(&mut self, p: D3) -> u32 {
        let cell = |d: D3| [0, 1, 2].map(|k| ((p[k] + d[k]) / (4.0 * SAME)).floor() as i64);
        // The cells a point in the same place can be in.
        let near: BTreeSet<[i64; 3]> = (0..8)
            .map(|i| cell([0, 1, 2].map(|k| if i >> k & 1 == 1 { SAME } else { -SAME })))
            .collect();
        for c in near {
            for i in self.cells.get(&c).into_iter().flatten() {
                let d = sub(self.at[*i as usize], p);
                if dot(d, d) <= SAME * SAME {
                    return *i;
                }
            }
        }
        let i = self.at.len() as u32;
        self.at.push(p);
        self.cells.entry(cell([0.0; 3])).or_default().push(i);
        i
    }
}

/// Polygons in one plane, as the sides around them.
struct Face {
    /// Out of the plane.
    up: D3,
    normals: HashMap<u32, D3>,
    /// The sides that no two of its polygons share, with the inside on the left.
    next: HashMap<u32, Vec<u32>>,
    prev: HashMap<u32, Vec<u32>>,
}

impl Face {
    fn add(&mut self, a: u32, b: u32) {
        // Two polygons with a side in common: it's gone.
        if self.next.get(&b).is_some_and(|n| n.contains(&a)) {
            self.cut(b, a);
        } else {
            self.next.entry(a).or_default().push(b);
            self.prev.entry(b).or_default().push(a);
        }
    }

    fn cut(&mut self, a: u32, b: u32) {
        for (map, k, v) in [(&mut self.next, a, b), (&mut self.prev, b, a)] {
            if let Some(l) = map.get_mut(&k) {
                if let Some(i) = l.iter().position(|x| *x == v) {
                    l.swap_remove(i);
                }
                if l.is_empty() {
                    map.remove(&k);
                }
            }
        }
    }

    /// The corners before and after `v`, unless its sides meet more than once there.
    fn around(&self, v: u32) -> Option<(u32, u32)> {
        match (&self.prev.get(&v)?[..], &self.next.get(&v)?[..]) {
            ([p], [n]) => Some((*p, *n)),
            _ => None,
        }
    }
}

/// The corners of the triangles that cover the same surface, three for each, with
/// their normals.
pub(super) fn tidy(patches: &[Patch]) -> Vec<[(D3, D3); 3]> {
    let mut points = Points::default();
    let mut polys: Vec<Vec<u32>> = patches
        .iter()
        .map(|p| {
            let mut ids: Vec<u32> = p.corners.iter().map(|c| points.add(c.0)).collect();
            ids.dedup();
            while ids.len() > 1 && ids.first() == ids.last() {
                ids.pop();
            }
            ids
        })
        .collect();
    let at = points.at;
    let mut normals: Vec<HashMap<u32, D3>> = Vec::with_capacity(polys.len());
    for (p, ids) in patches.iter().zip(&mut polys) {
        normals.push(
            p.corners
                .iter()
                .filter_map(|c| {
                    let i = ids.iter().find(|i| {
                        let d = sub(at[**i as usize], c.0);
                        dot(d, d) <= SAME * SAME
                    })?;
                    Some((*i, c.1))
                })
                .collect(),
        );
        if ids.len() < 3 {
            ids.clear();
        }
    }
    share_corners(&at, &mut polys, &mut normals);
    let faces = join(&at, patches, &polys, normals);
    let faces = straighten(&at, faces);
    let mut out = Vec::new();
    for f in &faces {
        split(&at, f, &mut out);
    }
    out
}

/// Give every polygon the corners of others that lie on its sides.
fn share_corners(at: &[D3], polys: &mut [Vec<u32>], normals: &mut [HashMap<u32, D3>]) {
    let mut by_x: Vec<u32> = (0..at.len() as u32).collect();
    by_x.sort_by(|a, b| at[*a as usize][0].total_cmp(&at[*b as usize][0]));
    for (poly, normals) in polys.iter_mut().zip(normals) {
        let mut full = Vec::with_capacity(poly.len());
        for (i, a) in poly.iter().enumerate() {
            let b = poly[(i + 1) % poly.len()];
            full.push(*a);
            let (p, q) = (at[*a as usize], at[b as usize]);
            let lo = p[0].min(q[0]) - ON_SIDE;
            let hi = p[0].max(q[0]) + ON_SIDE;
            let from = by_x.partition_point(|v| at[*v as usize][0] < lo);
            let mut on: Vec<(f64, u32)> = by_x[from..]
                .iter()
                .take_while(|v| at[**v as usize][0] <= hi)
                .filter(|v| **v != *a && **v != b)
                .filter_map(|v| {
                    let c = at[*v as usize];
                    if c[1] < p[1].min(q[1]) - ON_SIDE || c[1] > p[1].max(q[1]) + ON_SIDE {
                        return None;
                    }
                    let (t, off) = along(c, p, q);
                    (t > 0.0 && t < 1.0 && off <= ON_SIDE).then_some((t, *v))
                })
                .collect();
            on.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (t, v) in on {
                if let (Some(m), Some(n)) = (normals.get(a), normals.get(&b)) {
                    let mix = unit([0, 1, 2].map(|k| m[k] + (n[k] - m[k]) * t));
                    normals.entry(v).or_insert(mix);
                }
                full.push(v);
            }
        }
        *poly = full;
    }
}

/// Join polygons that share a side and lie in one plane, where their normals agree.
fn join(
    at: &[D3],
    patches: &[Patch],
    polys: &[Vec<u32>],
    mut normals: Vec<HashMap<u32, D3>>,
) -> Vec<Face> {
    let sides = |i: usize| {
        let p = &polys[i];
        (0..p.len()).map(move |k| (p[k], p[(k + 1) % p.len()]))
    };
    let mut owners: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for i in 0..polys.len() {
        for s in sides(i) {
            owners.entry(s).or_default().push(i);
        }
    }
    // All pieces of one triangle go the same way, however small some are.
    let mut whole: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, p) in patches.iter().enumerate() {
        whole.entry(p.from).or_default().push(i);
    }
    let level: HashMap<usize, Option<D3>> = whole
        .iter()
        .map(|(from, parts)| {
            let mut all = parts.iter().flat_map(|i| normals[*i].values());
            let first = all.next();
            let first = first.filter(|f| all.all(|n| dot(**f, *n) > ALIKE));
            (*from, first.copied())
        })
        .collect();
    let mut done = vec![false; polys.len()];
    let mut out = Vec::new();
    for seed in 0..polys.len() {
        if done[seed] || polys[seed].is_empty() {
            continue;
        }
        done[seed] = true;
        let up = patches[seed].face;
        let base = at[polys[seed][0] as usize];
        let fits = |i: usize| {
            if patches[i].from == patches[seed].from {
                return true;
            }
            let from = [i, seed].map(|i| level[&patches[i].from]);
            let [Some(a), Some(b)] = from else {
                return false;
            };
            let mut corners = whole[&patches[i].from].iter().flat_map(|i| &polys[*i]);
            dot(a, b) > ALIKE && corners.all(|v| dot(sub(at[*v as usize], base), up).abs() <= LEVEL)
        };
        let mut face = Face {
            up,
            normals: HashMap::new(),
            next: HashMap::new(),
            prev: HashMap::new(),
        };
        let mut todo = vec![seed];
        while let Some(i) = todo.pop() {
            for (v, n) in normals[i].drain() {
                face.normals.entry(v).or_insert(n);
            }
            for (a, b) in sides(i) {
                face.add(a, b);
                for j in owners.get(&(b, a)).into_iter().flatten() {
                    if !done[*j] && fits(*j) {
                        done[*j] = true;
                        todo.push(*j);
                    }
                }
            }
        }
        out.push(face);
    }
    out
}

/// Take out corners halfway along a straight side, where no face needs them.
fn straighten(at: &[D3], mut faces: Vec<Face>) -> Vec<Face> {
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); at.len()];
    for (i, f) in faces.iter().enumerate() {
        for v in f.next.keys() {
            users[*v as usize].push(i);
        }
    }
    for v in 0..at.len() as u32 {
        let users = &users[v as usize];
        let around: Option<Vec<(u32, u32)>> = users.iter().map(|f| faces[*f].around(v)).collect();
        let Some((&(p, n), rest)) = around.as_deref().and_then(<[_]>::split_first) else {
            continue;
        };
        if p == n || rest.iter().any(|o| *o != (p, n) && *o != (n, p)) {
            continue;
        }
        let (t, off) = along(at[v as usize], at[p as usize], at[n as usize]);
        if !(0.0..=1.0).contains(&t) || off > SAME * 0.5 {
            continue;
        }
        // Where the shading turns, the corner has a job.
        let even = users.iter().all(|f| {
            let get = |i: &u32| faces[*f].normals.get(i).copied();
            let (Some(a), Some(b), Some(c)) = (get(&p), get(&v), get(&n)) else {
                return true;
            };
            // `t` runs from p to n; this face may see them the other way round.
            let mix = unit([0, 1, 2].map(|k| a[k] + (c[k] - a[k]) * t));
            dot(mix, b) > ALIKE
        });
        if !even {
            continue;
        }
        for f in users {
            let f = &mut faces[*f];
            let Some((a, b)) = f.around(v) else { continue };
            f.cut(a, v);
            f.cut(v, b);
            f.next.entry(a).or_default().push(b);
            f.prev.entry(b).or_default().push(a);
        }
    }
    faces
}

/// Split a face into triangles, as even as its corners allow.
fn split(at: &[D3], f: &Face, out: &mut Vec<[(D3, D3); 3]>) {
    let axis = if f.up[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e2 = unit(cross(f.up, axis));
    let e1 = cross(e2, f.up);
    let mut corners: Vec<u32> = f.next.keys().copied().collect();
    corners.sort_unstable();
    let flat: Vec<Point2<f64>> = corners
        .iter()
        .map(|v| {
            let p = at[*v as usize];
            Point2::new(dot(p, e1), dot(p, e2))
        })
        .collect();
    let index = |v: u32| corners.binary_search(&v).unwrap_or(0);
    let mut sides: Vec<[usize; 2]> = f
        .next
        .iter()
        .flat_map(|(a, l)| l.iter().map(|b| [index(*a), index(*b)]))
        .collect();
    sides.sort_unstable();
    let mut cdt = ConstrainedDelaunayTriangulation::<Point2<f64>>::new();
    let mut handles = Vec::with_capacity(flat.len());
    let mut back = HashMap::new();
    for (i, p) in flat.iter().enumerate() {
        let Ok(h) = cdt.insert(*p) else { return };
        back.entry(h).or_insert(i);
        handles.push(h);
    }
    for [a, b] in &sides {
        if handles[*a] != handles[*b] {
            cdt.try_add_constraint(handles[*a], handles[*b]);
        }
    }
    // A face in one plane with many corners gets some inside as well, or it's all long
    // splinters. Its sides stay: the faces next to it share them.
    let level = f.normals.values().next().copied();
    let level = level.filter(|n| f.normals.values().all(|o| dot(*n, *o) > ALIKE));
    if let (Some(_), true) = (level, corners.len() > 4) {
        let inside =
            |t: &FaceHandle<'_, InnerTag, _, _, _, _>| turns(&flat, &sides, t.center()) > 0;
        let area: f64 = cdt.inner_faces().filter(inside).map(|t| t.area()).sum();
        cdt.refine(
            RefinementParameters::new()
                .keep_constraint_edges()
                .exclude_outer_faces(true)
                .with_angle_limit(AngleLimit::from_deg(20.0))
                .with_min_required_area(area / 60.0)
                .with_max_additional_vertices(corners.len()),
        );
    }
    let corner = |v: VertexHandle<'_, Point2<f64>, _, _, _>| match back.get(&v.fix()) {
        Some(i) => {
            let v = corners[*i];
            let n = f.normals.get(&v).copied();
            (at[v as usize], n.unwrap_or(f.up))
        }
        None => {
            let (x, y) = (v.position().x, v.position().y);
            let h = dot(at[corners[0] as usize], f.up);
            let p = [0, 1, 2].map(|k| e1[k] * x + e2[k] * y + f.up[k] * h);
            (p, level.unwrap_or(f.up))
        }
    };
    for t in cdt.inner_faces() {
        if t.area() > 1e-10 && turns(&flat, &sides, t.center()) > 0 {
            out.push(t.vertices().map(corner));
        }
    }
}

/// How many times the sides run round `p`.
fn turns(at: &[Point2<f64>], sides: &[[usize; 2]], p: Point2<f64>) -> i32 {
    let mut n = 0;
    for [a, b] in sides {
        let (a, b) = (at[*a], at[*b]);
        if (a.y > p.y) == (b.y > p.y) {
            continue;
        }
        let left = (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y) > 0.0;
        if b.y > a.y && left {
            n += 1;
        } else if b.y < a.y && !left {
            n -= 1;
        }
    }
    n
}

/// The inside of closed lines as triangles. Holes run the other way round.
pub(super) fn fill(rings: &[Vec<[f32; 2]>]) -> Vec<[[f32; 2]; 3]> {
    let flat: Vec<[f32; 2]> = rings.iter().flatten().copied().collect();
    let at: Vec<Point2<f64>> = flat
        .iter()
        .map(|p| Point2::new(p[0] as f64, p[1] as f64))
        .collect();
    let mut sides = Vec::with_capacity(at.len());
    let mut start = 0;
    for r in rings {
        sides.extend((0..r.len()).map(|i| [start + i, start + (i + 1) % r.len()]));
        start += r.len();
    }
    let mut cdt = ConstrainedDelaunayTriangulation::<Point2<f64>>::new();
    let handles: Vec<_> = at.iter().filter_map(|p| cdt.insert(*p).ok()).collect();
    if handles.len() < at.len() {
        return Vec::new();
    }
    for [a, b] in &sides {
        if handles[*a] != handles[*b] {
            cdt.try_add_constraint(handles[*a], handles[*b]);
        }
    }
    cdt.inner_faces()
        .filter(|t| turns(&at, &sides, t.center()) != 0)
        .map(|t| {
            t.vertices()
                .map(|v| [v.position().x as f32, v.position().y as f32])
        })
        .collect()
}
