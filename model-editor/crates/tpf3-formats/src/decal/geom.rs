//! Pressing a square onto a surface.

use super::tidy::{tidy, Patch};
use super::{Decal, Fit};
use crate::msh::{RawAttr, RawMesh, RawSubMesh};

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, s: f32) -> V3 {
    a.map(|v| v * s)
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        scale(a, 1.0 / l)
    }
}

/// One triangle of the model, in model space.
#[derive(Debug, Clone)]
pub struct Tri {
    pub p: [V3; 3],
    pub n: [V3; 3],
    /// Unit vector out of the surface.
    pub face: V3,
    /// The node it belongs to (index in [`crate::mdl::Mdl::nodes`]).
    pub node: usize,
    /// The node that carries it: triangles with the same one always move together.
    pub group: usize,
    /// Whether an animation (or a script, by the node's name) can move it.
    pub moves: bool,
    /// Where its texture lets it be seen, with its texture coordinates. `None` is
    /// solid all over.
    pub holes: Option<(Arc<Mask>, [[f32; 2]; 3])>,
}

/// The alpha of a texture that cuts holes or is see-through. Models often have a
/// bodyside that carries on, unseen, across windows and doorways.
#[derive(Debug)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
    /// Alpha from here up can be seen.
    pub seen: u8,
}

impl Mask {
    fn shows(&self, uv: [f32; 2]) -> bool {
        let at = |v: f32, n: usize| ((v.rem_euclid(1.0) * n as f32) as usize).min(n - 1);
        let i = at(uv[1], self.height) * self.width + at(uv[0], self.width);
        self.alpha.get(i).is_none_or(|a| *a >= self.seen)
    }
}

impl Tri {
    /// `None` for a triangle with no area.
    pub fn new(p: [V3; 3], n: Option<[V3; 3]>, node: usize) -> Option<Tri> {
        let c = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        if dot(c, c) < 1e-16 {
            return None;
        }
        let mut face = unit(c);
        // A mirrored node turns the winding round; the normals still know.
        if let Some(n) = n {
            if dot(face, add(add(n[0], n[1]), n[2])) < 0.0 {
                face = scale(face, -1.0);
            }
        }
        Some(Tri {
            p,
            n: n.unwrap_or([face; 3]),
            face,
            node,
            group: node,
            moves: false,
            holes: None,
        })
    }

    /// Whether its texture shows anything at this point (weights of the corners).
    fn seen(&self, w: V3) -> bool {
        let Some((mask, uv)) = &self.holes else {
            return true;
        };
        mask.shows([0, 1].map(|k| w[0] * uv[0][k] + w[1] * uv[1][k] + w[2] * uv[2][k]))
    }
}

/// Where a ray from `from` along `dir` first meets something seen: distance and
/// triangle. Seen from behind counts too, as the preview draws both sides.
pub fn pick(tris: &[Tri], from: V3, dir: V3) -> Option<(f32, usize)> {
    let mut best: Option<(f32, usize)> = None;
    for (i, t) in tris.iter().enumerate() {
        let (e1, e2) = (sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0]));
        let h = cross(dir, e2);
        let det = dot(e1, h);
        if det.abs() < 1e-12 {
            continue;
        }
        let s = sub(from, t.p[0]);
        let u = dot(s, h) / det;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = cross(s, e1);
        let v = dot(dir, q) / det;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let d = dot(e2, q) / det;
        if d > 1e-4 && best.is_none_or(|(b, _)| d < b) && t.seen([1.0 - u - v, u, v]) {
            best = Some((d, i));
        }
    }
    best
}

/// `n`, or the axis it's nearly along. Vehicle liveries are drawn straight from
/// the side, so a decal on a slightly curved bodyside shouldn't lean with it.
pub fn square_to_side(n: V3) -> V3 {
    let n = unit(n);
    let k = (0..3)
        .max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs()))
        .unwrap_or(1);
    if n[k].abs() < 0.8 {
        return n;
    }
    let mut out = [0.0; 3];
    out[k] = n[k].signum();
    out
}

/// The square in space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub center: V3,
    pub right: V3,
    pub up: V3,
    pub normal: V3,
    pub width: f32,
    pub height: f32,
}

impl Frame {
    pub fn new(center: V3, normal: V3, angle_deg: f32, width: f32, height: f32) -> Frame {
        let n = unit(normal);
        // Upright on a side; on a roof or floor the top points to the front (+x).
        let guide = if n[2].abs() > 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let up0 = unit(sub(guide, scale(n, dot(guide, n))));
        let right0 = cross(up0, n);
        let (s, c) = angle_deg.to_radians().sin_cos();
        Frame {
            center,
            right: add(scale(right0, c), scale(up0, s)),
            up: sub(scale(up0, c), scale(right0, s)),
            normal: n,
            width: width.max(0.001),
            height: height.max(0.001),
        }
    }

    /// The same place across the vehicle's middle (y = 0), still reading the
    /// right way round.
    pub fn other_side(&self) -> Frame {
        let m = |v: V3| [v[0], -v[1], v[2]];
        let (up, normal) = (m(self.up), m(self.normal));
        Frame {
            center: m(self.center),
            up,
            normal,
            right: cross(up, normal),
            ..*self
        }
    }

    /// (u, v, height above the square): u and v run 0 to 1, v downwards.
    pub fn local(&self, p: V3) -> V3 {
        let d = sub(p, self.center);
        [
            dot(d, self.right) / self.width + 0.5,
            0.5 - dot(d, self.up) / self.height,
            dot(d, self.normal),
        ]
    }

    pub fn world(&self, l: V3) -> V3 {
        add(
            add(self.center, scale(self.normal, l[2])),
            add(
                scale(self.right, (l[0] - 0.5) * self.width),
                scale(self.up, (0.5 - l[1]) * self.height),
            ),
        )
    }

    /// The square's corners: top left, top right, bottom right, bottom left.
    pub fn corners(&self) -> [V3; 4] {
        [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]].map(|l| self.world(l))
    }
}

/// A piece of the decal, as a triangle list in model space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piece {
    /// The node whose surface it lies on.
    pub node: usize,
    pub positions: Vec<V3>,
    pub normals: Vec<V3>,
    /// Texture coordinates, v downwards from the top of the image.
    pub uvs: Vec<[f32; 2]>,
}

impl Piece {
    pub(super) fn corner(&mut self, p: V3, n: V3, uv: [f32; 2]) {
        self.positions.push(p);
        self.normals.push(n);
        self.uvs.push(uv);
    }
}

/// A part of the image: u0, v0, u1, v1.
pub type Rect = [f32; 4];

/// The parts of the image worth covering.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    /// In rectangles.
    pub rects: Vec<Rect>,
    /// Closer to its outline, in triangles. They may stick out of the image.
    pub parts: Vec<[[f32; 2]; 3]>,
}

impl Cover {
    /// These rectangles and nothing else.
    pub fn rects(rects: &[Rect]) -> Cover {
        let half = |r: &Rect, x: f32, y: f32| [[r[0], r[1]], [r[2], r[3]], [x, y]];
        Cover {
            rects: rects.to_vec(),
            parts: rects
                .iter()
                .flat_map(|r| [half(r, r[2], r[1]), half(r, r[0], r[3])])
                .collect(),
        }
    }

    pub fn whole() -> Cover {
        Cover::rects(&[[0.0, 0.0, 1.0, 1.0]])
    }
}

/// Surfaces turned further away than this (cosine) don't take the decal: they'd
/// smear it.
const MIN_FACING: f32 = 0.26;

/// Press the decal onto `tris`: a piece for every node it lands on. `cover` is
/// what to keep of the image. Empty when there's no surface within reach.
pub fn press(tris: &[Tri], d: &Decal, frame: &Frame, cover: &Cover) -> Vec<Piece> {
    let near = near(tris, d, frame);
    match d.fit {
        Fit::Surface => press_surface(&near, d, frame, &cover.parts),
        Fit::Sheet => press_sheet(&near, d, frame, &cover.rects),
    }
}

/// The triangles that face the square and lie within its reach.
pub(super) fn near<'a>(tris: &'a [Tri], d: &Decal, frame: &Frame) -> Vec<&'a Tri> {
    tris.iter()
        .filter(|t| {
            if dot(t.face, frame.normal) < MIN_FACING {
                return false;
            }
            let l = t.p.map(|p| frame.local(p));
            let outside = |k: usize, lo: f32, hi: f32| {
                l.iter().all(|v| v[k] <= lo) || l.iter().all(|v| v[k] >= hi)
            };
            !outside(0, 0.0, 1.0) && !outside(1, 0.0, 1.0) && !outside(2, -d.reach, d.reach)
        })
        .collect()
}

/// A corner while clipping: (u, v, height) and the surface normal. Finer than the
/// model's own numbers, so that two pieces cut along one line still meet after.
type Corner = ([f64; 3], [f64; 3]);

/// Keep the side of a polygon where `sign * corner[axis] >= sign * at`.
fn clip(poly: &[Corner], axis: usize, sign: f64, at: f64) -> Vec<Corner> {
    clip_by(poly, |c| sign * (c.0[axis] - at))
}

/// Keep what lies in a triangle of the image.
fn clip_to(poly: &[Corner], t: &[[f32; 2]; 3]) -> Vec<Corner> {
    let mut poly = poly.to_vec();
    for k in 0..3 {
        let [a, b, c] = [k, k + 1, k + 2].map(|k| t[k % 3].map(f64::from));
        let off = |p: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        let sign = off(c).signum();
        poly = clip_by(&poly, |c| sign * off([c.0[0], c.0[1]]));
        if poly.len() < 3 {
            return Vec::new();
        }
    }
    poly
}

/// Keep the part of a polygon where `side` is 0 or more.
fn clip_by(poly: &[Corner], side: impl Fn(&Corner) -> f64) -> Vec<Corner> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let b = &poly[(i + 1) % poly.len()];
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(*a);
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            let t = sa / (sa - sb);
            let mix = |x: [f64; 3], y: [f64; 3]| [0, 1, 2].map(|k| x[k] + (y[k] - x[k]) * t);
            out.push((mix(a.0, b.0), mix(a.1, b.1)));
        }
    }
    out
}

/// The piece for `node`, added if it's the first on that node.
fn piece_of(pieces: &mut Vec<Piece>, node: usize) -> &mut Piece {
    let i = pieces
        .iter()
        .position(|p| p.node == node)
        .unwrap_or_else(|| {
            pieces.push(Piece {
                node,
                ..Default::default()
            });
            pieces.len() - 1
        });
    &mut pieces[i]
}

/// Above 0 for corners that run anticlockwise, seen from the front.
fn turn(corners: &[([f64; 3], [f64; 3])]) -> f64 {
    let next = corners.iter().cycle().skip(1);
    corners
        .iter()
        .zip(next)
        .map(|((a, _), (b, _))| a[0] * b[1] - b[0] * a[1])
        .sum()
}

fn press_surface(near: &[&Tri], d: &Decal, frame: &Frame, cover: &[[[f32; 2]; 3]]) -> Vec<Piece> {
    let front = HeightMap::new(near, frame, d.reach, FRONT_CELLS, FRONT_CELLS);
    // What each node takes, in metres along the square's right, up and out of it.
    let mut found: BTreeMap<usize, Vec<Patch>> = BTreeMap::new();
    let square = |v: V3| [dot(v, frame.right), dot(v, frame.up), dot(v, frame.normal)];
    for (i, t) in near.iter().enumerate() {
        let mut start: Vec<Corner> = (0..3)
            .map(|i| (frame.local(t.p[i]).map(f64::from), t.n[i].map(f64::from)))
            .collect();
        for (axis, sign, at) in [
            (0, 1.0, 0.0),
            (0, -1.0, 1.0),
            (1, 1.0, 0.0),
            (1, -1.0, 1.0),
            (2, 1.0, -d.reach as f64),
            (2, -1.0, d.reach as f64),
        ] {
            start = clip(&start, axis, sign, at);
        }
        for part in cover {
            let poly = clip_to(&start, part);
            if poly.len() < 3 {
                continue;
            }
            for poly in front.trim(poly, i, t) {
                let mut corners: Vec<([f64; 3], [f64; 3])> = poly
                    .iter()
                    .map(|(l, n)| {
                        let at = [l[0] * frame.width as f64, -l[1] * frame.height as f64, l[2]];
                        (at, square(unit(n.map(|v| v as f32))).map(f64::from))
                    })
                    .collect();
                if turn(&corners) < 0.0 {
                    corners.reverse();
                }
                found.entry(t.node).or_default().push(Patch {
                    corners,
                    from: i,
                    face: square(t.face).map(f64::from),
                });
            }
        }
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for (node, patches) in found {
        let mut piece = Piece {
            node,
            ..Default::default()
        };
        for (p, n) in tidy(&patches).into_iter().flatten() {
            let uv = [
                (p[0] / frame.width as f64).clamp(0.0, 1.0) as f32,
                (-p[1] / frame.height as f64).clamp(0.0, 1.0) as f32,
            ];
            let n = n.map(|v| v as f32);
            let n = unit(add(
                add(scale(frame.right, n[0]), scale(frame.up, n[1])),
                scale(frame.normal, n[2]),
            ));
            let at = frame.world([uv[0], uv[1], p[2] as f32]);
            piece.corner(add(at, scale(n, d.offset)), n, uv);
        }
        pieces.push(piece);
    }
    pieces.retain(|p| !p.positions.is_empty());
    pieces
}

/// Squares along each side of the grid that tells what's in front.
const FRONT_CELLS: usize = 96;
/// Surface further than this (metres) behind another one is hidden by it; closer
/// together they're in the same place.
const HIDDEN: f32 = 0.004;
/// Squares along the longer side of a sheet.
const SHEET_CELLS: f32 = 48.0;
/// Grooves up to this wide (metres) are bridged.
const BRIDGE: f32 = 0.06;
/// A sheet isn't joined between two nodes over a step deeper than this (metres).
const FLAP: f32 = 0.05;

/// A triangle flattened onto the decal's grid.
struct Flat([V3; 3], f32);

impl Flat {
    fn new(t: &Tri, frame: &Frame, nx: usize, ny: usize) -> Option<Flat> {
        let l = t.p.map(|p| {
            let l = frame.local(p);
            [l[0] * nx as f32, l[1] * ny as f32, l[2]]
        });
        let area =
            (l[1][0] - l[0][0]) * (l[2][1] - l[0][1]) - (l[2][0] - l[0][0]) * (l[1][1] - l[0][1]);
        (area.abs() >= 1e-9).then_some(Flat(l, area))
    }

    /// Weights of the corners at a grid point, all positive inside.
    fn weights(&self, x: f32, y: f32) -> V3 {
        let l = &self.0;
        let edge =
            |a: V3, b: V3| ((b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])) / self.1;
        [edge(l[1], l[2]), edge(l[2], l[0]), edge(l[0], l[1])]
    }

    fn height(&self, w: V3) -> f32 {
        w[0] * self.0[0][2] + w[1] * self.0[1][2] + w[2] * self.0[2][2]
    }
}

/// What the decal sees at one grid point.
#[derive(Clone, Copy)]
struct Top {
    /// Index of the triangle.
    tri: usize,
    node: usize,
    group: usize,
    moves: bool,
    z: f32,
}

impl Top {
    /// Whether this one takes the decal rather than `other`: the outermost. Of two in the same place, the one that
    /// moves, so nothing is left hanging in a doorway.
    fn beats(&self, other: &Top) -> bool {
        if self.moves != other.moves && (self.z - other.z).abs() <= HIDDEN {
            return self.moves;
        }
        self.z > other.z
    }
}

/// How a triangle fares at a grid point.
#[derive(Clone, Copy, PartialEq)]
enum Claim {
    Takes,
    /// Behind something that moves with it.
    Hidden,
    /// Another surface takes the decal here, or it's see-through.
    Lost,
}

/// The surface the decal lands on, on a grid of points.
pub(super) struct HeightMap {
    nx: usize,
    ny: usize,
    top: Vec<Option<Top>>,
    flat: Vec<Option<Flat>>,
}

impl HeightMap {
    fn at(&self, x: usize, y: usize) -> usize {
        y * (self.nx + 1) + x
    }

    pub(super) fn new(near: &[&Tri], frame: &Frame, reach: f32, nx: usize, ny: usize) -> HeightMap {
        let mut m = HeightMap {
            nx,
            ny,
            top: vec![None; (nx + 1) * (ny + 1)],
            flat: near.iter().map(|t| Flat::new(t, frame, nx, ny)).collect(),
        };
        for (tri, t) in near.iter().enumerate() {
            let Some(f) = &m.flat[tri] else { continue };
            let Some((xs, ys)) = m.span(f.0.iter().copied()) else {
                continue;
            };
            for y in ys {
                for x in xs.clone() {
                    let w = f.weights(x as f32, y as f32);
                    if w.iter().any(|v| *v < -1e-4) {
                        continue;
                    }
                    let z = f.height(w);
                    if z.abs() > reach || !t.seen(w) {
                        continue;
                    }
                    let new = Top {
                        tri,
                        node: t.node,
                        group: t.group,
                        moves: t.moves,
                        z,
                    };
                    let i = m.at(x, y);
                    if m.top[i].is_none_or(|old| new.beats(&old)) {
                        m.top[i] = Some(new);
                    }
                }
            }
        }
        m
    }

    /// How high the surface is above the square at a grid point.
    pub(super) fn height(&self, x: usize, y: usize) -> Option<f32> {
        self.top[self.at(x, y)].map(|t| t.z)
    }

    /// The node most of the surface belongs to.
    pub(super) fn main_node(&self) -> Option<usize> {
        let mut counts = std::collections::BTreeMap::<usize, usize>::new();
        for t in self.top.iter().flatten() {
            *counts.entry(t.node).or_default() += 1;
        }
        counts.into_iter().max_by_key(|(_, n)| *n).map(|(n, _)| n)
    }

    /// The grid points in the box around `points`, given in grid units.
    fn span(
        &self,
        points: impl Iterator<Item = V3>,
    ) -> Option<(RangeInclusive<usize>, RangeInclusive<usize>)> {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in points {
            for k in 0..2 {
                (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
            }
        }
        let range = |k: usize, n: usize| {
            (hi[k] >= 0.0).then(|| lo[k].ceil().max(0.0) as usize..=(hi[k].floor() as usize).min(n))
        };
        Some((range(0, self.nx)?, range(1, self.ny)?))
    }

    fn claim(&self, tri: usize, t: &Tri, f: &Flat, x: usize, y: usize) -> Claim {
        let w = f.weights(x as f32, y as f32);
        if !t.seen(w) {
            return Claim::Lost;
        }
        let Some(top) = self.top[self.at(x, y)].filter(|top| top.tri != tri) else {
            return Claim::Takes;
        };
        let z = f.height(w);
        if top.group == t.group {
            if top.z > z + HIDDEN {
                Claim::Hidden
            } else {
                Claim::Takes
            }
        } else if top.z >= z - HIDDEN {
            Claim::Lost
        } else {
            Claim::Takes
        }
    }

    /// The parts of `poly`, cut from triangle `tri`, that take the decal.
    fn trim(&self, poly: Vec<Corner>, tri: usize, t: &Tri) -> Vec<Vec<Corner>> {
        let Some(f) = &self.flat[tri] else {
            return vec![poly];
        };
        let grid = |p: [f64; 3]| {
            let p = p.map(|v| v as f32);
            [p[0] * self.nx as f32, p[1] * self.ny as f32, p[2]]
        };
        let mut out = Vec::new();
        let mut todo = vec![poly];
        while let Some(poly) = todo.pop() {
            let on_grid: Vec<V3> = poly.iter().map(|c| grid(c.0)).collect();
            let Some((xs, ys)) = self.span(on_grid.iter().copied()) else {
                continue;
            };
            // How many points of the grid inside it make each claim.
            let (mut takes, mut hidden, mut lost) = (0, 0, 0);
            let mut count = |c: Claim| match c {
                Claim::Takes => takes += 1,
                Claim::Hidden => hidden += 1,
                Claim::Lost => lost += 1,
            };
            for y in ys {
                for x in xs.clone() {
                    if inside(&on_grid, [x as f32, y as f32]) {
                        count(self.claim(tri, t, f, x, y));
                    }
                }
            }
            let size = |k: usize| {
                let v = poly.iter().map(|c| c.0[k]);
                let (lo, hi) = (
                    v.clone().fold(f64::MAX, f64::min),
                    v.fold(f64::MIN, f64::max),
                );
                (hi - lo, (hi + lo) * 0.5)
            };
            let (w, h) = (size(0), size(1));
            let (gw, gh) = (w.0 * self.nx as f64, h.0 * self.ny as f64);
            if takes + hidden + lost == 0 {
                // Smaller than the grid: it goes when all four points around do.
                let mid = scale(
                    poly.iter()
                        .fold([0.0; 3], |a, c| add(a, c.0.map(|v| v as f32))),
                    1.0 / poly.len() as f32,
                );
                let cell = |v: f32, n: usize| ((v * n as f32).max(0.0) as usize).min(n - 1);
                let (x, y) = (cell(mid[0], self.nx), cell(mid[1], self.ny));
                if [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
                    .iter()
                    .any(|(x, y)| self.claim(tri, t, f, *x, *y) == Claim::Takes)
                {
                    out.push(poly);
                }
            } else if takes == 0 {
            } else if lost == 0 || gw.max(gh) <= 1.0 {
                out.push(poly);
            } else {
                let (axis, middle) = if gw >= gh { (0, w.1) } else { (1, h.1) };
                for sign in [1.0, -1.0] {
                    let half = clip(&poly, axis, sign, middle);
                    if half.len() >= 3 {
                        todo.push(half);
                    }
                }
            }
        }
        out
    }
}

/// Whether a point is well inside a convex polygon, both in grid units. Points
/// along the edges don't count: the next panel starts there.
fn inside(poly: &[V3], p: [f32; 2]) -> bool {
    let (mut left, mut right) = (false, false);
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if len < 1e-4 {
            continue;
        }
        let away = (dx * (p[1] - a[1]) - dy * (p[0] - a[0])) / len;
        left |= away > -0.1;
        right |= away < 0.1;
    }
    !(left && right)
}

fn press_sheet(near: &[&Tri], d: &Decal, frame: &Frame, cover: &[Rect]) -> Vec<Piece> {
    let step = (frame.width.max(frame.height) / SHEET_CELLS).max(0.005);
    let nx = (frame.width / step).ceil().max(1.0) as usize;
    let ny = (frame.height / step).ceil().max(1.0) as usize;
    let at = |x: usize, y: usize| y * (nx + 1) + x;
    let count = (nx + 1) * (ny + 1);
    let top = HeightMap::new(near, frame, d.reach, nx, ny).top;
    let h: Vec<f32> = top
        .iter()
        .map(|t| t.map_or(f32::NEG_INFINITY, |t| t.z))
        .collect();
    let owner: Vec<Option<usize>> = top.iter().map(|t| t.map(|t| t.node)).collect();
    let r = ((BRIDGE * 0.5 / step).ceil() as usize).clamp(1, 6);
    // Closing: spread the high points, then pull back. Narrow dips and small holes
    // fill in, everything else keeps its height.
    let sweep = |src: &[f32], grow: bool| -> Vec<f32> {
        let better = |a: f32, b: f32| if grow { a.max(b) } else { a.min(b) };
        let start = if grow {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        };
        let mut mid = vec![start; count];
        for y in 0..=ny {
            for x in 0..=nx {
                mid[at(x, y)] = (x.saturating_sub(r)..=(x + r).min(nx))
                    .fold(start, |a, i| better(a, src[at(i, y)]));
            }
        }
        let mut out = vec![start; count];
        for y in 0..=ny {
            for x in 0..=nx {
                out[at(x, y)] = (y.saturating_sub(r)..=(y + r).min(ny))
                    .fold(start, |a, j| better(a, mid[at(x, j)]));
            }
        }
        out
    };
    let h = sweep(&sweep(&h, true), false);
    let (sx, sy) = (frame.width / nx as f32, frame.height / ny as f32);
    let slope = |a: f32, b: f32, m: f32, len: f32| match (a.is_finite(), b.is_finite()) {
        (true, true) => (b - a) / (2.0 * len),
        (true, false) => (m - a) / len,
        (false, true) => (b - m) / len,
        _ => 0.0,
    };
    let none = f32::NEG_INFINITY;
    let point = |x: usize, y: usize| {
        let m = h[at(x, y)];
        let gx = slope(
            if x > 0 { h[at(x - 1, y)] } else { none },
            if x < nx { h[at(x + 1, y)] } else { none },
            m,
            sx,
        );
        let gy = slope(
            if y > 0 { h[at(x, y - 1)] } else { none },
            if y < ny { h[at(x, y + 1)] } else { none },
            m,
            sy,
        );
        // v runs down, so a rise along v is a rise against `up`.
        let n = unit(add(
            frame.normal,
            add(scale(frame.right, -gx), scale(frame.up, gy)),
        ));
        let uv = [x as f32 / nx as f32, y as f32 / ny as f32];
        let p = add(frame.world([uv[0], uv[1], m]), scale(n, d.offset));
        (p, n, uv)
    };
    // Bridged points belong to the closest surface.
    let owner_near = |x: usize, y: usize| -> Option<usize> {
        let (x0, x1) = (x.saturating_sub(r), (x + r).min(nx));
        let (y0, y1) = (y.saturating_sub(r), (y + r).min(ny));
        (y0..=y1)
            .flat_map(|j| (x0..=x1).map(move |i| (i, j)))
            .filter_map(|(i, j)| {
                owner[at(i, j)].map(|o| (i.abs_diff(x).pow(2) + j.abs_diff(y).pow(2), o))
            })
            .min()
            .map(|(_, o)| o)
    };
    let mut pieces: Vec<Piece> = Vec::new();
    for y in 0..ny {
        for x in 0..nx {
            let (u0, u1) = (x as f32 / nx as f32, (x + 1) as f32 / nx as f32);
            let (v0, v1) = (y as f32 / ny as f32, (y + 1) as f32 / ny as f32);
            let wanted = cover
                .iter()
                .any(|r| r[0] < u1 && r[2] > u0 && r[1] < v1 && r[3] > v0);
            let q = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
            if !wanted || q.iter().any(|(x, y)| !h[at(*x, *y)].is_finite()) {
                continue;
            }
            // The node most of its corners lie on, so a door takes its part along.
            let owners = q.map(|(x, y)| owner_near(x, y));
            let Some(node) = owners
                .iter()
                .flatten()
                .max_by_key(|o| owners.iter().filter(|p| **p == Some(**o)).count())
            else {
                continue;
            };
            // From a door down to a wall deeper in: a flap in the air once it opens.
            let depth = q.map(|(x, y)| h[at(x, y)]);
            let step = depth.iter().fold(f32::MIN, |a, v| a.max(*v))
                - depth.iter().fold(f32::MAX, |a, v| a.min(*v));
            if step > FLAP && owners.iter().any(|o| *o != Some(*node)) {
                continue;
            }
            let c = q.map(|(x, y)| point(x, y));
            let piece = piece_of(&mut pieces, *node);
            for i in [0, 3, 2, 0, 2, 1] {
                piece.corner(c[i].0, c[i].1, c[i].2);
            }
        }
    }
    pieces
}

/// Pieces of one node as a mesh in that node's own space, each with its frame's
/// `right`. `inverse` undoes the node's placement (column-major), `flip_v` turns
/// the texture upside down.
pub fn to_mesh(pieces: &[(&Piece, V3)], inverse: &[f64; 16], flip_v: bool) -> RawMesh {
    let at = |v: V3, w: f64| -> V3 {
        [0, 1, 2].map(|r| {
            (inverse[r] * v[0] as f64
                + inverse[4 + r] * v[1] as f64
                + inverse[8 + r] * v[2] as f64
                + inverse[12 + r] * w) as f32
        })
    };
    // In the order the game's own meshes use.
    let mut attrs = [("position", 3), ("uv0", 2), ("normal", 3), ("tangent", 4)]
        .map(|(n, c)| RawAttr::new(n, c));
    let mut seen: [std::collections::HashMap<Vec<u32>, u32>; 4] = Default::default();
    let mut lists: [Vec<u32>; 4] = Default::default();
    for (piece, right) in pieces {
        for i in 0..piece.positions.len() {
            let [u, v] = piece.uvs[i];
            let n = unit(at(piece.normals[i], 0.0));
            // Along the image's right, flat on the surface.
            let r = at(right_of(*right, piece.normals[i]), 0.0);
            let t = unit(sub(r, scale(n, dot(r, n))));
            // v runs down the image, so the third axis is mirrored.
            let w = if flip_v { 1.0 } else { -1.0 };
            let items: [Vec<f32>; 4] = [
                at(piece.positions[i], 1.0).to_vec(),
                vec![u, if flip_v { 1.0 - v } else { v }],
                n.to_vec(),
                vec![t[0], t[1], t[2], w],
            ];
            for (k, item) in items.iter().enumerate() {
                let key: Vec<u32> = item.iter().map(|f| f.to_bits()).collect();
                let ix = *seen[k].entry(key).or_insert_with(|| attrs[k].push(item));
                lists[k].push(ix);
            }
        }
    }
    let names: Vec<String> = attrs.iter().map(|a| a.name.clone()).collect();
    RawMesh {
        attrs: attrs.into(),
        submeshes: vec![RawSubMesh {
            indices: names.into_iter().zip(lists).collect(),
            extra: Vec::new(),
        }],
        extra: Vec::new(),
    }
}

fn right_of(right: V3, n: V3) -> V3 {
    sub(right, scale(n, dot(right, n)))
}

#[cfg(test)]
mod tests {
    use super::super::check;
    use super::*;

    fn quad(p: [V3; 4], node: usize) -> Vec<Tri> {
        [[0, 1, 2], [0, 2, 3]]
            .iter()
            .filter_map(|t| Tri::new(t.map(|i| p[i]), None, node))
            .collect()
    }

    /// A bodyside at y = -1.5 facing -y, x -10..10, leaning in above z = 2.
    fn side() -> Vec<Tri> {
        let mut t = quad(
            [
                [-10., -1.5, 0.],
                [10., -1.5, 0.],
                [10., -1.5, 2.],
                [-10., -1.5, 2.],
            ],
            1,
        );
        t.extend(quad(
            [
                [-10., -1.5, 2.],
                [10., -1.5, 2.],
                [10., -1.2, 3.],
                [-10., -1.2, 3.],
            ],
            2,
        ));
        // The far side, which must never take it.
        t.extend(quad(
            [
                [10., 1.5, 0.],
                [-10., 1.5, 0.],
                [-10., 1.5, 3.],
                [10., 1.5, 3.],
            ],
            3,
        ));
        t
    }

    fn area(p: &Piece) -> f32 {
        p.positions
            .chunks(3)
            .map(|t| {
                let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                dot(c, c).sqrt() * 0.5
            })
            .sum()
    }

    fn decal(fit: Fit) -> Decal {
        Decal {
            center: [3.0, -1.5, 2.0],
            width: 2.0,
            height: 1.0,
            fit,
            ..Default::default()
        }
    }

    #[test]
    fn frame_reads_the_right_way_round() {
        // Looking at the -y side from outside, +x is on the right.
        let f = Frame::new([0.; 3], [0., -1., 0.], 0.0, 2.0, 1.0);
        assert_eq!((f.right, f.up), ([1., 0., 0.], [0., 0., 1.]));
        let o = f.other_side();
        assert_eq!((o.normal, o.right), ([0., 1., 0.], [-1., 0., 0.]));
        assert_eq!(
            f.local(f.world([0.25, 0.75, 0.1]))
                .map(|v| (v * 100.).round()),
            [25., 75., 10.]
        );
        // Anticlockwise: the right end goes up.
        let r = Frame::new([0.; 3], [0., -1., 0.], 90.0, 1.0, 1.0);
        assert!(r.right[2] > 0.99, "{r:?}");
    }

    #[test]
    fn follows_the_lean_and_splits_by_node() {
        let d = decal(Fit::Surface);
        let p = press(&side(), &d, &d.frames()[0], &Cover::whole());
        assert_eq!(p.iter().map(|p| p.node).collect::<Vec<_>>(), [1, 2]);
        assert!((area(&p[0]) - 1.0).abs() < 1e-3);
        // Half a metre up the lean is longer than half a metre.
        let slant = (1.0f32 + 0.3 * 0.3).sqrt();
        assert!((area(&p[1]) - slant).abs() < 1e-3, "{}", area(&p[1]));
        for v in &p[0].positions {
            assert!((v[1] + 1.505).abs() < 1e-5, "{v:?}");
        }
        // Texture: the left edge (-x) is u = 0 and the bottom is v = 1.
        let i = (0..p[0].uvs.len())
            .find(|i| p[0].uvs[*i] == [0.0, 1.0])
            .unwrap();
        assert!(
            (p[0].positions[i][0] - 2.0).abs() < 1e-4 && (p[0].positions[i][2] - 1.5).abs() < 1e-4
        );
        // Every triangle faces out.
        for q in &p {
            for (t, n) in q.positions.chunks(3).zip(q.normals.chunks(3)) {
                assert!(dot(cross(sub(t[1], t[0]), sub(t[2], t[0])), n[0]) > 0.0);
            }
        }
    }

    #[test]
    fn only_covers_the_parts_asked_for() {
        let d = decal(Fit::Surface);
        let p = press(
            &side(),
            &d,
            &d.frames()[0],
            &Cover::rects(&[[0.0, 0.5, 0.25, 1.0]]),
        );
        assert_eq!(p.len(), 1);
        assert!((area(&p[0]) - 0.25).abs() < 1e-3);
    }

    #[test]
    fn sheet_bridges_a_groove() {
        // Two panels with a 4 cm gap and a floor 10 cm deeper behind it.
        let mut t = quad(
            [
                [-2., -1.5, 0.],
                [-0.02, -1.5, 0.],
                [-0.02, -1.5, 3.],
                [-2., -1.5, 3.],
            ],
            1,
        );
        t.extend(quad(
            [
                [0.02, -1.5, 0.],
                [2., -1.5, 0.],
                [2., -1.5, 3.],
                [0.02, -1.5, 3.],
            ],
            1,
        ));
        t.extend(quad(
            [
                [-2., -1.4, 0.],
                [2., -1.4, 0.],
                [2., -1.4, 3.],
                [-2., -1.4, 3.],
            ],
            1,
        ));
        let mut d = decal(Fit::Sheet);
        d.center = [0.0, -1.5, 1.5];
        d.width = 1.0;
        let p = press(&t, &d, &d.frames()[0], &Cover::whole());
        assert_eq!(p.len(), 1);
        assert!((area(&p[0]) - 1.0).abs() < 1e-3);
        assert!(p[0].positions.iter().all(|v| (v[1] + 1.505).abs() < 1e-4));
        for (t, n) in p[0].positions.chunks(3).zip(p[0].normals.chunks(3)) {
            assert!(dot(cross(sub(t[1], t[0]), sub(t[2], t[0])), n[0]) > 0.0);
        }
    }

    /// Two flat layers of wall behind a door that covers x -0.5..0.5.
    fn door_over_walls() -> Vec<Tri> {
        let wall = |y: f32, x: f32, node: usize| {
            quad([[-x, y, 0.], [x, y, 0.], [x, y, 3.], [-x, y, 3.]], node)
        };
        // The walls come first, as a body node before its doors does.
        let mut t = wall(-1.3, 2.0, 1);
        t.extend(wall(-1.4, 2.0, 1));
        t.extend(wall(-1.5, 0.5, 2));
        t
    }

    #[test]
    fn a_decal_on_a_door_belongs_to_the_door_alone() {
        for fit in [Fit::Surface, Fit::Sheet] {
            let mut d = decal(fit);
            d.center = [0.0, -1.5, 1.5];
            (d.width, d.height) = (0.8, 0.4);
            let p = press(&door_over_walls(), &d, &d.frames()[0], &Cover::whole());
            let nodes: Vec<_> = p.iter().map(|p| p.node).collect();
            assert_eq!(nodes, [2], "{fit:?}");
            assert!((area(&p[0]) - 0.32).abs() < 1e-3);
        }
    }

    /// A bodyside that carries on over the doorway, where its texture is clear, a
    /// little in front of (or behind) a door that covers x -0.5..0.5.
    fn painted_doorway(gap: f32) -> Vec<Tri> {
        let wall = |y: f32, x: f32, node: usize| {
            quad([[-x, y, 0.], [x, y, 0.], [x, y, 3.], [-x, y, 3.]], node)
        };
        // Four texels across x -2..2: the middle two, x -1..1, are clear.
        let mask = Arc::new(Mask {
            width: 4,
            height: 1,
            alpha: vec![255, 0, 0, 255],
            seen: 128,
        });
        let mut t = wall(-1.5 - gap, 2.0, 1);
        for t in &mut t {
            t.holes = Some((mask.clone(), t.p.map(|p| [p[0] / 4.0 + 0.5, 0.5])));
        }
        t.extend(
            wall(-1.5, 0.98, 2)
                .into_iter()
                .map(|t| Tri { moves: true, ..t }),
        );
        t
    }

    #[test]
    fn an_unseen_bodyside_over_a_door_takes_nothing() {
        for fit in [Fit::Surface, Fit::Sheet] {
            for gap in [-0.02, 0.0, 0.001, 0.02] {
                let mut d = decal(fit);
                d.center = [0.0, -1.5, 1.5];
                (d.width, d.height) = (0.8, 0.4);
                let t = painted_doorway(gap);
                let p = press(&t, &d, &d.frames()[0], &Cover::whole());
                let nodes: Vec<_> = p.iter().map(|p| p.node).collect();
                assert_eq!(nodes, [2], "{fit:?} {gap}");
                assert!((area(&p[0]) - 0.32).abs() < 1e-3);
                // Half over the bodyside's painted part: each takes its own half.
                d.center[0] = 1.0;
                let p = press(&t, &d, &d.frames()[0], &Cover::whole());
                assert_eq!(p.len(), 2, "{fit:?} {gap}");
                for q in &p {
                    assert!((area(q) - 0.16).abs() < 0.02, "{fit:?} {gap} {}", area(q));
                }
            }
        }
        let (_, i) = pick(&painted_doorway(0.02), [0., -20., 1.], [0., 1., 0.]).unwrap();
        assert_eq!(painted_doorway(0.02)[i].node, 2);
    }

    #[test]
    fn of_two_surfaces_in_one_place_the_moving_one_wins() {
        let mut t = door_over_walls();
        t.extend(quad(
            [
                [-2., -1.501, 0.],
                [2., -1.501, 0.],
                [2., -1.501, 3.],
                [-2., -1.501, 3.],
            ],
            3,
        ));
        for t in &mut t {
            t.moves = t.node == 2;
        }
        let mut d = decal(Fit::Surface);
        d.center = [0.0, -1.5, 1.5];
        (d.width, d.height) = (0.8, 0.4);
        let p = press(&t, &d, &d.frames()[0], &Cover::whole());
        assert_eq!(p.iter().map(|p| p.node).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn a_sheet_across_a_door_is_split() {
        let mut d = decal(Fit::Sheet);
        d.center = [0.5, -1.5, 1.5];
        d.width = 1.0;
        let p = press(&door_over_walls(), &d, &d.frames()[0], &Cover::whole());
        assert_eq!(p.len(), 2);
        for q in &p {
            // The step itself takes one row of squares, about 2 cm.
            assert!((area(q) - 0.5).abs() < 0.03, "{} {}", q.node, area(q));
        }
    }

    #[test]
    fn mesh_is_valid_and_in_the_nodes_space() {
        let d = decal(Fit::Surface);
        let f = d.frames()[0];
        let p = press(&side(), &d, &f, &Cover::whole());
        // The node sits 3 m along x, so its space starts there.
        let mut inv = crate::mdl::IDENTITY;
        inv[12] = -3.0;
        let m = to_mesh(&[(&p[0], f.right)], &inv, false);
        m.check().unwrap();
        let (src, blob) = m.write();
        assert_eq!(RawMesh::read(&src, &blob).unwrap(), m);
        let xs: Vec<f32> = m
            .attr("position")
            .unwrap()
            .data
            .chunks(3)
            .map(|c| c[0])
            .collect();
        assert!(xs.iter().all(|x| x.abs() < 1.001), "{xs:?}");
        assert_eq!(
            m.attr("tangent").unwrap().get(0).unwrap(),
            [1.0, 0.0, 0.0, -1.0]
        );
    }

    /// A bodyside in 20 x 12 panels that curves in above z = 1.8.
    fn body() -> Vec<Tri> {
        let y = |z: f32| -1.5 + 0.4 * (z - 1.8).max(0.0).powi(2);
        let n = |z: f32| unit([0.0, -1.0, 0.8 * (z - 1.8).max(0.0)]);
        let mut out = Vec::new();
        for i in 0..20 {
            for j in 0..12 {
                let (x0, x1) = (i as f32 * 0.37 - 3.0, (i + 1) as f32 * 0.37 - 3.0);
                let (z0, z1) = (j as f32 * 0.23, (j + 1) as f32 * 0.23);
                let p = [
                    [x0, y(z0), z0],
                    [x1, y(z0), z0],
                    [x1, y(z1), z1],
                    [x0, y(z1), z1],
                ];
                for t in [[0, 1, 2], [0, 2, 3]] {
                    let p = t.map(|i| p[i]);
                    out.extend(Tri::new(p, Some(p.map(|p| n(p[2]))), 1));
                }
            }
        }
        out
    }

    /// Covers a disc, as the squares of a round logo do.
    fn disc() -> Cover {
        let img = image::RgbaImage::from_fn(480, 480, |x, y| {
            let r = (x as f32 - 240.0).hypot(y as f32 - 240.0);
            image::Rgba([9, 9, 9, if r < 230.0 { 255 } else { 0 }])
        });
        crate::decal::art::Art::new(img).unwrap().cover_for(false)
    }

    #[test]
    fn meshes_are_clean() {
        // What the pieces have to be: triangles at most, and their area.
        for (fit, z, cover, most) in [
            // The panels underneath don't matter where they lie in one plane.
            (Fit::Surface, 1.0, Cover::whole(), 2),
            (Fit::Surface, 1.0, disc(), 40),
            (Fit::Surface, 2.0, Cover::whole(), 60),
            (Fit::Surface, 2.0, disc(), 75),
            (Fit::Sheet, 2.0, disc(), 4100),
        ] {
            let mut d = decal(fit);
            d.center = [0.3, -1.5, z];
            (d.width, d.height) = (1.1, 1.1);
            let p = press(&body(), &d, &d.frames()[0], &cover);
            let r = check::report(&p[0]);
            assert!(r.triangles <= most, "{z} {r:?}");
            assert_eq!((r.loose, r.crowded), (0, 0), "{z} {r:?}");
            assert!(r.narrow * 3 <= r.triangles, "{z} {r:?}");
            // Nothing is missing: seen from the front it's the image's own area.
            let seen: f32 = (p[0].positions.chunks(3))
                .map(|t| cross(sub(t[1], t[0]), sub(t[2], t[0]))[1].abs() * 0.5)
                .sum();
            let want = if cover == Cover::whole() {
                1.21
            } else {
                seen.clamp(0.95, 1.21)
            };
            assert!((seen - want).abs() < 0.012, "{z} {seen}");
        }
    }

    #[test]
    fn picks_the_nearest_surface_and_squares_up() {
        let (d, i) = pick(&side(), [0., -20., 1.], [0., 1., 0.]).unwrap();
        assert!((d - 18.5).abs() < 1e-3 && i < 2);
        assert_eq!(square_to_side([0.05, -0.95, 0.3]), [0.0, -1.0, 0.0]);
        let slanted = unit([0.7, 0.0, 0.7]);
        assert_eq!(square_to_side(slanted), unit(slanted));
    }
}
