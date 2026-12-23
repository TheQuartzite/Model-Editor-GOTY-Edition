//! Pressing a square onto a surface.

use super::{Decal, Fit};
use crate::msh::{RawAttr, RawMesh, RawSubMesh};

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
#[derive(Debug, Clone, Copy)]
pub struct Tri {
    pub p: [V3; 3],
    pub n: [V3; 3],
    /// Unit vector out of the surface.
    pub face: V3,
    /// The node it belongs to (index in [`crate::mdl::Mdl::nodes`]).
    pub node: usize,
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
        })
    }
}

/// Where a ray from `from` along `dir` first meets the surface: distance and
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
        if d > 1e-4 && best.is_none_or(|(b, _)| d < b) {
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
    fn corner(&mut self, p: V3, n: V3, uv: [f32; 2]) {
        self.positions.push(p);
        self.normals.push(n);
        self.uvs.push(uv);
    }
}

/// A part of the image worth covering: u0, v0, u1, v1.
pub type Rect = [f32; 4];
pub const WHOLE: &[Rect] = &[[0.0, 0.0, 1.0, 1.0]];

/// Surfaces turned further away than this (cosine) don't take the decal: they'd
/// smear it.
const MIN_FACING: f32 = 0.26;

/// Press the decal onto `tris`: a piece for every node it lands on. `cover` lists
/// the parts of the image to keep. Empty when there's no surface within reach.
pub fn press(tris: &[Tri], d: &Decal, frame: &Frame, cover: &[Rect]) -> Vec<Piece> {
    let near: Vec<&Tri> = tris
        .iter()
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
        .collect();
    match d.fit {
        Fit::Surface => press_surface(&near, d, frame, cover),
        Fit::Sheet => press_sheet(&near, d, frame, cover),
    }
}

/// A corner while clipping: (u, v, height) and the surface normal.
type Corner = (V3, V3);

/// Keep the side of a polygon where `sign * corner[axis] >= sign * at`.
fn clip(poly: &[Corner], axis: usize, sign: f32, at: f32) -> Vec<Corner> {
    let side = |c: &Corner| sign * (c.0[axis] - at);
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let b = &poly[(i + 1) % poly.len()];
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(*a);
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            let t = sa / (sa - sb);
            let mix = |x: V3, y: V3| add(x, scale(sub(y, x), t));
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

fn press_surface(near: &[&Tri], d: &Decal, frame: &Frame, cover: &[Rect]) -> Vec<Piece> {
    let front = HeightMap::new(near, frame, d.reach, FRONT_CELLS, FRONT_CELLS);
    let mut pieces: Vec<Piece> = Vec::new();
    for t in near {
        let start: Vec<Corner> = (0..3).map(|i| (frame.local(t.p[i]), t.n[i])).collect();
        for r in cover {
            let mut poly = start.clone();
            for (axis, sign, at) in [
                (0, 1.0, r[0]),
                (0, -1.0, r[2]),
                (1, 1.0, r[1]),
                (1, -1.0, r[3]),
                (2, 1.0, -d.reach),
                (2, -1.0, d.reach),
            ] {
                poly = clip(&poly, axis, sign, at);
                if poly.len() < 3 {
                    break;
                }
            }
            if poly.len() < 3 {
                continue;
            }
            // The wall behind a door mustn't show the decal once the door opens.
            // Corners are drawn in a little: they often touch the next surface.
            let n = poly.len() as f32;
            let mid = scale(poly.iter().fold([0.0; 3], |a, c| add(a, c.0)), 1.0 / n);
            let mut points: Vec<V3> = poly
                .iter()
                .map(|c| add(mid, scale(sub(c.0, mid), 0.95)))
                .collect();
            points.push(mid);
            if front.covers(&points) {
                continue;
            }
            let corners: Vec<(V3, V3, [f32; 2])> = poly
                .iter()
                .map(|(l, n)| {
                    let n = unit(*n);
                    (
                        add(frame.world(*l), scale(n, d.offset)),
                        n,
                        [l[0].clamp(0.0, 1.0), l[1].clamp(0.0, 1.0)],
                    )
                })
                .collect();
            let piece = piece_of(&mut pieces, t.node);
            for k in 1..corners.len() - 1 {
                let (a, mut b, mut c) = (corners[0], corners[k], corners[k + 1]);
                let area = cross(sub(b.0, a.0), sub(c.0, a.0));
                // Slivers from clipping along an edge.
                if dot(area, area) < 1e-16 {
                    continue;
                }
                if dot(area, t.face) < 0.0 {
                    std::mem::swap(&mut b, &mut c);
                }
                for v in [a, b, c] {
                    piece.corner(v.0, v.1, v.2);
                }
            }
        }
    }
    pieces.retain(|p| !p.positions.is_empty());
    pieces
}

/// Squares along each side of the grid that tells what's in front.
const FRONT_CELLS: usize = 96;
/// Surface this far (metres) behind another one is hidden by it.
const HIDDEN: f32 = 0.004;
/// Squares along the longer side of a sheet.
const SHEET_CELLS: f32 = 48.0;
/// Grooves up to this wide (metres) are bridged.
const BRIDGE: f32 = 0.06;
/// A sheet isn't joined between two nodes over a step deeper than this (metres).
const FLAP: f32 = 0.05;

/// The outermost surface seen through the decal, on a grid of points.
struct HeightMap {
    nx: usize,
    ny: usize,
    /// Per point: the height, or minus infinity where there's no surface.
    h: Vec<f32>,
    /// Per point: the node that surface belongs to.
    owner: Vec<Option<usize>>,
}

impl HeightMap {
    fn at(&self, x: usize, y: usize) -> usize {
        y * (self.nx + 1) + x
    }

    fn new(near: &[&Tri], frame: &Frame, reach: f32, nx: usize, ny: usize) -> HeightMap {
        let count = (nx + 1) * (ny + 1);
        let mut m = HeightMap {
            nx,
            ny,
            h: vec![f32::NEG_INFINITY; count],
            owner: vec![None; count],
        };
        for t in near {
            let l = t.p.map(|p| {
                let l = frame.local(p);
                [l[0] * nx as f32, l[1] * ny as f32, l[2]]
            });
            let lo = |k: usize| {
                l.iter()
                    .map(|v| v[k])
                    .fold(f32::MAX, f32::min)
                    .ceil()
                    .max(0.0) as usize
            };
            let hi = |k: usize, n: usize| {
                let far = l.iter().map(|v| v[k]).fold(f32::MIN, f32::max).floor();
                if far < 0.0 {
                    None
                } else {
                    Some((far as usize).min(n))
                }
            };
            let (Some(x1), Some(y1)) = (hi(0, nx), hi(1, ny)) else {
                continue;
            };
            let area = (l[1][0] - l[0][0]) * (l[2][1] - l[0][1])
                - (l[2][0] - l[0][0]) * (l[1][1] - l[0][1]);
            if area.abs() < 1e-9 {
                continue;
            }
            for y in lo(1)..=y1 {
                for x in lo(0)..=x1 {
                    let (px, py) = (x as f32, y as f32);
                    let edge = |a: V3, b: V3| {
                        ((b[0] - a[0]) * (py - a[1]) - (px - a[0]) * (b[1] - a[1])) / area
                    };
                    let w = [edge(l[1], l[2]), edge(l[2], l[0]), edge(l[0], l[1])];
                    if w.iter().any(|v| *v < -1e-4) {
                        continue;
                    }
                    let z = w[0] * l[0][2] + w[1] * l[1][2] + w[2] * l[2][2];
                    if z.abs() <= reach && z > m.h[m.at(x, y)] {
                        let i = m.at(x, y);
                        m.h[i] = z;
                        m.owner[i] = Some(t.node);
                    }
                }
            }
        }
        m
    }

    /// Whether every one of `points` (u, v, height) lies behind another surface.
    fn covers(&self, points: &[V3]) -> bool {
        let cell = |v: f32, n: usize| ((v * n as f32).max(0.0) as usize).min(n - 1);
        points.iter().all(|p| {
            let (x, y) = (cell(p[0], self.nx), cell(p[1], self.ny));
            [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
                .iter()
                .all(|(x, y)| self.h[self.at(*x, *y)] > p[2] + HIDDEN)
        })
    }
}

fn press_sheet(near: &[&Tri], d: &Decal, frame: &Frame, cover: &[Rect]) -> Vec<Piece> {
    let step = (frame.width.max(frame.height) / SHEET_CELLS).max(0.005);
    let nx = (frame.width / step).ceil().max(1.0) as usize;
    let ny = (frame.height / step).ceil().max(1.0) as usize;
    let at = |x: usize, y: usize| y * (nx + 1) + x;
    let count = (nx + 1) * (ny + 1);
    let HeightMap { h, owner, .. } = HeightMap::new(near, frame, d.reach, nx, ny);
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
        let p = press(&side(), &d, &d.frames()[0], WHOLE);
        assert_eq!(p.iter().map(|p| p.node).collect::<Vec<_>>(), [1, 2]);
        assert!((area(&p[0]) - 1.0).abs() < 1e-3);
        // Half a metre up the lean is longer than half a metre.
        let slant = (1.0f32 + 0.3 * 0.3).sqrt();
        assert!((area(&p[1]) - slant).abs() < 1e-3, "{}", area(&p[1]));
        for v in &p[0].positions {
            assert!((v[1] + 1.503).abs() < 1e-5, "{v:?}");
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
        let p = press(&side(), &d, &d.frames()[0], &[[0.0, 0.5, 0.25, 1.0]]);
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
        let p = press(&t, &d, &d.frames()[0], WHOLE);
        assert_eq!(p.len(), 1);
        assert!((area(&p[0]) - 1.0).abs() < 1e-3);
        assert!(p[0].positions.iter().all(|v| (v[1] + 1.503).abs() < 1e-4));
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
            let p = press(&door_over_walls(), &d, &d.frames()[0], WHOLE);
            let nodes: Vec<_> = p.iter().map(|p| p.node).collect();
            assert_eq!(nodes, [2], "{fit:?}");
            assert!((area(&p[0]) - 0.32).abs() < 1e-3);
        }
    }

    #[test]
    fn a_sheet_across_a_door_is_split() {
        let mut d = decal(Fit::Sheet);
        d.center = [0.5, -1.5, 1.5];
        d.width = 1.0;
        let p = press(&door_over_walls(), &d, &d.frames()[0], WHOLE);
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
        let p = press(&side(), &d, &f, WHOLE);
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

    #[test]
    fn picks_the_nearest_surface_and_squares_up() {
        let (d, i) = pick(&side(), [0., -20., 1.], [0., 1., 0.]).unwrap();
        assert!((d - 18.5).abs() < 1e-3 && i < 2);
        assert_eq!(square_to_side([0.05, -0.95, 0.3]), [0.0, -1.0, 0.0]);
        let slanted = unit([0.7, 0.0, 0.7]);
        assert_eq!(square_to_side(slanted), unit(slanted));
    }
}
