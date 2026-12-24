//! The Shapes tool: rectangles, ellipses, stars, lines and arrows that stay
//! editable (move, resize, rotate, restyle) until you press Enter or click
//! somewhere else.
//!
//! A shape lives in a box: a centre, signed half sizes and an angle. A point
//! in the box is `centre + rotate(angle) * (u.x * hw, u.y * hh)` with `u` in
//! -1..=1, so a handle is just a `u` like (1, 1) or (0, -1). Lines and
//! arrows use the same box: they run from u = (-1, -1) to u = (1, 1).
//!
//! Drawing turns the shape into polygons and fills them with a small
//! scanline rasteriser (4 sub-rows, exact coverage across), so even a
//! 4096 px shape redraws quickly while you drag.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use image::RgbaImage;

use crate::doc::Doc;
use crate::paint::Ink;
use crate::selection::Mask;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ShapeKind {
    #[default]
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Triangle,
    RightTriangle,
    Diamond,
    Pentagon,
    Hexagon,
    Star,
    Line,
    Arrow,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 11] = [
        ShapeKind::Rectangle,
        ShapeKind::RoundedRectangle,
        ShapeKind::Ellipse,
        ShapeKind::Triangle,
        ShapeKind::RightTriangle,
        ShapeKind::Diamond,
        ShapeKind::Pentagon,
        ShapeKind::Hexagon,
        ShapeKind::Star,
        ShapeKind::Line,
        ShapeKind::Arrow,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::RoundedRectangle => "Rounded Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Triangle => "Triangle",
            ShapeKind::RightTriangle => "Right Triangle",
            ShapeKind::Diamond => "Diamond",
            ShapeKind::Pentagon => "Pentagon",
            ShapeKind::Hexagon => "Hexagon",
            ShapeKind::Star => "Star",
            ShapeKind::Line => "Line",
            ShapeKind::Arrow => "Arrow",
        }
    }

    /// Lines and arrows have two ends rather than a box to fill.
    pub fn is_line(self) -> bool {
        matches!(self, ShapeKind::Line | ShapeKind::Arrow)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ShapeStyle {
    #[default]
    Outline,
    Filled,
    /// Filled with the secondary colour, outlined with the primary.
    FilledOutline,
}

impl ShapeStyle {
    pub const ALL: [ShapeStyle; 3] = [
        ShapeStyle::Outline,
        ShapeStyle::Filled,
        ShapeStyle::FilledOutline,
    ];
    pub fn name(self) -> &'static str {
        match self {
            ShapeStyle::Outline => "Outline",
            ShapeStyle::Filled => "Filled",
            ShapeStyle::FilledOutline => "Filled + outline",
        }
    }
}

/// Where a shape sits on the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeBox {
    pub c: (f32, f32),
    /// Signed half sizes: a negative one mirrors the shape.
    pub hw: f32,
    pub hh: f32,
    /// Radians, clockwise on screen (y points down).
    pub angle: f32,
}

impl ShapeBox {
    /// The box between two corners, unrotated.
    pub fn from_corners(a: (f32, f32), b: (f32, f32)) -> Self {
        ShapeBox {
            c: ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
            hw: (b.0 - a.0) / 2.0,
            hh: (b.1 - a.1) / 2.0,
            angle: 0.0,
        }
    }

    pub fn rot(&self, v: (f32, f32)) -> (f32, f32) {
        let (s, c) = self.angle.sin_cos();
        (v.0 * c - v.1 * s, v.0 * s + v.1 * c)
    }

    pub fn unrot(&self, v: (f32, f32)) -> (f32, f32) {
        let (s, c) = self.angle.sin_cos();
        (v.0 * c + v.1 * s, -v.0 * s + v.1 * c)
    }

    /// Image position of the box point `u` (each axis -1..=1).
    pub fn at(&self, u: (f32, f32)) -> (f32, f32) {
        let r = self.rot((u.0 * self.hw, u.1 * self.hh));
        (self.c.0 + r.0, self.c.1 + r.1)
    }

    /// `p` in the box's own unrotated frame, relative to its centre.
    pub fn local(&self, p: (f32, f32)) -> (f32, f32) {
        self.unrot((p.0 - self.c.0, p.1 - self.c.1))
    }

    /// The corner at the top left before turning, also when mirrored.
    pub fn top_left(&self) -> (f32, f32) {
        (-1f32.copysign(self.hw), -1f32.copysign(self.hh))
    }

    /// `w` by `h` pixels, with the top left corner where it was.
    pub fn resized(&self, w: f32, h: f32) -> ShapeBox {
        let mut new = *self;
        new.hw = (w / 2.0).copysign(self.hw);
        new.hh = (h / 2.0).copysign(self.hh);
        let u = self.top_left();
        let (a, b) = (self.at(u), new.at(u));
        new.c = (self.c.0 + a.0 - b.0, self.c.1 + a.1 - b.1);
        new
    }

    pub fn is_tiny(&self) -> bool {
        self.hw.abs() < 0.5 && self.hh.abs() < 0.5
    }

    /// Move handle `h` (each axis -1, 0 or 1) to `p`, keeping the opposite
    /// side where it is. At a corner, `keep` holds the height at that many
    /// times the width (1 is square).
    pub fn drag_handle(&self, h: (i8, i8), p: (f32, f32), keep: Option<f32>) -> ShapeBox {
        let l = self.local(p);
        // `fixed` is where the opposite side sits, in the box's frame.
        let mut new = *self;
        let (mut nhw, mut nhh) = (self.hw, self.hh);
        let mut mid = (0.0f32, 0.0f32);
        if h.0 != 0 {
            let s = h.0 as f32;
            let fixed = -s * self.hw;
            nhw = (l.0 - fixed) * s / 2.0;
            mid.0 = (l.0 + fixed) / 2.0;
        }
        if h.1 != 0 {
            let s = h.1 as f32;
            let fixed = -s * self.hh;
            nhh = (l.1 - fixed) * s / 2.0;
            mid.1 = (l.1 + fixed) / 2.0;
        }
        if let Some(k) = keep.filter(|_| h.0 != 0 && h.1 != 0) {
            let m = nhw.abs().max(nhh.abs() / k);
            nhw = m.copysign(nhw);
            nhh = (m * k).copysign(nhh);
            // Re-centre from the fixed corner.
            let fx = -(h.0 as f32) * self.hw;
            let fy = -(h.1 as f32) * self.hh;
            mid = (fx + h.0 as f32 * nhw, fy + h.1 as f32 * nhh);
        }
        let off = self.rot(mid);
        new.c = (self.c.0 + off.0, self.c.1 + off.1);
        new.hw = nhw;
        new.hh = nhh;
        new
    }
}

/// Everything that decides how a shape looks, besides where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeLook {
    pub kind: ShapeKind,
    pub style: ShapeStyle,
    pub width: f32,
    pub radius: f32,
    pub antialias: bool,
    /// Ink for the outline (and for a plain fill, line or arrow).
    pub line_ink: Ink,
    /// Ink for the inside in Filled + outline.
    pub fill_ink: Ink,
}

pub type Contour = Vec<(f32, f32)>;

/// The closed outline of a box shape, in box units (-1..=1), before scaling.
fn unit_outline(kind: ShapeKind, radius_u: (f32, f32)) -> Contour {
    let reg = |n: usize, start: f32| -> Contour {
        (0..n)
            .map(|i| {
                let t = start + i as f32 / n as f32 * TAU;
                (t.cos(), t.sin())
            })
            .collect()
    };
    match kind {
        ShapeKind::Rectangle => vec![(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)],
        ShapeKind::Triangle => vec![(0.0, -1.0), (1.0, 1.0), (-1.0, 1.0)],
        ShapeKind::RightTriangle => vec![(-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)],
        ShapeKind::Diamond => vec![(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)],
        ShapeKind::Pentagon => fit_unit(reg(5, -PI / 2.0)),
        ShapeKind::Hexagon => reg(6, 0.0),
        ShapeKind::Star => {
            let pts: Contour = (0..10)
                .map(|i| {
                    let t = -PI / 2.0 + i as f32 / 10.0 * TAU;
                    let r = if i % 2 == 0 { 1.0 } else { 0.4 };
                    (r * t.cos(), r * t.sin())
                })
                .collect();
            fit_unit(pts)
        }
        ShapeKind::Ellipse => reg(1, 0.0), // replaced by the caller (needs size)
        ShapeKind::RoundedRectangle => {
            let (rx, ry) = radius_u;
            let mut out = Vec::new();
            for (cx, cy, a0) in [
                (1.0 - rx, 1.0 - ry, 0.0),
                (-1.0 + rx, 1.0 - ry, PI / 2.0),
                (-1.0 + rx, -1.0 + ry, PI),
                (1.0 - rx, -1.0 + ry, PI * 1.5),
            ] {
                for i in 0..=12 {
                    let t = a0 + i as f32 / 12.0 * PI / 2.0;
                    out.push((cx + rx * t.cos(), cy + ry * t.sin()));
                }
            }
            out
        }
        ShapeKind::Line | ShapeKind::Arrow => Vec::new(),
    }
}

/// Stretch points so they touch -1 and 1 on both axes.
fn fit_unit(pts: Contour) -> Contour {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in &pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    pts.into_iter()
        .map(|(x, y)| {
            (
                (x - x0) / (x1 - x0) * 2.0 - 1.0,
                (y - y0) / (y1 - y0) * 2.0 - 1.0,
            )
        })
        .collect()
}

/// The closed outline of a box shape in image coordinates.
pub fn outline(kind: ShapeKind, b: &ShapeBox, radius: f32) -> Contour {
    let (aw, ah) = (b.hw.abs().max(1e-3), b.hh.abs().max(1e-3));
    let unit = match kind {
        ShapeKind::Ellipse => {
            let per = TAU * ((aw * aw + ah * ah) / 2.0).sqrt();
            let n = ((per / 3.0) as usize).clamp(24, 360);
            (0..n)
                .map(|i| {
                    let t = i as f32 / n as f32 * TAU;
                    (t.cos(), t.sin())
                })
                .collect()
        }
        ShapeKind::RoundedRectangle => {
            let r = radius.max(0.0).min(aw).min(ah);
            unit_outline(kind, (r / aw, r / ah))
        }
        _ => unit_outline(kind, (0.0, 0.0)),
    };
    unit.into_iter().map(|u| b.at(u)).collect()
}

fn signed_area(c: &[(f32, f32)]) -> f32 {
    let mut a = 0.0;
    for i in 0..c.len() {
        let p = c[i];
        let q = c[(i + 1) % c.len()];
        a += p.0 * q.1 - q.0 * p.1;
    }
    a / 2.0
}

/// Shrink a closed polygon by `d` (miter joins). None once it has turned
/// inside out, meaning the outline is thick enough to fill it.
fn inset(c: &[(f32, f32)], d: f32) -> Option<Contour> {
    let n = c.len();
    if n < 3 {
        return None;
    }
    let sign = if signed_area(c) >= 0.0 { 1.0 } else { -1.0 };
    // Inward normal of each edge.
    let norm: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let p = c[i];
            let q = c[(i + 1) % n];
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let l = (dx * dx + dy * dy).sqrt().max(1e-6);
            // For a positive-area polygon in y-down coords, inside is to
            // the right of each edge: (-dy, dx).
            (-dy / l * sign, dx / l * sign)
        })
        .collect();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let a = norm[(i + n - 1) % n];
        let b = norm[i];
        let (mx, my) = (a.0 + b.0, a.1 + b.1);
        let dot = (mx * b.0 + my * b.1).max(0.25); // cap very sharp miters
        let k = d / dot;
        out.push((c[i].0 + mx * k, c[i].1 + my * k));
    }
    // Any edge pointing backwards means the inset collapsed there.
    for i in 0..n {
        let (p, q) = (c[i], c[(i + 1) % n]);
        let (p2, q2) = (out[i], out[(i + 1) % n]);
        let dot = (q.0 - p.0) * (q2.0 - p2.0) + (q.1 - p.1) * (q2.1 - p2.1);
        if dot < 0.0 {
            return None;
        }
    }
    (signed_area(&out) * sign > 0.0).then_some(out)
}

/// A thick straight segment from `a` to `b` as a quad.
fn segment_quad(a: (f32, f32), b: (f32, f32), w: f32) -> Contour {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = (dx * dx + dy * dy).sqrt();
    let (nx, ny) = if l < 1e-6 {
        (0.0, w / 2.0)
    } else {
        (-dy / l * w / 2.0, dx / l * w / 2.0)
    };
    vec![
        (a.0 + nx, a.1 + ny),
        (b.0 + nx, b.1 + ny),
        (b.0 - nx, b.1 - ny),
        (a.0 - nx, a.1 - ny),
    ]
}

/// Line and arrow polygons.
fn line_contours(kind: ShapeKind, b: &ShapeBox, w: f32) -> Vec<Contour> {
    let a = b.at((-1.0, -1.0));
    let e = b.at((1.0, 1.0));
    if kind == ShapeKind::Line {
        return vec![segment_quad(a, e, w)];
    }
    let (dx, dy) = (e.0 - a.0, e.1 - a.1);
    let l = (dx * dx + dy * dy).sqrt().max(1e-6);
    let (ux, uy) = (dx / l, dy / l);
    let head_len = (w * 3.0 + 6.0).min(l * 0.6);
    let head_w = w * 2.0 + 6.0;
    let base = (e.0 - ux * head_len, e.1 - uy * head_len);
    let (nx, ny) = (-uy * head_w / 2.0, ux * head_w / 2.0);
    vec![
        segment_quad(a, base, w),
        vec![e, (base.0 - nx, base.1 - ny), (base.0 + nx, base.1 + ny)],
    ]
}

/// A pixel rectangle: x0, y0, x1, y1, the last two exclusive.
pub type Area = (u32, u32, u32, u32);

/// Which parts of overlapping polygons are inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Overlaps cut holes: rings made of two outlines.
    EvenOdd,
    /// Overlaps stay filled and direction makes holes: font outlines.
    NonZero,
}

/// Coverage (0..1) of polygons over the pixel rectangle `r`.
pub struct Cover {
    pub r: Area,
    pub data: Vec<f32>,
}

impl Cover {
    fn at(&self, x: u32, y: u32) -> f32 {
        if x < self.r.0 || y < self.r.1 || x >= self.r.2 || y >= self.r.3 {
            return 0.0;
        }
        self.data[((y - self.r.1) * (self.r.2 - self.r.0) + (x - self.r.0)) as usize]
    }
}

/// `subs` is how many sub-rows each pixel row is sampled at (exact coverage
/// across); 1 turns antialiasing off.
pub fn rasterize(contours: &[Contour], r: Area, subs: u32, fill: Fill) -> Cover {
    let aa = subs > 1;
    let (x0, y0, x1, y1) = r;
    let w = (x1 - x0) as usize;
    let h = (y1 - y0) as usize;
    let mut data = vec![0.0f32; w * h];
    // Each edge from its top end to its bottom end, and which way it ran.
    let edges: Vec<((f32, f32), (f32, f32), i32)> = contours
        .iter()
        .flat_map(|c| (0..c.len()).map(move |i| (c[i], c[(i + 1) % c.len()])))
        .filter(|(p, q)| p.1 != q.1)
        .map(|(p, q)| if p.1 < q.1 { (p, q, 1) } else { (q, p, -1) })
        .collect();
    let wt = 1.0 / subs as f32;
    let mut xs: Vec<(f32, i32)> = Vec::new();
    for row in 0..h {
        let line = &mut data[row * w..(row + 1) * w];
        for s in 0..subs {
            let sy = (y0 as usize + row) as f32 + (s as f32 + 0.5) * wt;
            xs.clear();
            for &(lo, hi, dir) in &edges {
                if sy >= lo.1 && sy < hi.1 {
                    let x = lo.0 + (sy - lo.1) / (hi.1 - lo.1) * (hi.0 - lo.0);
                    xs.push((x, dir));
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for pair in xs.windows(2) {
                wind += match fill {
                    Fill::EvenOdd => 1,
                    Fill::NonZero => pair[0].1,
                };
                let inside = match fill {
                    Fill::EvenOdd => wind % 2 != 0,
                    Fill::NonZero => wind != 0,
                };
                if !inside {
                    continue;
                }
                let a = pair[0].0.max(x0 as f32) - x0 as f32;
                let b = pair[1].0.min(x1 as f32) - x0 as f32;
                if b <= a {
                    continue;
                }
                if aa {
                    let ia = a.floor() as usize;
                    let ib = b.floor() as usize;
                    if ia == ib {
                        line[ia.min(w - 1)] += (b - a) * wt;
                    } else {
                        line[ia] += (ia as f32 + 1.0 - a) * wt;
                        for v in &mut line[ia + 1..ib.min(w)] {
                            *v += wt;
                        }
                        if ib < w {
                            line[ib] += (b - ib as f32) * wt;
                        }
                    }
                } else {
                    // Pixels whose centres fall inside the span.
                    let ia = (a - 0.5).ceil().max(0.0) as usize;
                    let ib = ((b - 0.5).ceil().max(0.0) as usize).min(w);
                    for v in &mut line[ia.min(ib)..ib] {
                        *v = 1.0;
                    }
                }
            }
        }
    }
    for v in &mut data {
        *v = v.min(1.0);
    }
    Cover { r, data }
}

pub fn bounds(contours: &[Contour], w: u32, h: u32) -> Option<Area> {
    let (mut a, mut b, mut c, mut d) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in contours.iter().flatten() {
        a = a.min(p.0);
        b = b.min(p.1);
        c = c.max(p.0);
        d = d.max(p.1);
    }
    if a > c {
        return None;
    }
    let x0 = (a.floor() - 1.0).max(0.0) as u32;
    let y0 = (b.floor() - 1.0).max(0.0) as u32;
    let x1 = ((c.ceil() + 1.0).max(0.0) as u32).min(w);
    let y1 = ((d.ceil() + 1.0).max(0.0) as u32).min(h);
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
}

pub fn union(a: Option<Area>, b: Option<Area>) -> Option<Area> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Put the pixels of `area` back to how they were in `before`.
pub fn restore_area(before: &RgbaImage, layer: &mut RgbaImage, area: Option<Area>) {
    let (w, h) = layer.dimensions();
    if let Some((x0, y0, x1, y1)) = area {
        for y in y0..y1.min(h) {
            let s = (y * w + x0) as usize * 4;
            let e = (y * w + x1.min(w)) as usize * 4;
            layer.as_mut()[s..e].copy_from_slice(&before.as_raw()[s..e]);
        }
    }
}

/// Paint coverage onto `layer` inside the selection, bottom to top.
pub fn lay(layer: &mut RgbaImage, sel: Option<&Mask>, area: Area, covers: &[(Cover, Ink)]) {
    let w = layer.width();
    for y in area.1..area.3 {
        for x in area.0..area.2 {
            let i = (y * w + x) as usize;
            let k = sel.map_or(1.0, |m| m.data[i] as f32 / 255.0);
            if k <= 0.0 {
                continue;
            }
            let mut px = layer.get_pixel(x, y).0;
            let mut touched = false;
            for (cov, ink) in covers {
                let c = cov.at(x, y) * k;
                if c > 0.0 {
                    px = ink.apply(px, c);
                    touched = true;
                }
            }
            if touched {
                layer.put_pixel(x, y, image::Rgba(px));
            }
        }
    }
}

/// Draw the shape over `before` into `layer`. Pixels in `restore` (the area
/// the previous preview touched) go back to `before` first. Returns the area
/// this drawing touched.
pub fn render(
    before: &RgbaImage,
    layer: &mut RgbaImage,
    sel: Option<&Mask>,
    b: &ShapeBox,
    look: &ShapeLook,
    restore: Option<Area>,
) -> Option<Area> {
    let (w, h) = layer.dimensions();
    restore_area(before, layer, restore);
    let width = look.width.max(1.0);
    // (contours, ink) layers drawn bottom to top.
    let mut parts: Vec<(Vec<Contour>, Ink)> = Vec::new();
    if look.kind.is_line() {
        parts.push((line_contours(look.kind, b, width), look.line_ink));
    } else {
        let outer = outline(look.kind, b, look.radius);
        match look.style {
            ShapeStyle::Filled => parts.push((vec![outer], look.line_ink)),
            ShapeStyle::Outline | ShapeStyle::FilledOutline => {
                if look.style == ShapeStyle::FilledOutline {
                    parts.push((vec![outer.clone()], look.fill_ink));
                }
                // The outline sits inside the shape's edge, so a box from
                // (0,0) to (64,64) with a 4 px outline stays inside 64x64.
                let mut ring = vec![outer.clone()];
                if let Some(inner) = inset(&outer, width) {
                    ring.push(inner);
                }
                parts.push((ring, look.line_ink));
            }
        }
    }
    let all: Vec<Contour> = parts.iter().flat_map(|p| p.0.iter().cloned()).collect();
    let area = bounds(&all, w, h)?;
    let subs = if look.antialias { 4 } else { 1 };
    let covers: Vec<(Cover, Ink)> = parts
        .iter()
        .map(|(c, ink)| (rasterize(c, area, subs, Fill::EvenOdd), *ink))
        .collect();
    lay(layer, sel, area, &covers);
    Some(area)
}

/// Something drawn on a layer but not placed yet (a shape or text), and what
/// is needed to redraw it, place it or take it back.
pub struct Preview {
    pub doc: usize,
    pub layer: usize,
    layer_count: usize,
    history_id: u64,
    pub before: Arc<RgbaImage>,
    /// What the last drawing touched.
    pub area: Option<Area>,
}

impl Preview {
    /// Start drawing on the active layer of `doc`, which is number `idx`.
    pub fn new(idx: usize, doc: &Doc) -> Self {
        let layer = doc.state.active;
        Preview {
            doc: idx,
            layer,
            layer_count: doc.state.layers.len(),
            history_id: doc.history.current_id(),
            before: doc.history.current().layers[layer].pixels.clone(),
            area: None,
        }
    }

    /// Redraw: `f` gets the old pixels, the layer, the selection and the
    /// area to restore, and returns the area it touched.
    pub fn draw(
        &mut self,
        doc: &mut Doc,
        f: impl FnOnce(&RgbaImage, &mut RgbaImage, Option<&Mask>, Option<Area>) -> Option<Area>,
    ) {
        let sel = doc.state.selection.clone();
        let Some(layer) = doc.state.layers.get_mut(self.layer) else {
            return;
        };
        let pixels = Arc::make_mut(&mut layer.pixels);
        let area = f(&self.before, pixels, sel.as_deref(), self.area);
        if let Some(r) = union(area, self.area) {
            doc.redraw(r);
        }
        self.area = area;
    }

    /// The image, layer or history moved on, so this can't stay pending.
    pub fn is_stale(&self, docs: &[Doc], current: usize) -> bool {
        docs.get(self.doc).is_none_or(|doc| {
            self.doc != current
                || doc.state.active != self.layer
                || doc.state.layers.len() != self.layer_count
                || doc.history.current_id() != self.history_id
        })
    }

    /// Keep it, as one undo step.
    pub fn place(self, docs: &mut [Doc], name: &str) {
        if let Some(doc) = docs.get_mut(self.doc) {
            // If something else already recorded a step, it went in with that.
            if doc.history.current_id() == self.history_id && self.area.is_some() {
                doc.commit(name);
            }
        }
    }

    /// Take it back.
    pub fn discard(self, docs: &mut [Doc]) {
        if let Some(doc) = docs.get_mut(self.doc) {
            if doc.history.current_id() == self.history_id {
                doc.revert();
            }
        }
    }
}

/// A shape on the canvas that hasn't been committed yet.
pub struct PendingShape {
    pub preview: Preview,
    pub bx: ShapeBox,
    /// Swap primary and secondary (the shape was started with a right-drag).
    pub swap: bool,
    /// What was last drawn, so a change in options redraws.
    pub drawn: Option<(ShapeBox, ShapeLook)>,
}

/// What a drag on a pending shape changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
    Handle(i8, i8),
    Rotate,
    Move,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(kind: ShapeKind, style: ShapeStyle, width: f32) -> ShapeLook {
        ShapeLook {
            kind,
            style,
            width,
            radius: 4.0,
            antialias: false,
            line_ink: Ink::Overwrite([255, 0, 0, 255]),
            fill_ink: Ink::Overwrite([0, 0, 255, 255]),
        }
    }

    fn draw(b: ShapeBox, l: ShapeLook) -> RgbaImage {
        let before = RgbaImage::new(32, 32);
        let mut layer = before.clone();
        render(&before, &mut layer, None, &b, &l, None);
        layer
    }

    #[test]
    fn filled_rectangle_is_exact() {
        let b = ShapeBox::from_corners((4.0, 4.0), (12.0, 10.0));
        let img = draw(b, look(ShapeKind::Rectangle, ShapeStyle::Filled, 1.0));
        let n = img.pixels().filter(|p| p.0[3] == 255).count();
        assert_eq!(n, 8 * 6);
        assert_eq!(img.get_pixel(4, 4).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(11, 9).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(12, 9).0[3], 0);
    }

    #[test]
    fn outline_stays_inside_the_box() {
        let b = ShapeBox::from_corners((4.0, 4.0), (14.0, 14.0));
        let img = draw(b, look(ShapeKind::Rectangle, ShapeStyle::Outline, 2.0));
        assert_eq!(img.get_pixel(4, 4).0[3], 255);
        assert_eq!(img.get_pixel(5, 9).0[3], 255);
        assert_eq!(img.get_pixel(6, 9).0[3], 0, "centre stays empty");
        assert_eq!(img.get_pixel(3, 9).0[3], 0, "nothing outside the box");
        // 10x10 minus 6x6 inside.
        assert_eq!(img.pixels().filter(|p| p.0[3] == 255).count(), 100 - 36);
    }

    #[test]
    fn filled_outline_uses_both_inks() {
        let b = ShapeBox::from_corners((2.0, 2.0), (20.0, 20.0));
        let img = draw(b, look(ShapeKind::Ellipse, ShapeStyle::FilledOutline, 2.0));
        assert_eq!(img.get_pixel(11, 11).0, [0, 0, 255, 255]);
        assert_eq!(img.get_pixel(2, 11).0, [255, 0, 0, 255]);
    }

    #[test]
    fn thick_outline_fills_small_shapes() {
        let b = ShapeBox::from_corners((4.0, 4.0), (8.0, 8.0));
        let img = draw(b, look(ShapeKind::Rectangle, ShapeStyle::Outline, 10.0));
        assert_eq!(img.pixels().filter(|p| p.0[3] == 255).count(), 16);
    }

    #[test]
    fn redraw_restores_old_area() {
        let before = RgbaImage::new(32, 32);
        let mut layer = before.clone();
        let l = look(ShapeKind::Rectangle, ShapeStyle::Filled, 1.0);
        let a = render(
            &before,
            &mut layer,
            None,
            &ShapeBox::from_corners((0.0, 0.0), (8.0, 8.0)),
            &l,
            None,
        );
        render(
            &before,
            &mut layer,
            None,
            &ShapeBox::from_corners((20.0, 20.0), (24.0, 24.0)),
            &l,
            a,
        );
        assert_eq!(layer.get_pixel(2, 2).0[3], 0);
        assert_eq!(layer.get_pixel(21, 21).0[3], 255);
    }

    #[test]
    fn line_and_arrow_draw() {
        let b = ShapeBox::from_corners((2.5, 16.5), (28.5, 16.5));
        let img = draw(b, look(ShapeKind::Line, ShapeStyle::Outline, 3.0));
        assert_eq!(img.get_pixel(15, 16).0[3], 255);
        assert_eq!(img.get_pixel(15, 19).0[3], 0);
        let img = draw(b, look(ShapeKind::Arrow, ShapeStyle::Outline, 2.0));
        assert_eq!(img.get_pixel(18, 19).0[3], 255, "arrow head is wider");
    }

    #[test]
    fn handles_resize_from_the_opposite_side() {
        let b = ShapeBox::from_corners((0.0, 0.0), (10.0, 10.0));
        let r = b.drag_handle((1, 1), (20.0, 30.0), None);
        assert_eq!(r.at((-1.0, -1.0)), (0.0, 0.0));
        assert_eq!(r.at((1.0, 1.0)), (20.0, 30.0));
        let r = b.drag_handle((0, -1), (99.0, -6.0), None);
        assert_eq!(r.at((-1.0, -1.0)), (0.0, -6.0));
        assert_eq!(r.at((1.0, 1.0)), (10.0, 10.0));
        let r = b.drag_handle((1, 1), (20.0, 12.0), Some(1.0));
        assert_eq!(r.at((1.0, 1.0)), (20.0, 20.0));
        let r = b.drag_handle((1, 1), (20.0, 2.0), Some(0.5));
        assert_eq!(r.at((1.0, 1.0)), (20.0, 10.0));
    }

    #[test]
    fn rotated_handles_keep_the_anchor() {
        let mut b = ShapeBox::from_corners((0.0, 0.0), (10.0, 6.0));
        b.angle = 0.7;
        let anchor = b.at((-1.0, -1.0));
        let r = b.drag_handle((1, 1), (14.0, 12.0), None);
        let a2 = r.at((-1.0, -1.0));
        assert!((anchor.0 - a2.0).abs() < 1e-3 && (anchor.1 - a2.1).abs() < 1e-3);
        let c = r.at((1.0, 1.0));
        assert!((c.0 - 14.0).abs() < 1e-3 && (c.1 - 12.0).abs() < 1e-3);
    }

    #[test]
    fn every_kind_draws_something() {
        let b = ShapeBox::from_corners((3.0, 3.0), (29.0, 27.0));
        for k in ShapeKind::ALL {
            for s in ShapeStyle::ALL {
                let mut l = look(k, s, 2.0);
                l.antialias = true;
                let img = draw(b, l);
                assert!(img.pixels().any(|p| p.0[3] > 0), "{k:?} {s:?}");
            }
        }
    }
}
