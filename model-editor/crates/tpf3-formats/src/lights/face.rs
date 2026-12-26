//! What a lamp looks like: its picture when lit (halogen, LED matrix or plain), its
//! picture when it's off, and the meshes that carry them.
//!
//! A face lies in the Y-Z plane of its own space and shines along +X. Seen from the
//! front, +Y is to the right and +Z is up.

use image::{Rgba as Px, RgbaImage};

use super::{Face, Shape, Style};
use crate::msh::{RawAttr, RawMesh, RawSubMesh};

/// Corners of a round face's outline.
const ROUND: usize = 24;
/// How far the ring round a lens stands out, and how far back the lamp goes.
const RIM: f32 = 0.006;
const DEPTH: f32 = 0.03;

/// Rows of LEDs, so that they stand as close upwards as sideways.
pub fn rows(f: &Face) -> u32 {
    let [w, h] = f.across();
    ((f64::from(f.leds) * h / w.max(1e-6)).round() as u32).clamp(1, 64)
}

/// Part of the file names of what a face needs, so that lamps that look the same share
/// their files.
pub fn stem(f: &Face) -> String {
    match f.style {
        Style::Own => "own".into(),
        Style::Halogen => "halogen".into(),
        Style::Plain => "plain".into(),
        Style::Led => {
            let round = if f.shape == Shape::Round {
                "_round"
            } else {
                ""
            };
            format!("led_{}x{}{round}", f.leds, rows(f))
        }
    }
}

pub fn mesh_stem(f: &Face) -> String {
    let [w, h] = f.across().map(|v| (v * 1000.0).round());
    match f.shape {
        Shape::Round => format!("round_{w}"),
        Shape::Square => format!("square_{w}x{h}"),
    }
}

/// The size a mesh made by [`mesh_stem`]'s name has: shape, width and height in metres.
pub fn size_in_name(file: &str) -> Option<(Shape, [f64; 2])> {
    let name = file.rsplit('/').next()?.strip_suffix(".msh")?;
    let name = name.strip_prefix("lamp_")?;
    let mm = |s: &str| {
        let n: f64 = s.split('_').next()?.parse().ok()?;
        (n >= 1.0).then_some(n / 1000.0)
    };
    if let Some(d) = name.strip_prefix("round_") {
        let d = mm(d)?;
        return Some((Shape::Round, [d, d]));
    }
    let (w, h) = name.strip_prefix("square_")?.split_once('x')?;
    Some((Shape::Square, [mm(w)?, mm(h)?]))
}

/// Grey values of a face, 0 to 1, for a place on it from -1 to 1 each way.
fn led(f: &Face, x: f64, y: f64, dot: f64, between: f64) -> f64 {
    let (cols, rows) = (f64::from(f.leds.max(1)), f64::from(rows(f)));
    let at = |v: f64, n: f64| {
        let k = ((v + 1.0) / 2.0 * n).floor().clamp(0.0, n - 1.0);
        let middle = (k + 0.5) / n * 2.0 - 1.0;
        (middle, (v - middle) * n)
    };
    let ((mx, dx), (my, dy)) = (at(x, cols), at(y, rows));
    // A round lamp has no LEDs that stick out of it.
    let edge = 1.0 - 0.5 / cols;
    if f.shape == Shape::Round && mx.hypot(my) > edge {
        return between;
    }
    let r = dx.hypot(dy);
    let solid = ((0.72 - r) / 0.16).clamp(0.0, 1.0);
    between + (dot - between) * solid
}

/// The reflector of a halogen lamp: how bright its facets are there.
fn facets(x: f64, y: f64) -> f64 {
    let r = x.hypot(y);
    let a = y.atan2(x) / std::f64::consts::TAU;
    let ring = (r * 5.0).floor();
    let part = (a * 16.0 + ring * 0.5).rem_euclid(1.0);
    let across = (r * 5.0).fract();
    let bulge = 1.0 - 0.5 * ((part - 0.5).abs() * 2.0).powi(2) - 0.35 * (across - 0.5).abs() * 2.0;
    let seed = ((ring * 7.0 + (a * 16.0 + ring * 0.5).floor()).rem_euclid(5.0)) / 5.0;
    bulge * (0.82 + 0.18 * seed)
}

fn picture(f: &Face, at: impl Fn(f64, f64) -> [f64; 3]) -> RgbaImage {
    // Enough for every LED, and square, as the mip levels expect.
    let side = if f.style == Style::Led && f.leds.max(rows(f)) > 24 {
        512
    } else {
        256
    };
    RgbaImage::from_fn(side, side, |x, y| {
        // Four samples a pixel keep the dots round.
        let mut sum = [0.0; 3];
        for (i, j) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let u = (f64::from(x) + i) / f64::from(side) * 2.0 - 1.0;
            let v = 1.0 - (f64::from(y) + j) / f64::from(side) * 2.0;
            let c = at(u, v);
            (0..3).for_each(|k| sum[k] += c[k] / 4.0);
        }
        let [r, g, b] = sum.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        Px([r, g, b, 255])
    })
}

/// The face when it's lit, without its colour: the material adds that.
pub fn lit(f: &Face) -> RgbaImage {
    picture(f, |x, y| {
        let r = x.hypot(y).min(1.0);
        match f.style {
            Style::Led => [led(f, x, y, 1.0, 0.03); 3],
            Style::Halogen => {
                // The bulb, its shine in the reflector, and yellower towards the edge.
                let bulb = (1.0 - (r / 0.42).powi(2)).max(0.0);
                let v = (0.3 + 0.5 * facets(x, y) * (1.0 - 0.45 * r) + 1.2 * bulb).min(1.0);
                [v, v * (1.0 - 0.10 * r), v * (1.0 - 0.28 * r)]
            }
            _ => [1.0 - 0.3 * r * r; 3],
        }
    })
}

/// Where the face is on the pictures of a lamp that's off. The rest is its housing.
const INSET: f64 = 0.9;

/// The lamp when it's off: its colours, and how metallic, glossy and open it is.
pub fn unlit(f: &Face) -> (RgbaImage, RgbaImage) {
    let on = |x: f64, y: f64| match f.shape {
        Shape::Round => x.hypot(y) < INSET + 0.02,
        Shape::Square => x.abs().max(y.abs()) < INSET + 0.02,
    };
    let colour = picture(f, |x, y| {
        if !on(x, y) {
            return [0.09; 3];
        }
        let (x, y) = (x / INSET, y / INSET);
        match f.style {
            Style::Led => [led(f, x, y, 0.62, 0.05); 3],
            Style::Halogen => {
                let bulb = f64::from(u8::from(x.hypot(y) < 0.16));
                [0.35 + 0.4 * facets(x, y) - 0.25 * bulb; 3]
            }
            _ => [0.72; 3],
        }
    });
    let finish = picture(f, |x, y| match (on(x, y), f.style) {
        (true, Style::Halogen) => [0.85, 0.85, 1.0],
        (true, Style::Led) => [0.0, 0.55, 1.0],
        (true, _) => [0.0, 0.7, 1.0],
        (false, _) => [0.0, 0.35, 1.0],
    });
    (colour, finish)
}

/// The outline of a face as seen from the front, counterclockwise.
fn outline(f: &Face) -> Vec<[f32; 2]> {
    let [w, h] = f.across().map(|v| v as f32 / 2.0);
    match f.shape {
        Shape::Square => vec![[-w, -h], [w, -h], [w, h], [-w, h]],
        Shape::Round => (0..ROUND)
            .map(|i| {
                let (sin, cos) = (i as f32 / ROUND as f32 * std::f32::consts::TAU).sin_cos();
                [cos * w, sin * w]
            })
            .collect(),
    }
}

/// Triangles as flat lists, three corners each.
#[derive(Debug, Clone, Default)]
pub struct Shell {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
}

impl Shell {
    fn triangle(&mut self, p: [[f32; 3]; 3], n: [[f32; 3]; 3], uv: [[f32; 2]; 3]) {
        self.positions.extend(p);
        self.normals.extend(n);
        self.uvs.extend(uv);
    }

    /// Every corner on its own: small meshes, so nothing is gained by sharing them.
    pub fn mesh(&self) -> RawMesh {
        let mut attrs = [("position", 3), ("uv0", 2), ("normal", 3), ("tangent", 4)]
            .map(|(n, c)| RawAttr::new(n, c));
        for ((p, n), uv) in self.positions.iter().zip(&self.normals).zip(&self.uvs) {
            attrs[0].push(p);
            attrs[1].push(uv);
            attrs[2].push(n);
            // To the right across the face, square to the normal.
            let t = if n[0].abs() > 0.5 {
                [0.0, 1.0, 0.0]
            } else {
                [0.0, -n[2], n[1]]
            };
            attrs[3].push(&[t[0], t[1], t[2], -1.0]);
        }
        let list: Vec<u32> = (0..self.positions.len() as u32).collect();
        RawMesh {
            submeshes: vec![RawSubMesh {
                indices: attrs
                    .iter()
                    .map(|a| (a.name.clone(), list.clone()))
                    .collect(),
                extra: Vec::new(),
            }],
            attrs: attrs.into(),
            extra: Vec::new(),
        }
    }

    pub fn placed(&self, m: &[f64; 16]) -> Shell {
        let turn = |n: &[f32; 3]| {
            let n = n.map(f64::from);
            [0, 1, 2].map(|r| (m[r] * n[0] + m[4 + r] * n[1] + m[8 + r] * n[2]) as f32)
        };
        Shell {
            positions: self
                .positions
                .iter()
                .map(|p| crate::parts::apply(m, p.map(f64::from)).map(|v| v as f32))
                .collect(),
            normals: self.normals.iter().map(turn).collect(),
            uvs: self.uvs.clone(),
        }
    }
}

const OUT: [f32; 3] = [1.0, 0.0, 0.0];

/// The part that glows: flat, just in front of the lens.
pub fn glowing(f: &Face) -> Shell {
    let o = outline(f);
    let [w, h] = f.across().map(|v| v as f32);
    let mut s = Shell::default();
    let uv = |p: [f32; 2]| [0.5 + p[0] / w, 0.5 - p[1] / h];
    let p3 = |p: [f32; 2]| [0.0, p[0], p[1]];
    for i in 1..o.len() - 1 {
        let c = [o[0], o[i], o[i + 1]];
        s.triangle(c.map(p3), [OUT; 3], c.map(uv));
    }
    s
}

/// The lamp round it, which can be seen when it's off too: a lens in a shallow housing.
pub fn housing(f: &Face) -> Shell {
    let o = outline(f);
    let [w, h] = f.across().map(|v| v as f32);
    let ring = (w.min(h) * 0.08).clamp(0.003, 0.02);
    let inset = INSET as f32;
    let uv = |p: [f32; 2]| [0.5 + p[0] / w * inset, 0.5 - p[1] / h * inset];
    const DARK: [[f32; 2]; 3] = [[0.01, 0.01]; 3];
    let back = -0.002;
    let mut s = Shell::default();
    for i in 1..o.len() - 1 {
        let c = [o[0], o[i], o[i + 1]];
        s.triangle(c.map(|p| [back, p[0], p[1]]), [OUT; 3], c.map(uv));
    }
    // The same outline, a ring's width further out.
    let outer = |p: [f32; 2]| match f.shape {
        Shape::Round => p.map(|v| v * (1.0 + ring / (w / 2.0))),
        Shape::Square => p.map(|v| v + ring * v.signum()),
    };
    let mut quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], n: [f32; 3]| {
        s.triangle([a, b, c], [n; 3], DARK);
        s.triangle([a, c, d], [n; 3], DARK);
    };
    for i in 0..o.len() {
        let (a, b) = (o[i], o[(i + 1) % o.len()]);
        let (c, d) = (outer(a), outer(b));
        let at = |x: f32, p: [f32; 2]| [x, p[0], p[1]];
        let (dy, dz) = (b[0] - a[0], b[1] - a[1]);
        let l = dy.hypot(dz).max(1e-6);
        let away = [0.0, dz / l, -dy / l];
        quad(at(RIM, a), at(RIM, c), at(RIM, d), at(RIM, b), OUT);
        quad(
            at(back, a),
            at(RIM, a),
            at(RIM, b),
            at(back, b),
            away.map(|v| -v),
        );
        quad(at(-DEPTH, c), at(-DEPTH, d), at(RIM, d), at(RIM, c), away);
    }
    s
}
