//! Raised plates: nameplates, depot plaques and badges with real depth.
//!
//! The picture's outline becomes a plate with a thickness, and the light (or dark)
//! parts of the picture stand out from its face. The outlines are traced from the
//! picture ([`shapes`]) once, then put on the model ([`press`]) as often as the
//! plate is moved. A plate is one piece of metal: it sits level on the surface
//! behind it, or bends evenly with it, and its edges reach down to the surface.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::art::Art;
use super::geom::{
    add, cross, dot, near, scale, sub, unit, Clipped, Frame, HeightMap, Piece, Rect, Tri, V3,
};
use super::Decal;

/// Which parts of the picture stand out from the plate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Raised {
    Light,
    Dark,
    /// A plain plate.
    Nothing,
}

/// How the metal looks: 0 to 1 each.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Finish {
    pub metal: f32,
    pub gloss: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plate {
    /// How far the plate stands off the surface, in metres.
    pub thickness: f32,
    pub raised: Raised,
    /// How far the raised parts stand off the plate, in metres.
    pub height: f32,
    /// How light a part has to be to count as light, 0 to 1.
    pub level: f32,
    /// Bend evenly with the surface instead of staying flat.
    pub bend: bool,
    pub plate_finish: Finish,
    pub raised_finish: Finish,
}

impl Default for Plate {
    fn default() -> Self {
        Plate {
            thickness: 0.01,
            raised: Raised::Light,
            height: 0.006,
            level: 0.5,
            bend: false,
            plate_finish: Finish {
                metal: 0.0,
                gloss: 0.5,
            },
            raised_finish: Finish {
                metal: 0.9,
                gloss: 0.75,
            },
        }
    }
}

impl Plate {
    /// Settings that suit a picture: whichever of its light and dark parts covers
    /// less stands out, as letters do.
    pub fn for_art(art: &Art) -> Plate {
        let (level, light) = art.split_level();
        Plate {
            level,
            raised: if light <= 0.5 {
                Raised::Light
            } else {
                Raised::Dark
            },
            ..Default::default()
        }
    }
}

type P2 = [f32; 2];

/// An outline with its holes, and its face as triangles. Everything is in the
/// picture's own space: 0 to 1, v downwards.
#[derive(Debug, Clone)]
struct Region {
    rings: Vec<Vec<P2>>,
    face: Vec<[P2; 3]>,
}

/// The outlines of a plate at one level of detail.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    base: Vec<Region>,
    raised: Vec<Region>,
    /// About a pixel of the traced picture, for taking an edge's colour from
    /// just inside it.
    pixel: P2,
}

/// Longest side of the picture the outlines are traced from.
const TRACE_SIDE: u32 = 1024;
/// More corners than this in one plate and small details are smoothed over.
const MAX_CORNERS: usize = 6000;

/// The plate's outlines close up, and simpler ones without raised parts for the
/// LODs further away (whose texture still shows them).
pub fn shapes(art: &Art, plate: &Plate, d: &Decal) -> [Shape; 2] {
    let (iw, ih) = art.image.dimensions();
    let long = iw.max(ih) as f32;
    let to = |n: u32| ((n as f32 * TRACE_SIDE as f32 / long).round() as u32).max(2);
    let (w, h) = (to(iw), to(ih));
    let outline = Field::new(w, h, art.outline(w, h, d.mirror)).trace();
    let raised = match plate.raised {
        Raised::Nothing => None,
        r => {
            let v = art.raised(w, h, d.mirror, r == Raised::Dark, plate.level);
            Some(Field::new(w, h, v).trace())
        }
    };
    let size = [d.width, d.height];
    let pixel = [1.0 / w as f32, 1.0 / h as f32];
    let fine = d.width.max(d.height) / TRACE_SIDE as f32 * 0.8;
    let near = {
        let mut tolerance = fine;
        loop {
            let base = regions(&outline, size, tolerance);
            let raised = raised
                .as_ref()
                .map_or(vec![], |f| regions(f, size, tolerance));
            let corners: usize = base.iter().chain(&raised).map(Region::corners).sum();
            if corners <= MAX_CORNERS || tolerance > fine * 40.0 {
                break Shape {
                    base,
                    raised,
                    pixel,
                };
            }
            tolerance *= 1.5;
        }
    };
    let far = Shape {
        base: regions(&outline, size, fine * 5.0),
        raised: vec![],
        pixel,
    };
    [near, far]
}

impl Region {
    fn corners(&self) -> usize {
        self.rings.iter().map(Vec::len).sum()
    }
}

/// Values at the middle of every pixel, 0 outside. 0.5 is the outline.
struct Field {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Field {
    fn new(w: u32, h: u32, v: Vec<f32>) -> Field {
        Field {
            w: w as usize,
            h: h as usize,
            v,
        }
    }

    /// With a border of nothing around it, so every outline closes.
    fn at(&self, x: usize, y: usize) -> f32 {
        if x == 0 || y == 0 || x > self.w || y > self.h {
            0.0
        } else {
            self.v[(y - 1) * self.w + x - 1]
        }
    }

    /// Closed outlines with the inside on one and the same side: outer ones have
    /// a positive [`area`], holes a negative one.
    fn trace(&self) -> Vec<Vec<P2>> {
        // An edge of the grid: from a point rightwards (0) or downwards (1).
        type Edge = (usize, usize, u8);
        let mut next: HashMap<Edge, Edge> = HashMap::new();
        for y in 0..=self.h {
            for x in 0..=self.w {
                let c = [
                    self.at(x, y),
                    self.at(x + 1, y),
                    self.at(x + 1, y + 1),
                    self.at(x, y + 1),
                ];
                let inside = c.map(|v| v >= 0.5);
                if inside == [true; 4] || inside == [false; 4] {
                    continue;
                }
                let edges: [Edge; 4] = [(x, y, 0), (x + 1, y, 1), (x, y + 1, 0), (x, y, 1)];
                // Clockwise on screen: an edge going from in to out ends a stretch
                // of outline, one going from out to in starts it.
                let ends: Vec<usize> = (0..4)
                    .filter(|i| inside[*i] && !inside[(i + 1) % 4])
                    .collect();
                let joined = c.iter().sum::<f32>() >= 2.0;
                for e in ends {
                    // Walk round to where the outline comes in. Where two corners
                    // touch, the middle decides if they're one.
                    let back = (1..4)
                        .map(|k| (e + 4 - k) % 4)
                        .find(|i| !inside[*i] && inside[(i + 1) % 4]);
                    let on = (1..4)
                        .map(|k| (e + k) % 4)
                        .find(|i| !inside[*i] && inside[(i + 1) % 4]);
                    if let Some(s) = if joined { on } else { back } {
                        next.insert(edges[e], edges[s]);
                    }
                }
            }
        }
        let point = |(x, y, down): Edge| -> P2 {
            let (a, b) = (
                self.at(x, y),
                if down == 1 {
                    self.at(x, y + 1)
                } else {
                    self.at(x + 1, y)
                },
            );
            let t = ((0.5 - a) / (b - a)).clamp(0.0, 1.0);
            let (dx, dy) = if down == 1 { (0.0, t) } else { (t, 0.0) };
            [
                ((x as f32 + dx - 0.5) / self.w as f32).clamp(0.0, 1.0),
                ((y as f32 + dy - 0.5) / self.h as f32).clamp(0.0, 1.0),
            ]
        };
        let mut starts: Vec<Edge> = next.keys().copied().collect();
        starts.sort_unstable();
        let mut out = Vec::new();
        for s in starts {
            let mut ring = Vec::new();
            let mut e = s;
            while let Some(n) = next.remove(&e) {
                let p = point(e);
                if ring.last() != Some(&p) {
                    ring.push(p);
                }
                e = n;
            }
            if ring.len() >= 3 {
                out.push(ring);
            }
        }
        // The first one found starts at the top left of an outer outline.
        if out.first().is_some_and(|r| area(r) < 0.0) {
            out.iter_mut().for_each(|r| r.reverse());
        }
        out
    }
}

/// Signed area.
fn area(ring: &[P2]) -> f32 {
    let mut a = 0.0;
    for (i, p) in ring.iter().enumerate() {
        let q = ring[(i + 1) % ring.len()];
        a += p[0] * q[1] - q[0] * p[1];
    }
    a * 0.5
}

fn contains(ring: &[P2], p: P2) -> bool {
    let mut odd = false;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
    }
    odd
}

/// Sort traced outlines into regions with their holes, leaving out corners that move it
/// by less than `tolerance` (metres, on a plate of `size`).
fn regions(traced: &[Vec<P2>], size: P2, tolerance: f32) -> Vec<Region> {
    // Specks in the picture aren't worth a mesh.
    let speck = (tolerance * 4.0).powi(2) / (size[0] * size[1]);
    let mut outers: Vec<Vec<Vec<P2>>> = Vec::new();
    let mut holes = Vec::new();
    for ring in traced {
        let ring = simplify(ring, size, tolerance);
        let a = area(&ring);
        if ring.len() < 3 || a.abs() < speck {
            continue;
        }
        if a > 0.0 {
            outers.push(vec![ring]);
        } else {
            holes.push(ring);
        }
    }
    for hole in holes {
        // The smallest outline around it.
        let around = outers
            .iter_mut()
            .filter(|o| contains(&o[0], hole[0]))
            .min_by(|a, b| area(&a[0]).total_cmp(&area(&b[0])));
        if let Some(o) = around {
            o.push(hole);
        }
    }
    outers
        .into_iter()
        .map(|rings| {
            let flat: Vec<P2> = rings.iter().flatten().copied().collect();
            let mut starts = Vec::new();
            let mut n = rings[0].len() as u32;
            for r in &rings[1..] {
                starts.push(n);
                n += r.len() as u32;
            }
            let mut ix: Vec<u32> = Vec::new();
            earcut::Earcut::new().earcut(
                flat.iter().map(|p| [p[0] * size[0], p[1] * size[1]]),
                &starts,
                &mut ix,
            );
            let face = ix
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| t.map(|i| flat[i as usize]))
                .collect();
            Region { rings, face }
        })
        .collect()
}

/// Leave out the corners of a closed line that are nearly on it (Douglas-Peucker).
fn simplify(ring: &[P2], size: P2, tolerance: f32) -> Vec<P2> {
    let m = |p: P2| [p[0] * size[0], p[1] * size[1]];
    let far2 = |a: P2, b: P2| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
    // Split at two corners far apart, so neither half starts out as a point.
    let furthest = |from: P2| {
        (0..ring.len())
            .max_by(|a, b| far2(m(ring[*a]), from).total_cmp(&far2(m(ring[*b]), from)))
            .unwrap_or(0)
    };
    let a = furthest(m(ring[0]));
    let b = furthest(m(ring[a]));
    let (a, b) = (a.min(b), a.max(b));
    if a == b {
        return Vec::new();
    }
    let n = ring.len();
    let mut keep = vec![false; n];
    keep[a] = true;
    keep[b] = true;
    let mut todo = vec![(a, b), (b, a + n)];
    while let Some((i, j)) = todo.pop() {
        let (p, q) = (m(ring[i % n]), m(ring[j % n]));
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len2 = (dx * dx + dy * dy).max(1e-18);
        let mut worst = (tolerance * tolerance, None);
        for k in i + 1..j {
            let r = m(ring[k % n]);
            let t = (((r[0] - p[0]) * dx + (r[1] - p[1]) * dy) / len2).clamp(0.0, 1.0);
            let d = far2(r, [p[0] + t * dx, p[1] + t * dy]);
            if d > worst.0 {
                worst = (d, Some(k));
            }
        }
        if let Some(k) = worst.1 {
            keep[k % n] = true;
            todo.extend([(i, k), (k, j)]);
        }
    }
    (0..n).filter(|i| keep[*i]).map(|i| ring[i]).collect()
}

/// Points along each side of the grid that feels for the surface.
const FEEL: usize = 48;
/// Things that stick out of the surface further than this (metres) go through the
/// plate instead of lifting it.
const LIFT: f32 = 0.02;
/// How far edges sink into the surface, so no light shows under them.
const SINK: f32 = 0.002;
/// Edges reach down at most this far.
const DEEPEST: f32 = 0.08;
/// A bent plate is made of flat strips that miss the curve by at most this.
const BEND_ERROR: f32 = 0.0004;

/// The even surface the back of a plate lies on: the height above the frame as
/// k0 + k1·x + k2·y + k3·x² + k4·xy + k5·y², with x and y from -1 to 1.
struct Bed {
    k: [f32; 6],
    /// The surface itself, relative to the frame.
    map: HeightMap,
}

impl Bed {
    /// `None` when hardly any surface lies behind the plate.
    fn new(map: HeightMap, cover: &[Rect], bend: bool) -> Option<Bed> {
        let mut points = Vec::new();
        let mut wanted = 0;
        for y in 0..=FEEL {
            for x in 0..=FEEL {
                let (u, v) = (x as f32 / FEEL as f32, y as f32 / FEEL as f32);
                if !cover
                    .iter()
                    .any(|r| u >= r[0] && u <= r[2] && v >= r[1] && v <= r[3])
                {
                    continue;
                }
                wanted += 1;
                if let Some(z) = map.height(x, y) {
                    points.push((u * 2.0 - 1.0, v * 2.0 - 1.0, z));
                }
            }
        }
        if points.len() < 3 || points.len() * 10 < wanted {
            return None;
        }
        let mut k = [0.0; 6];
        let mut kept = points.clone();
        for _ in 0..4 {
            k = fit(&kept, if bend { 6 } else { 3 });
            // Leave out grooves, windows and handrails, and look again.
            let off = |p: &(f32, f32, f32)| (p.2 - height(&k, p.0, p.1)).abs();
            let mut offs: Vec<f32> = points.iter().map(off).collect();
            offs.sort_by(f32::total_cmp);
            let limit = (offs[offs.len() / 2] * 3.0).max(0.002);
            kept = points.iter().copied().filter(|p| off(p) <= limit).collect();
        }
        let above: Vec<f32> = points.iter().map(|p| p.2 - height(&k, p.0, p.1)).collect();
        // A little of it standing far out is a handrail. A lot is the surface itself,
        // curving away under a flat plate.
        let far = above.iter().filter(|r| **r > LIFT).count();
        let curved = far * 20 > above.len();
        let lift = above
            .into_iter()
            .filter(|r| curved || *r <= LIFT)
            .fold(0.0, f32::max);
        k[0] += lift;
        Some(Bed { k, map })
    }

    /// A point `up` metres off the bed, and the way out there.
    fn point(&self, f: &Frame, [u, v]: P2, up: f32) -> (V3, V3) {
        let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
        let k = &self.k;
        let dx = (k[1] + 2.0 * k[3] * x + k[4] * y) * 2.0 / f.width;
        let dy = (k[2] + k[4] * x + 2.0 * k[5] * y) * 2.0 / f.height;
        // v runs down, so a rise along v is a rise against `up`.
        let n = unit(add(f.normal, add(scale(f.right, -dx), scale(f.up, dy))));
        let p = f.world([u, v, height(k, x, y)]);
        (add(p, scale(n, up)), n)
    }

    /// How far below the bed the surface is here (0 or less), a little sunk in.
    fn floor(&self, [u, v]: P2) -> f32 {
        let bed = height(&self.k, u * 2.0 - 1.0, v * 2.0 - 1.0);
        let cell = |t: f32| ((t * FEEL as f32) as usize).min(FEEL - 1);
        let (x, y) = (cell(u), cell(v));
        // The lowest of the points around it. One without surface has none to reach.
        let low = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
            .iter()
            .filter_map(|(x, y)| self.map.height(*x, *y))
            .fold(0.0, |a: f32, z| a.min(z - bed));
        low.max(-DEEPEST) - SINK
    }

    /// Where to cut faces along u and v so they can bend.
    fn strips(&self) -> [usize; 2] {
        let n = |c: f32| (((c.abs() / BEND_ERROR).sqrt()).ceil() as usize).clamp(1, 24);
        let k = &self.k;
        [n(k[3].abs() + k[4].abs()), n(k[5].abs() + k[4].abs())]
    }
}

fn height(k: &[f32; 6], x: f32, y: f32) -> f32 {
    k[0] + k[1] * x + k[2] * y + k[3] * x * x + k[4] * x * y + k[5] * y * y
}

/// Least squares with the first `n` terms of [`height`].
fn fit(points: &[(f32, f32, f32)], n: usize) -> [f32; 6] {
    let mut a = [[0.0f64; 7]; 6];
    for (x, y, z) in points {
        let (x, y) = (*x as f64, *y as f64);
        let t = [1.0, x, y, x * x, x * y, y * y];
        for i in 0..n {
            for j in 0..n {
                a[i][j] += t[i] * t[j];
            }
            a[i][6] += t[i] * *z as f64;
        }
    }
    for (i, row) in a.iter_mut().enumerate().take(n) {
        // Keeps slopes at 0 where the points can't tell.
        row[i] += if i == 0 {
            1e-9
        } else {
            1e-5 * points.len() as f64
        };
    }
    for i in 0..n {
        let pivot = a[i];
        for (j, row) in a.iter_mut().enumerate().take(n) {
            if j != i {
                let f = row[i] / pivot[i];
                for (r, p) in row.iter_mut().zip(pivot) {
                    *r -= p * f;
                }
            }
        }
    }
    let mut k = [0.0; 6];
    for i in 0..n {
        k[i] = (a[i][6] / a[i][i]) as f32;
    }
    k
}

/// Put a plate on `tris`. It comes as one piece, on the node most of it lies on.
/// `None` when there's no surface within reach.
pub fn press(
    tris: &[Tri],
    d: &Decal,
    plate: &Plate,
    frame: &Frame,
    shape: &Shape,
    cover: &[Rect],
) -> Option<Piece> {
    let near = near(tris, d, frame);
    let map = HeightMap::new(&near, frame, d.reach, FEEL, FEEL);
    let node = map.main_node()?;
    let bed = Bed::new(map, cover, plate.bend)?;
    let strips = bed.strips();
    let mut out = Piece {
        node,
        ..Default::default()
    };
    let face = plate.thickness;
    for (regions, bottom, top) in [
        (&shape.base, None, face),
        (&shape.raised, Some(face), face + plate.height),
    ] {
        for r in regions {
            for t in &r.face {
                for t in split_face(*t, strips) {
                    let c = t.map(|p| {
                        let (at, n) = bed.point(frame, p, top);
                        (at, n, p)
                    });
                    triangle(&mut out, c);
                }
            }
            for ring in &r.rings {
                edge(
                    &mut out,
                    &bed,
                    frame,
                    ring,
                    strips,
                    bottom,
                    top,
                    shape.pixel,
                );
            }
        }
    }
    (!out.positions.is_empty()).then_some(out)
}

/// The triangle, turned so it faces along its corners' normals.
fn triangle(out: &mut Piece, [a, mut b, mut c]: [(V3, V3, P2); 3]) {
    let area = cross(sub(b.0, a.0), sub(c.0, a.0));
    if dot(area, area) < 1e-20 {
        return;
    }
    if dot(area, add(a.1, add(b.1, c.1))) < 0.0 {
        std::mem::swap(&mut b, &mut c);
    }
    for v in [a, b, c] {
        out.corner(v.0, v.1, v.2);
    }
}

/// A flat triangle cut along the bending lines.
fn split_face(t: [P2; 3], strips: [usize; 2]) -> Vec<[P2; 3]> {
    if strips == [1, 1] {
        return vec![t];
    }
    let mut polys: Vec<Clipped> = vec![t.map(|p| ([p[0], p[1], 0.0], [0.0; 3])).to_vec()];
    for (axis, n) in strips.into_iter().enumerate() {
        for k in 1..n {
            let at = k as f32 / n as f32;
            let mut cut = Vec::with_capacity(polys.len() + 1);
            for p in polys {
                if p.iter().all(|c| c.0[axis] <= at) || p.iter().all(|c| c.0[axis] >= at) {
                    cut.push(p);
                    continue;
                }
                for sign in [1.0, -1.0] {
                    let half = super::geom::clip(&p, axis, sign, at);
                    if half.len() >= 3 {
                        cut.push(half);
                    }
                }
            }
            polys = cut;
        }
    }
    let flat = |c: &(V3, V3)| [c.0[0], c.0[1]];
    polys
        .iter()
        .flat_map(|p| (1..p.len() - 1).map(move |k| [flat(&p[0]), flat(&p[k]), flat(&p[k + 1])]))
        .collect()
}

/// Corners sharper than this (cosine) get a hard edge.
const SMOOTH: f32 = 0.8;

/// The wall along an outline, up to `top` from `bottom`, or from the surface.
#[allow(clippy::too_many_arguments)]
fn edge(
    out: &mut Piece,
    bed: &Bed,
    frame: &Frame,
    ring: &[P2],
    strips: [usize; 2],
    bottom: Option<f32>,
    top: f32,
    pixel: P2,
) {
    let n = ring.len();
    // The way out of each side, in the plate's plane (along right and up). The
    // inside is always on the same side of the outline.
    let outward: Vec<P2> = (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            let (x, y) = ((b[0] - a[0]) * frame.width, (a[1] - b[1]) * frame.height);
            let l = x.hypot(y).max(1e-12);
            [-y / l, x / l]
        })
        .collect();
    let blend = |a: P2, b: P2| {
        if a[0] * b[0] + a[1] * b[1] < SMOOTH {
            return a;
        }
        let (x, y) = (a[0] + b[0], a[1] + b[1]);
        let l = x.hypot(y);
        [x / l, y / l]
    };
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let own = outward[i];
        let na = blend(own, outward[(i + n - 1) % n]);
        let nb = blend(own, outward[(i + 1) % n]);
        // Cut where the face is, and where the surface underneath may change.
        let mut cuts = vec![0.0, 1.0];
        for (axis, strips) in strips.into_iter().enumerate() {
            let lines = if bottom.is_none() {
                strips.max(1) * 4
            } else {
                strips
            };
            let run = b[axis] - a[axis];
            if run.abs() < 1e-6 {
                continue;
            }
            let cut = (1..lines).map(|k| (k as f32 / lines as f32 - a[axis]) / run);
            cuts.extend(cut.filter(|t| *t > 1e-4 && *t < 1.0 - 1e-4));
        }
        cuts.sort_by(f32::total_cmp);
        let column = |t: f32| {
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            let side = [na[0] + (nb[0] - na[0]) * t, na[1] + (nb[1] - na[1]) * t];
            let (high, up) = bed.point(frame, p, top);
            let low = bed
                .point(frame, p, bottom.unwrap_or_else(|| bed.floor(p)))
                .0;
            let w = add(scale(frame.right, side[0]), scale(frame.up, side[1]));
            let normal = unit(sub(w, scale(up, dot(w, up))));
            // Its colour comes from a little inside the outline.
            let uv = [
                (p[0] - side[0] * pixel[0] * 2.0).clamp(0.0, 1.0),
                (p[1] + side[1] * pixel[1] * 2.0).clamp(0.0, 1.0),
            ];
            [(low, normal, uv), (high, normal, uv)]
        };
        for pair in cuts.windows(2) {
            let ([al, ah], [bl, bh]) = (column(pair[0]), column(pair[1]));
            triangle(out, [al, bl, bh]);
            triangle(out, [al, bh, ah]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    /// A dark red plate with rounded ends, a gold ring and a gold bar on it.
    fn art() -> Art {
        let img = RgbaImage::from_fn(600, 200, |x, y| {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (px - 300.0).abs() - 200.0;
            let edge = dx.max(0.0).hypot(py - 100.0);
            if edge > 99.0 {
                return Rgba([0, 0, 0, 0]);
            }
            let ring = (px - 150.0).hypot(py - 100.0);
            let gold = (30.0..50.0).contains(&ring)
                || ((300.0..450.0).contains(&px) && (80.0..120.0).contains(&py));
            Rgba(if gold {
                [230, 190, 90, 255]
            } else {
                [120, 10, 10, 255]
            })
        });
        Art::new(img).unwrap()
    }

    fn quad(p: [V3; 4], node: usize) -> Vec<Tri> {
        [[0, 1, 2], [0, 2, 3]]
            .iter()
            .filter_map(|t| Tri::new(t.map(|i| p[i]), None, node))
            .collect()
    }

    /// A side facing -y whose y is given by z.
    fn side(y: impl Fn(f32) -> f32) -> Vec<Tri> {
        (0..60)
            .flat_map(|i| {
                let (a, b) = (i as f32 * 0.05, (i + 1) as f32 * 0.05);
                quad(
                    [
                        [-5.0, y(a), a],
                        [5.0, y(a), a],
                        [5.0, y(b), b],
                        [-5.0, y(b), b],
                    ],
                    4,
                )
            })
            .collect()
    }

    fn decal(bend: bool) -> Decal {
        let art = art();
        Decal {
            center: [0.0, -1.5, 1.5],
            width: 0.9,
            height: 0.3,
            plate: Some(Plate {
                bend,
                ..Plate::for_art(&art)
            }),
            ..Default::default()
        }
    }

    fn put(tris: &[Tri], d: &Decal) -> Piece {
        let plate = d.plate.as_ref().unwrap();
        let [near, _] = shapes(&art(), plate, d);
        press(
            tris,
            d,
            plate,
            &d.frames()[0],
            &near,
            super::super::geom::WHOLE,
        )
        .unwrap()
    }

    fn span(p: &Piece, k: usize) -> (f32, f32) {
        let v = p.positions.iter().map(|p| p[k]);
        (
            v.clone().fold(f32::MAX, f32::min),
            v.fold(f32::MIN, f32::max),
        )
    }

    #[test]
    fn letters_and_holes_are_found() {
        let d = decal(false);
        let plate = d.plate.clone().unwrap();
        assert_eq!(plate.raised, Raised::Light);
        let [near, far] = shapes(&art(), &plate, &d);
        assert_eq!((near.base.len(), near.raised.len()), (1, 2));
        let mut rings: Vec<usize> = near.raised.iter().map(|r| r.rings.len()).collect();
        rings.sort_unstable();
        assert_eq!(rings, [1, 2], "the bar, and the ring with its hole");
        assert!(far.raised.is_empty());
        assert!(far.base[0].corners() < near.base[0].corners());
        // The faces cover exactly what's inside the outlines.
        for r in near.base.iter().chain(&near.raised) {
            let want: f32 = r.rings.iter().map(|r| area(r)).sum();
            let got: f32 = r.face.iter().map(|t| area(t).abs()).sum();
            assert!((want - got).abs() < 1e-4, "{want} {got}");
        }
        // A disc's area comes out right: the rounded plate.
        let full = (400.0 * 198.0 + std::f32::consts::PI * 99.0 * 99.0) / (598.0 * 198.0);
        let got = area(&near.base[0].rings[0]);
        assert!((got - full).abs() < 0.01, "{got} {full}");
    }

    #[test]
    fn stands_off_a_flat_side() {
        let p = put(&side(|_| -1.5), &decal(false));
        assert_eq!(p.node, 4);
        let (lo, hi) = span(&p, 1);
        assert!((lo + 1.516).abs() < 1e-4, "raised parts 16 mm out: {lo}");
        assert!((hi + 1.498).abs() < 1e-4, "edges sunk 2 mm in: {hi}");
        // Every triangle faces along its normals, and those point outwards.
        for i in (0..p.positions.len()).step_by(3) {
            let c = cross(
                sub(p.positions[i + 1], p.positions[i]),
                sub(p.positions[i + 2], p.positions[i]),
            );
            assert!(dot(unit(c), p.normals[i]) > 0.7);
        }
        let (mut out, mut top) = (0, 0);
        for i in 0..p.positions.len() {
            let (at, n) = (p.positions[i], p.normals[i]);
            assert!((dot(n, n) - 1.0).abs() < 1e-3);
            // The straight top edge looks up.
            if at[2] > 1.6499 && at[0].abs() < 0.25 && n[1].abs() < 0.1 {
                out += 1;
                top += (n[2] > 0.99) as usize;
            }
        }
        assert!(out > 0 && out == top, "{top} of {out}");
    }

    #[test]
    fn walls_and_faces_are_closed() {
        // Every edge of the shell is shared, but for the open back.
        let p = put(&side(|_| -1.5), &decal(false));
        let key = |v: V3| v.map(|c| (c * 1e5).round() as i64);
        let mut edges: HashMap<_, i32> = HashMap::new();
        for t in p.positions.chunks(3) {
            for k in 0..3 {
                let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
                *edges.entry((a, b)).or_default() += 1;
                *edges.entry((b, a)).or_default() -= 1;
            }
        }
        let open = edges
            .iter()
            .filter(|((a, b), n)| {
                // The backs of the plate, and of the raised parts on its face.
                let back = |v: &[i64; 3]| v[1] > -149900 || (v[1] + 151000).abs() < 2;
                **n != 0 && !(back(a) && back(b))
            })
            .count();
        assert_eq!(open, 0);
    }

    #[test]
    fn leans_with_the_side_but_stays_flat() {
        let p = put(&side(|z| -1.5 + 0.2 * (z - 1.5)), &decal(false));
        // Seen along the lean, everything lies between the two depths.
        let n = unit([0.0, -1.0, 0.2]);
        let h: Vec<f32> = p
            .positions
            .iter()
            .map(|v| dot(sub(*v, [0.0, -1.5, 1.5]), n))
            .collect();
        let hi = h.iter().copied().fold(f32::MIN, f32::max);
        let lo = h.iter().copied().fold(f32::MAX, f32::min);
        assert!((hi - 0.016).abs() < 2e-4, "{hi}");
        assert!((-0.004..=-0.0018).contains(&lo), "{lo}");
    }

    #[test]
    fn on_a_curve_it_bends_or_covers_the_gap() {
        // A bodyside bulging by 11 mm over the plate's height.
        let curve = |z: f32| -1.5 + 0.5 * (z - 1.5) * (z - 1.5);
        let tris = side(curve);
        let flat = put(&tris, &decal(false));
        let bent = put(&tris, &decal(true));
        // The bent one's face keeps its distance everywhere.
        for (at, n) in bent.positions.iter().zip(&bent.normals) {
            if n[1] < -0.9 {
                let off = curve(at[2]) - at[1];
                assert!((0.009..0.018).contains(&off), "{at:?} {off}");
            }
        }
        // The flat one touches at its highest point and its edges still reach the side.
        for p in [&flat, &bent] {
            // Its straight top edge, which looks up.
            let edge: Vec<V3> = (p.positions.iter().zip(&p.normals))
                .filter(|(at, n)| n[2] > 0.95 && at[2] > 1.6)
                .map(|(at, _)| *at)
                .collect();
            assert!(!edge.is_empty());
            for at in &edge {
                let reaches = |o: &V3| (o[0] - at[0]).abs() < 1e-3 && o[1] >= curve(o[2]) - 1e-4;
                assert!(edge.iter().any(reaches), "{at:?}");
            }
        }
        assert!(bent.positions.len() > flat.positions.len());
    }

    #[test]
    fn a_groove_or_a_rib_does_not_tilt_it() {
        let mut tris = side(|z| {
            if (1.55..1.6).contains(&z) {
                -1.44
            } else {
                -1.5
            }
        });
        tris.extend(quad(
            [
                [-5.0, -1.505, 1.4],
                [5.0, -1.505, 1.4],
                [5.0, -1.505, 1.42],
                [-5.0, -1.505, 1.42],
            ],
            4,
        ));
        let p = put(&tris, &decal(false));
        let (lo, _) = span(&p, 1);
        // On top of the 5 mm rib, level.
        assert!((lo + 1.521).abs() < 1e-3, "{lo}");
    }

    #[test]
    fn a_strong_curve_does_not_come_through_a_flat_plate() {
        // 9 cm over the plate's height, but a handrail still doesn't lift it.
        let curve = |z: f32| -1.5 + 4.0 * (z - 1.5) * (z - 1.5);
        let p = put(&side(curve), &decal(false));
        for (at, n) in p.positions.iter().zip(&p.normals) {
            if n[1] < -0.9 {
                assert!(at[1] < -1.505, "{at:?}");
            }
        }
        let mut tris = side(|_| -1.5);
        tris.extend(quad(
            [
                [0.0, -1.56, 1.0],
                [0.01, -1.56, 1.0],
                [0.01, -1.56, 2.0],
                [0.0, -1.56, 2.0],
            ],
            4,
        ));
        let (lo, _) = span(&put(&tris, &decal(false)), 1);
        assert!((lo + 1.516).abs() < 1e-3, "{lo}");
    }

    #[test]
    fn nothing_behind_it_gives_nothing() {
        let d = Decal {
            center: [0.0, -9.0, 1.5],
            ..decal(false)
        };
        let plate = d.plate.clone().unwrap();
        let [near, _] = shapes(&art(), &plate, &d);
        let whole = super::super::geom::WHOLE;
        assert!(press(&side(|_| -1.5), &d, &plate, &d.frames()[0], &near, whole).is_none());
    }

    #[test]
    fn a_noisy_photo_stays_within_reason() {
        let mut seed = 1u32;
        let img = RgbaImage::from_fn(900, 900, |_, _| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let v = (seed >> 24) as u8;
            Rgba([v, v, v, 255])
        });
        let d = decal(false);
        let [near, _] = shapes(&Art::new(img).unwrap(), &d.plate.clone().unwrap(), &d);
        let n: usize = near.raised.iter().map(Region::corners).sum();
        assert!(n <= MAX_CORNERS, "{n}");
    }
}
