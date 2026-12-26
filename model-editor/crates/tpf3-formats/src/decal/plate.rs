//! Raised plates: nameplates, depot plaques and badges with real depth.
//!
//! The picture's outline becomes a plate with a thickness, and the light (or dark)
//! parts of the picture stand out from its face. The outlines are traced from the
//! picture ([`shapes`]) once, then put on the model ([`press`]) as often as the
//! plate is moved. A plate is one piece of metal: it sits level on the surface
//! behind it, or bends evenly with it, and its edges reach down to the surface.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::art::Art;
use super::geom::{
    add, cross, dot, near, scale, sub, unit, Cover, Frame, HeightMap, Piece, Tri, V3,
};
use super::layers::{self, Effort, Layers, NOTHING, PLATE, RAISED};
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
    /// How closely the outlines are followed, 0 to 1: less takes fewer triangles.
    pub fidelity: f32,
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
            fidelity: 1.0,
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

    /// How many times further than at full fidelity an outline may be off.
    fn coarseness(&self) -> f32 {
        COARSEST.powf(1.0 - self.fidelity.clamp(0.0, 1.0))
    }
}

type P2 = [f32; 2];

/// An outline and its holes, in the picture's own space: 0 to 1, v downwards.
type Region = Vec<Vec<P2>>;

/// The outlines of a plate at one level of detail.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    base: Vec<Region>,
    raised: Vec<Region>,
    /// Corners closer together than this (metres) aren't worth more triangles.
    fine: f32,
    effort: Effort,
    /// About a pixel of the traced picture, for taking an edge's colour from
    /// just inside it.
    pixel: P2,
}

/// Longest side of the picture the outlines are traced from.
const TRACE_SIDE: u32 = 1024;
/// Outlines may be off by this many times more at the lowest fidelity.
const COARSEST: f32 = 16.0;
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
    // Less than a pixel, or a picture without soft edges leaves a staircase.
    let fine = d.width.max(d.height) / long.min(TRACE_SIDE as f32) * 0.8;
    let none = Vec::new();
    let raised = raised.as_ref().unwrap_or(&none);
    // Where the two run along each other they have to keep the same corners.
    let on_base = places(&outline);
    let on_raised = places(raised);
    let mut near = {
        let mut tolerance = fine;
        loop {
            let base = regions(&outline, size, tolerance, &on_raised);
            let raised = regions(raised, size, tolerance, &on_base);
            let corners: usize = base.iter().chain(&raised).flatten().map(Vec::len).sum();
            if corners <= MAX_CORNERS || tolerance > fine * 40.0 {
                break Shape {
                    base,
                    raised,
                    fine: tolerance,
                    effort: Effort::at(plate.fidelity),
                    pixel,
                };
            }
            tolerance *= 1.5;
        }
    };
    near.coarsen(plate.coarseness(), size);
    // Never finer than close up.
    let coarse = near.fine.max(fine * 5.0);
    let far = Shape {
        base: regions(&outline, size, coarse, &Places::new()),
        raised: vec![],
        fine: coarse,
        effort: Effort::FAR,
        pixel,
    };
    [near, far]
}

impl Shape {
    /// Follow the outlines less closely: off by up to `times` what they were traced
    /// with, but never by so much that a letter's strokes run into each other.
    fn coarsen(&mut self, times: f32, size: P2) {
        if times <= 1.0 {
            return;
        }
        let to = self.fine * times;
        let limit = |r: &Region| to.min(stroke(r, size) * 0.4).max(self.fine);
        // The plate goes along with the finest of what stands on it. That's also how
        // closely both follow where they run along each other.
        let regions = self.base.iter().chain(&self.raised);
        let base = regions.map(limit).fold(to, f32::min);
        let corners = |regions: &[Region]| {
            let rings: Vec<_> = regions.iter().flatten().cloned().collect();
            places(&rings)
        };
        let (on_base, on_raised) = (corners(&self.base), corners(&self.raised));
        let raised: Vec<f32> = self.raised.iter().map(limit).collect();
        for region in &mut self.base {
            thin_out(region, size, base, base, &on_raised);
        }
        for (region, tolerance) in self.raised.iter_mut().zip(raised) {
            thin_out(region, size, tolerance, base, &on_base);
        }
    }
}

/// How wide a region's strokes are, in metres.
fn stroke(region: &Region, size: P2) -> f32 {
    let inside: f32 = region.iter().map(|r| area(r)).sum::<f32>() * size[0] * size[1];
    let around: f32 = (region.iter())
        .flat_map(|r| r.iter().zip(r.iter().cycle().skip(1)))
        .map(|(a, b)| ((b[0] - a[0]) * size[0]).hypot((b[1] - a[1]) * size[1]))
        .sum();
    2.0 * inside.max(0.0) / around.max(1e-9)
}

/// Leave out more corners of a region: those that move it by less than `tolerance`, or
/// by less than `along` where it runs along `other`.
fn thin_out(region: &mut Region, size: P2, tolerance: f32, along: f32, other: &Places) {
    // Rounded and cut-off corners first become sharp ones, so that sides stay straight.
    let blunt = tolerance.min(stroke(region, size) * 0.1);
    for ring in region {
        if !ring.iter().any(|p| other.contains(&p.map(f32::to_bits))) {
            *ring = sharpen(std::mem::take(ring), size, blunt, true);
        }
        let line = Line::new(ring, size, other);
        let keep = line.corners(|i| {
            if line.shared_from(i) {
                along
            } else {
                tolerance
            }
        });
        let kept: Vec<P2> = ring
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(p, _)| *p)
            .collect();
        if kept.len() >= 3 {
            *ring = kept;
        }
    }
}

/// Outlines of the parts of a `w` × `h` picture where `v` is 0.5 and up, with
/// corners left out that move them by less than `tolerance` pixels.
pub(super) fn outlines(w: u32, h: u32, v: Vec<f32>, tolerance: f32) -> Vec<Vec<P2>> {
    let traced = Field::new(w, h, v).trace();
    let regions = regions(&traced, [w as f32, h as f32], tolerance, &Places::new());
    regions.into_iter().flatten().collect()
}

type Places = HashSet<[u32; 2]>;

fn places(rings: &[Vec<P2>]) -> Places {
    rings
        .iter()
        .flatten()
        .map(|p| p.map(f32::to_bits))
        .collect()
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
/// by less than `tolerance` (metres, on a plate of `size`). `other` is where the
/// outlines they may run along go.
fn regions(traced: &[Vec<P2>], size: P2, tolerance: f32, other: &Places) -> Vec<Region> {
    // Specks in the picture aren't worth a mesh.
    let speck = (tolerance * 4.0).powi(2) / (size[0] * size[1]);
    let mut outers: Vec<Vec<Vec<P2>>> = Vec::new();
    let mut holes = Vec::new();
    for ring in traced {
        let ring = simplify(ring, size, tolerance, other);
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
}

/// A closed line in pieces, for leaving out corners.
struct Line<'a> {
    ring: &'a [P2],
    size: P2,
    /// Which corners are on another outline too.
    shared: Vec<bool>,
    /// The corners where pieces meet: where the line starts and stops running along
    /// the other. None when it's hardly a line.
    ends: Vec<usize>,
}

impl Line<'_> {
    fn new<'a>(ring: &'a [P2], size: P2, other: &Places) -> Line<'a> {
        let m = |p: P2| [p[0] * size[0], p[1] * size[1]];
        let n = ring.len();
        let shared: Vec<bool> = ring
            .iter()
            .map(|p| other.contains(&p.map(f32::to_bits)))
            .collect();
        let mut ends: Vec<usize> = (0..n)
            .filter(|i| shared[*i] && !(shared[(i + 1) % n] && shared[(i + n - 1) % n]))
            .collect();
        if ends.len() < 2 {
            // Two corners far apart, so neither half starts out as a point. The same
            // two wherever the line starts.
            let place = |i: &usize| m(ring[*i]);
            let least = |a: &usize, b: &usize| {
                let (a, b) = (place(a), place(b));
                a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
            };
            let furthest = |from: P2| {
                (0..n)
                    .max_by(|a, b| {
                        let by = far2(place(a), from).total_cmp(&far2(place(b), from));
                        by.then(least(a, b))
                    })
                    .unwrap_or(0)
            };
            let first = (0..n).min_by(least).unwrap_or(0);
            let a = furthest(m(ring[first]));
            let b = furthest(m(ring[a]));
            ends = if a == b {
                Vec::new()
            } else {
                vec![a.min(b), a.max(b)]
            };
        }
        Line {
            ring,
            size,
            shared,
            ends,
        }
    }

    /// Whether the piece that starts at corner `i` runs along the other outline.
    fn shared_from(&self, i: usize) -> bool {
        self.shared[i] && self.shared[(i + 1) % self.ring.len()]
    }

    /// The corners to keep (Douglas-Peucker): without the others, the line is off by
    /// less than `tolerance` of the corner its piece starts at.
    fn corners(&self, tolerance: impl Fn(usize) -> f32) -> Vec<bool> {
        let n = self.ring.len();
        let m = |i: usize| [0, 1].map(|k| self.ring[i % n][k] * self.size[k]);
        let mut keep = vec![false; n];
        let mut todo = Vec::new();
        for (k, i) in self.ends.iter().enumerate() {
            keep[*i] = true;
            let to = self.ends.get(k + 1).copied();
            todo.push((*i, to.unwrap_or(self.ends[0] + n), tolerance(*i).powi(2)));
        }
        while let Some((i, j, most)) = todo.pop() {
            let (p, q) = (m(i), m(j));
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let len2 = (dx * dx + dy * dy).max(1e-18);
            let mut worst = (most, None);
            for k in i + 1..j {
                let r = m(k);
                let t = (((r[0] - p[0]) * dx + (r[1] - p[1]) * dy) / len2).clamp(0.0, 1.0);
                let d = far2(r, [p[0] + t * dx, p[1] + t * dy]);
                if d > worst.0 {
                    worst = (d, Some(k));
                }
            }
            if let Some(k) = worst.1 {
                keep[k % n] = true;
                todo.extend([(i, k, most), (k, j, most)]);
            }
        }
        keep
    }
}

/// The square of how far apart two points are.
fn far2(a: P2, b: P2) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

/// Leave out the corners of a traced line that are nearly on it, and tidy up what
/// tracing does to corners and level sides. The places where it starts and stops
/// running along `other` stay.
fn simplify(ring: &[P2], size: P2, tolerance: f32, other: &Places) -> Vec<P2> {
    let line = Line::new(ring, size, other);
    if line.ends.is_empty() {
        return Vec::new();
    }
    let n = ring.len();
    let keep = line.corners(|_| tolerance);
    let Line { shared, ends, .. } = line;
    if ends.iter().any(|i| shared[*i]) {
        let mut out = Vec::new();
        for (k, i) in ends.iter().enumerate() {
            let to = ends.get(k + 1).copied().unwrap_or(ends[0] + n);
            let traced: Vec<P2> = (*i..=to).map(|j| ring[j % n]).collect();
            let kept = (*i..=to).filter(|j| keep[j % n]).map(|j| ring[j % n]);
            let mut stretch = sharpen(kept.collect(), size, tolerance, false);
            level(&mut stretch, &traced, size, tolerance, false);
            stretch.pop();
            out.extend(stretch);
        }
        out
    } else {
        let line = (ends[0]..ends[0] + n).filter(|j| keep[j % n]);
        let mut line = sharpen(line.map(|j| ring[j % n]).collect(), size, tolerance, true);
        level(&mut line, ring, size, tolerance, true);
        line
    }
}

/// Lay sides that are all but level or upright exactly so, where most of the `traced`
/// line is.
fn level(line: &mut [P2], traced: &[P2], size: P2, tolerance: f32, closed: bool) {
    let n = line.len();
    for i in 0..n {
        let j = (i + 1) % n;
        for (across, run) in [(0, 1), (1, 0)] {
            let (a, b) = (line[i], line[j]);
            let long = (b[run] - a[run]).abs() * size[run];
            let slack = tolerance * 2.0 / size[across];
            if long < tolerance * 12.0 || (b[across] - a[across]).abs() > slack {
                continue;
            }
            let (lo, hi) = (a[run].min(b[run]), a[run].max(b[run]));
            let inset = (hi - lo) * 0.1;
            let mut at: Vec<f32> = traced
                .iter()
                .filter(|p| {
                    (lo + inset..hi - inset).contains(&p[run])
                        && (p[across] - a[across]).abs() < slack * 1.5
                })
                .map(|p| p[across])
                .collect();
            if at.is_empty() {
                continue;
            }
            at.sort_by(f32::total_cmp);
            let to = at[at.len() / 2];
            for k in [i, j] {
                if closed || (k > 0 && k + 1 < n) {
                    line[k][across] = to;
                }
            }
        }
    }
}

/// Tracing cuts a corner of the picture off with a short side, and starts lines in
/// the middle of nowhere. Put the corner back, and drop corners that do nothing. The
/// ends of a line stay, unless it's `closed`.
fn sharpen(mut line: Vec<P2>, size: P2, tolerance: f32, closed: bool) -> Vec<P2> {
    let m = |p: P2| [p[0] * size[0], p[1] * size[1]];
    let to = |a: P2, b: P2| [b[0] - a[0], b[1] - a[1]];
    let turn = |a: P2, b: P2| a[0] * b[1] - a[1] * b[0];
    // The least a line keeps, so it's still an outline.
    while line.len() > 4 {
        let n = line.len();
        let at = |i: usize| m(line[i % n]);
        // Whether the side after corner `i` has another on each end that can move.
        let free = |i: usize| closed || (i > 0 && i + 2 < n);
        let mut change = None;
        for i in 0..n {
            if closed || (i > 0 && i + 1 < n) {
                let (p, v, q) = (at(i + n - 1), at(i), at(i + 1));
                let d = to(p, q);
                if turn(d, to(p, v)).abs() < tolerance * 0.7 * d[0].hypot(d[1]) {
                    change = Some((i, None));
                    break;
                }
            }
            if !free(i) || (!closed && i + 1 >= n) {
                continue;
            }
            let (p, a, b, q) = (at(i + n - 1), at(i), at(i + 1), at(i + 2));
            let side = to(a, b);
            if side[0].hypot(side[1]) > tolerance * 5.0 {
                continue;
            }
            // Where its neighbours would meet, if that's close by.
            let (u, w) = (to(p, a), to(q, b));
            let middle = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            let cross = turn(u, w);
            let meet = (cross.abs() > 1e-12).then(|| {
                let t = turn(to(a, b), w) / cross;
                [a[0] + u[0] * t, a[1] + u[1] * t]
            });
            let near = |c: &P2| {
                let d = to(middle, *c);
                d[0].hypot(d[1]) < tolerance * 4.0
            };
            let c = meet.filter(near).unwrap_or(middle);
            let c = [
                (c[0] / size[0]).clamp(0.0, 1.0),
                (c[1] / size[1]).clamp(0.0, 1.0),
            ];
            change = Some((i, Some(c)));
            break;
        }
        match change {
            None => break,
            Some((i, Some(c))) => {
                line[i] = c;
                line.remove((i + 1) % n);
            }
            Some((i, None)) => {
                line.remove(i);
            }
        }
    }
    line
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
/// A bent plate is made of flat triangles that miss the curve by about this.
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
    fn new(map: HeightMap, cover: &Cover, bend: bool) -> Option<Bed> {
        let mut points = Vec::new();
        let mut wanted = 0;
        for y in 0..=FEEL {
            for x in 0..=FEEL {
                let (u, v) = (x as f32 / FEEL as f32, y as f32 / FEEL as f32);
                if !cover
                    .rects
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

    /// The outline `ring` with more corners where the surface under a side curves away
    /// further than its wall reaches.
    fn follow(&self, ring: &[P2]) -> Vec<P2> {
        let mut out = Vec::with_capacity(ring.len());
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let between = |t: f32| [0, 1].map(|k| a[k] + (b[k] - a[k]) * t);
            let mut todo = vec![(0.0, 1.0)];
            while let Some((t0, t1)) = todo.pop() {
                let (f0, f1) = (self.floor(between(t0)), self.floor(between(t1)));
                let gap = [0.25, 0.5, 0.75].iter().any(|s| {
                    let floor = self.floor(between(t0 + (t1 - t0) * s));
                    floor < f0 + (f1 - f0) * s - SINK * 0.8
                });
                let long = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()) * (t1 - t0);
                if gap && long > 1.5 / FEEL as f32 {
                    let mid = (t0 + t1) * 0.5;
                    todo.extend([(mid, t1), (t0, mid)]);
                } else {
                    out.push(between(t0));
                }
            }
        }
        out
    }

    /// The longest a triangle's side may be (metres) and still follow the bend.
    fn span(&self, f: &Frame) -> Option<f64> {
        let k = &self.k;
        [(k[3], f.width), (k[5], f.height)]
            .map(|(c, side)| (c.abs() + k[4].abs(), side))
            .into_iter()
            .filter(|(c, _)| *c > BEND_ERROR)
            .map(|(c, side)| (side * (BEND_ERROR / c).sqrt().max(1.0 / 24.0)) as f64)
            .min_by(f64::total_cmp)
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
    cover: &Cover,
) -> Option<Piece> {
    let near = near(tris, d, frame);
    let map = HeightMap::new(&near, frame, d.reach, FEEL, FEEL);
    let node = map.main_node()?;
    let bed = Bed::new(map, cover, plate.bend)?;
    // In metres along right and up from the picture's top left corner.
    let size = [frame.width as f64, -(frame.height as f64)];
    let flat = |p: P2| [p[0] as f64 * size[0], p[1] as f64 * size[1]];
    let rings = |regions: &[Region]| -> Vec<Vec<layers::D2>> {
        (regions.iter().flatten())
            .map(|r| r.iter().map(|p| flat(*p)).collect())
            .collect()
    };
    let base: Vec<Vec<layers::D2>> = (shape.base.iter().flatten())
        .map(|r| bed.follow(r).into_iter().map(flat).collect())
        .collect();
    let fine = shape.fine as f64 * 2.0;
    let net = layers::cut(
        &base,
        &rings(&shape.raised),
        fine,
        bed.span(frame),
        shape.effort,
    )?;
    let mut out = Piece {
        node,
        ..Default::default()
    };
    let place = Place {
        bed: &bed,
        frame,
        points: (net.points.iter())
            .map(|p| [0, 1].map(|k| (p[k] / size[k]).clamp(0.0, 1.0) as f32))
            .collect(),
        tops: [plate.thickness, plate.thickness + plate.height],
        pixel: shape.pixel,
    };
    for (t, kind) in &net.triangles {
        let c = t.map(|i| {
            let (at, n) = place.up_to(i, place.tops[(*kind == RAISED) as usize]);
            (at, n, place.points[i])
        });
        triangle(&mut out, c);
    }
    walls(&mut out, &net, &place);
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

/// Where the corners of a plate's net go.
struct Place<'a> {
    bed: &'a Bed,
    frame: &'a Frame,
    /// In the picture.
    points: Vec<P2>,
    /// How far the plate and its raised parts stand off the bed.
    tops: [f32; 2],
    pixel: P2,
}

impl Place<'_> {
    fn up_to(&self, i: usize, up: f32) -> (V3, V3) {
        self.bed.point(self.frame, self.points[i], up)
    }
}

/// Corners sharper than this (cosine) get a hard edge.
const SMOOTH: f32 = 0.8;

/// Which stretch of a wall: from the surface to the plate's face, from there to the
/// top of the raised parts, or all the way where there's no face beside it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Rise {
    Plate,
    Raised,
    Both,
}

/// The walls where the net goes down a step: always four corners to a side.
fn walls(out: &mut Piece, net: &Layers, place: &Place) {
    let mut sides: HashMap<(usize, usize), u8> = HashMap::new();
    let mut on_face = vec![false; net.points.len()];
    for (t, kind) in &net.triangles {
        for k in 0..3 {
            sides.insert((t[k], t[(k + 1) % 3]), *kind);
            on_face[t[k]] |= *kind == PLATE;
        }
    }
    let mut steps: Vec<(usize, usize, Rise)> = Vec::new();
    let mut cliffs = Vec::new();
    for ((a, b), kind) in &sides {
        match (*kind, sides.get(&(*b, *a)).copied().unwrap_or(NOTHING)) {
            (PLATE, NOTHING) => steps.push((*a, *b, Rise::Plate)),
            (RAISED, PLATE) => steps.push((*a, *b, Rise::Raised)),
            (RAISED, NOTHING) => cliffs.push((*a, *b)),
            _ => {}
        }
    }
    // A wall that meets the plate's face somewhere has a line of corners at its
    // height all along.
    loop {
        let before = cliffs.len();
        cliffs.retain(|(a, b)| {
            let meets = on_face[*a] || on_face[*b];
            if meets {
                steps.extend([(*a, *b, Rise::Plate), (*a, *b, Rise::Raised)]);
                (on_face[*a], on_face[*b]) = (true, true);
            }
            !meets
        });
        if cliffs.len() == before {
            break;
        }
    }
    steps.extend(cliffs.into_iter().map(|(a, b)| (a, b, Rise::Both)));
    steps.sort_unstable_by_key(|(a, b, rise)| (*a, *b, *rise as u8));

    // The way out of each side, in the plate's plane (along right and up).
    let outward = |a: usize, b: usize| -> P2 {
        let (a, b) = (net.points[a], net.points[b]);
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let l = x.hypot(y).max(1e-12);
        [(y / l) as f32, (-x / l) as f32]
    };
    let mut meeting: HashMap<(usize, Rise), Vec<P2>> = HashMap::new();
    for (a, b, rise) in &steps {
        for v in [a, b] {
            let at = meeting.entry((*v, *rise)).or_default();
            at.push(outward(*a, *b));
        }
    }
    // Two sides that nearly carry on along each other are shaded as one.
    let smooth = |v: usize, rise: Rise, own: P2| -> P2 {
        let [a, b] = meeting[&(v, rise)][..] else {
            return own;
        };
        if a[0] * b[0] + a[1] * b[1] < SMOOTH {
            return own;
        }
        let (x, y) = (a[0] + b[0], a[1] + b[1]);
        let l = x.hypot(y);
        [x / l, y / l]
    };
    let (frame, pixel) = (place.frame, place.pixel);
    for (a, b, rise) in steps {
        let own = outward(a, b);
        let column = |i: usize| {
            let p = place.points[i];
            let side = smooth(i, rise, own);
            let (bottom, top) = match rise {
                Rise::Plate => (place.bed.floor(p), place.tops[0]),
                Rise::Raised => (place.tops[0], place.tops[1]),
                Rise::Both => (place.bed.floor(p), place.tops[1]),
            };
            let (high, up) = place.up_to(i, top);
            let (low, _) = place.up_to(i, bottom);
            let w = add(scale(frame.right, side[0]), scale(frame.up, side[1]));
            let normal = unit(sub(w, scale(up, dot(w, up))));
            // Its colour comes from a little inside the outline.
            let uv = [
                (p[0] - side[0] * pixel[0] * 2.0).clamp(0.0, 1.0),
                (p[1] + side[1] * pixel[1] * 2.0).clamp(0.0, 1.0),
            ];
            [(low, normal, uv), (high, normal, uv)]
        };
        let ([al, ah], [bl, bh]) = (column(a), column(b));
        triangle(out, [al, bl, bh]);
        triangle(out, [al, bh, ah]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::check;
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
        press(tris, d, plate, &d.frames()[0], &near, &Cover::whole()).unwrap()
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
        let mut rings: Vec<usize> = near.raised.iter().map(Vec::len).collect();
        rings.sort_unstable();
        assert_eq!(rings, [1, 2], "the bar, and the ring with its hole");
        assert!(far.raised.is_empty());
        assert!(far.base[0][0].len() < near.base[0][0].len());
        // A disc's area comes out right: the rounded plate.
        let full = (400.0 * 198.0 + std::f32::consts::PI * 99.0 * 99.0) / (598.0 * 198.0);
        let got = area(&near.base[0][0]);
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
        let whole = Cover::whole();
        assert!(press(&side(|_| -1.5), &d, &plate, &d.frames()[0], &near, &whole).is_none());
    }

    #[test]
    fn meshes_are_clean() {
        let curve = |z: f32| -1.5 + 0.5 * (z - 1.5) * (z - 1.5);
        let step = |z: f32| if z < 1.45 { -1.5 } else { -1.46 };
        for (name, bend, tris, most) in [
            ("flat", false, side(|_| -1.5), 360),
            ("on a curve", false, side(curve), 360),
            ("bent", true, side(curve), 600),
            ("over a step", false, side(step), 400),
        ] {
            let p = put(&tris, &decal(bend));
            let r = check::report(&p);
            assert_eq!((r.loose, r.crowded), (0, 0), "{name}: {r:?}");
            assert!(r.triangles <= most, "{name}: {r:?}");
            let mut faces = Piece::default();
            for (t, n) in p.positions.chunks(3).zip(p.normals.chunks(3)) {
                if n[0][1] < -0.9 {
                    faces.positions.extend(t);
                }
            }
            let r = check::report(&faces);
            assert_eq!(r.thin, 0, "{name}: {r:?}");
            if bend {
                // Its long sides and faces bend as well: no side cuts through the curve.
                let off = (faces.positions.chunks(3))
                    .flat_map(|t| [0, 1, 2].map(|k| (t[k], t[(k + 1) % 3])))
                    .map(|(a, b)| (curve(a[2]) + curve(b[2])) * 0.5 - curve((a[2] + b[2]) * 0.5))
                    .fold(0.0, |m: f32, d| m.max(d.abs()));
                assert!(off < 0.001, "{name}: {off}");
            }
        }
    }

    #[test]
    fn raised_parts_can_run_along_the_edge() {
        // A gold rim 20 pixels wide, all round but for a gap at the bottom.
        let img = RgbaImage::from_fn(600, 200, |x, y| {
            let edge = x.min(599 - x).min(y).min(199 - y);
            let gap = y > 100 && (250..350).contains(&x);
            Rgba(if edge < 20 && !gap {
                [230, 190, 90, 255]
            } else {
                [120, 10, 10, 255]
            })
        });
        let d = decal(false);
        let plate = d.plate.clone().unwrap();
        let [near, _] = shapes(&Art::new(img).unwrap(), &plate, &d);
        let corners = |r: &[Region]| r.iter().flatten().map(Vec::len).sum::<usize>();
        assert_eq!((corners(&near.base), corners(&near.raised)), (6, 12));
        let tris = side(|_| -1.5);
        let p = press(&tris, &d, &plate, &d.frames()[0], &near, &Cover::whole()).unwrap();
        let r = check::report(&p);
        assert_eq!((r.loose, r.crowded), (0, 0), "{r:?}");
        // Only the back is open: a loop as long as the plate's outline.
        let back = |v: &V3| v[1] > -1.499;
        let open = (p.positions.chunks(3))
            .flat_map(|t| [0, 1, 2].map(|k| (t[k], t[(k + 1) % 3])))
            .filter(|(a, b)| back(a) && back(b));
        assert_eq!(open.count(), r.open);
    }

    #[test]
    fn less_fidelity_takes_fewer_triangles() {
        // A gold E and O, with a rim along the plate's edge.
        let img = RgbaImage::from_fn(600, 300, |x, y| {
            let edge = x.min(599 - x).min(y).min(299 - y);
            let e = (80..240).contains(&x)
                && (60..240).contains(&y)
                && (x < 115 || !(95..205).contains(&y) || (133..168).contains(&y));
            let o = (x as f32 - 430.0).hypot(y as f32 - 150.0);
            Rgba(if edge < 15 || e || (55.0..90.0).contains(&o) {
                [230, 190, 90, 255]
            } else {
                [120, 10, 10, 255]
            })
        });
        let art = Art::new(img).unwrap();
        let curve = |z: f32| -1.5 + 0.5 * (z - 1.5) * (z - 1.5);
        for (bend, tris) in [(false, side(|_| -1.5)), (true, side(curve))] {
            let mut last = usize::MAX;
            let mut first = 0;
            for fidelity in [1.0, 0.75, 0.5, 0.25, 0.0] {
                let mut d = decal(bend);
                let plate = d.plate.as_mut().unwrap();
                plate.fidelity = fidelity;
                let plate = plate.clone();
                let [near, far] = shapes(&art, &plate, &d);
                // Nothing gets lost: the rim, the E with its 12 corners, the O.
                let rings: Vec<_> = near.raised.iter().map(Vec::len).collect();
                assert_eq!(rings.iter().sum::<usize>(), 5, "{fidelity}: {rings:?}");
                let e = near.raised.iter().filter(|r| r.len() == 1);
                assert_eq!(e.map(|r| r[0].len()).collect::<Vec<_>>(), [12]);
                assert!(far.fine >= near.fine);
                let p = press(&tris, &d, &plate, &d.frames()[0], &near, &Cover::whole()).unwrap();
                let r = check::report(&p);
                assert_eq!((r.loose, r.crowded), (0, 0), "{fidelity}: {r:?}");
                assert!(r.triangles < last, "{fidelity}: {r:?}");
                last = r.triangles;
                first = first.max(last);
            }
            assert!(last * 2 < first, "{first} to {last}");
        }
        // Plates saved before there was a choice stay as they were.
        let old: Plate = serde_json::from_str(r#"{"thickness": 0.02}"#).unwrap();
        assert_eq!(old.fidelity, 1.0);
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
        let n: usize = near.raised.iter().flatten().map(Vec::len).sum();
        assert!(n <= MAX_CORNERS, "{n}");
    }
}
