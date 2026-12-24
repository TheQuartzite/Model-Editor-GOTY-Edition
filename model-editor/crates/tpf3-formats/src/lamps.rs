//! Headlights and taillights for a part that is about to be added to a model.
//!
//! The part is drawn head on ([`picture`]), lamps are put on that drawing (by hand,
//! or where [`suggest`] finds round lenses), and [`add`] writes them along with the
//! part. Each lamp is
//!
//! - a small glowing disc (`EMISSIVE` material) that follows the part's surface;
//! - for a headlight, a `SPOT` light source on that disc, which lights the track;
//! - on trains, the pair of `…_parts_on` / `…_parts_off` animations that show it only
//!   at the right end of the train for the way it runs.
//!
//! The game names those events by the direction of travel: `front_` is the end that
//! leads and `back_` the end that trails, whichever end of the vehicle that is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::decal::art::to_dds;
use crate::lua::{quote, Edits};
use crate::material::{self, Catalog};
use crate::mdl::{mat_mul, Mdl};
use crate::mdl_edit::{num, set_bounding_box, world_of};
use crate::msh::{self, RawAttr, RawMesh, RawSubMesh};
use crate::panto::by_direction;
use crate::parts::{
    apply, checked, insert_children, insert_lights, leaf, loose_pieces, mat_lua, subtree,
    without_lod, Change, Copy, SourceModel,
};
use crate::scene::{self, invert, ModelLocation, Scene};
use crate::texture::Rgba;
use crate::workspace::Workspace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LampKind {
    /// White, with a beam; shines where the train leads.
    Headlight,
    /// White without a beam; shines where the train leads.
    Marker,
    /// Red; shines where the train ends.
    Taillight,
}

impl LampKind {
    pub const ALL: [LampKind; 3] = [Self::Headlight, Self::Marker, Self::Taillight];

    pub fn label(self) -> &'static str {
        match self {
            Self::Headlight => "Headlight",
            Self::Marker => "Marker light",
            Self::Taillight => "Taillight",
        }
    }

    /// Name of its nodes. The preview tells head and tail lights apart by it.
    fn node(self) -> &'static str {
        match self {
            Self::Headlight => "headlight",
            Self::Marker => "position_light",
            Self::Taillight => "taillight",
        }
    }
}

/// Which way the part's lamps look, in the model it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Front,
    Back,
    Left,
    Right,
}

impl Face {
    pub const ALL: [Face; 4] = [Self::Front, Self::Back, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "Front",
            Self::Back => "Back",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    /// Out of the lamp. The front of a vehicle is towards +X, its left towards +Y.
    fn out(self) -> [f64; 3] {
        match self {
            Self::Front => [1.0, 0.0, 0.0],
            Self::Back => [-1.0, 0.0, 0.0],
            Self::Left => [0.0, 1.0, 0.0],
            Self::Right => [0.0, -1.0, 0.0],
        }
    }

    /// To the right for someone who looks at it.
    fn right(self) -> [f64; 3] {
        let [x, y, _] = self.out();
        [-y, x, 0.0]
    }

    /// Right, up and out of a point.
    fn flat(self, p: [f32; 3]) -> [f32; 3] {
        let (o, r) = (self.out(), self.right());
        let along = |d: [f64; 3]| (0..3).map(|k| d[k] as f32 * p[k]).sum::<f32>();
        [along(r), p[2], along(o)]
    }

    fn point(self, right: f64, up: f64, out: f64) -> [f64; 3] {
        let (o, r) = (self.out(), self.right());
        [o[0] * out + r[0] * right, o[1] * out + r[1] * right, up]
    }
}

/// A lamp on the drawing. Metres, in the model the part comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub kind: LampKind,
    /// To the right and up, as seen head on.
    pub at: [f32; 2],
    pub radius: f32,
}

/// The part seen head on, without perspective.
#[derive(Clone)]
pub struct Picture {
    pub face: Face,
    /// Transparent where there is nothing.
    pub image: Rgba,
    /// How far out the surface is at each pixel, `NEG_INFINITY` where there is none.
    depth: Vec<f32>,
    /// Left and bottom edge, and how many metres a pixel is.
    pub left: f32,
    pub bottom: f32,
    pub step: f32,
    /// What the game calls the texture of a glowing material.
    sampler: String,
}

impl Picture {
    pub fn size(&self) -> [f32; 2] {
        [self.image.width, self.image.height].map(|n| n as f32 * self.step)
    }

    fn pixel(&self, at: [f32; 2]) -> Option<usize> {
        let (w, h) = (self.image.width as usize, self.image.height as usize);
        let x = ((at[0] - self.left) / self.step).floor();
        let y = h as f32 - 1.0 - ((at[1] - self.bottom) / self.step).floor();
        let inside = x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h;
        inside.then(|| y as usize * w + x as usize)
    }

    /// How far out the surface is there.
    fn out(&self, at: [f32; 2]) -> Option<f32> {
        self.pixel(at)
            .map(|i| self.depth[i])
            .filter(|d| d.is_finite())
    }
}

/// Draw some nodes of a model's nearest LOD head on, `side` pixels at the longest.
/// `None` when they have no mesh that can be read.
pub fn picture(
    ws: &Workspace,
    from: &SourceModel,
    nodes: &[usize],
    with_children: bool,
    face: Face,
    side: u32,
) -> Option<(Picture, Vec<Lamp>)> {
    let infos = from.mdl.nodes(0);
    let want: BTreeSet<usize> = nodes
        .iter()
        .flat_map(|&i| {
            if with_children {
                subtree(&infos, i)
            } else {
                vec![i]
            }
        })
        .collect();
    let model = ModelLocation {
        file: from.file.to_path_buf(),
        at: Some(from.at.clone()),
    };
    let mut sc = scene::build(ws, &model, from.mdl, 0);
    sc.parts.retain(|p| want.contains(&p.node));
    let mut p = draw(&sc, face, side)?;
    p.sampler = Catalog::load(ws).sampler("map_emissive").0;
    let lamps = suggest(&sc, &p);
    Some((p, lamps))
}

fn draw(sc: &Scene, face: Face, side: u32) -> Option<Picture> {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for v in sc.parts.iter().flat_map(|p| &p.positions) {
        let f = face.flat(*v);
        for k in 0..2 {
            lo[k] = lo[k].min(f[k]);
            hi[k] = hi[k].max(f[k]);
        }
    }
    let longest = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if !longest.is_finite() || longest <= 0.0 {
        return None;
    }
    // A little room round it.
    let edge = longest * 0.04;
    let step = (longest + 2.0 * edge) / side as f32;
    let [w, h] = [0, 1].map(|k| (((hi[k] - lo[k] + 2.0 * edge) / step).ceil() as u32).max(1));
    let (w, h) = (w as usize, h as usize);
    let mut pic = Picture {
        face,
        image: Rgba {
            width: w as u32,
            height: h as u32,
            pixels: vec![0; w * h * 4],
        },
        depth: vec![f32::NEG_INFINITY; w * h],
        left: lo[0] - edge,
        bottom: lo[1] - edge,
        step,
        sampler: String::new(),
    };
    // Solid parts first, so that glass can be laid over them.
    for glass in [false, true] {
        for p in &sc.parts {
            let mat = p.material.and_then(|m| sc.materials.get(m));
            if mat.is_some_and(|m| m.transparent) != glass {
                continue;
            }
            let tex = mat
                .and_then(|m| m.albedo.as_ref())
                .and_then(|f| sc.textures.get(f));
            let cutout = mat.is_some_and(|m| m.cutout);
            for (t, tri) in p.positions.as_chunks::<3>().0.iter().enumerate() {
                let f = tri.map(|v| {
                    let [x, y, z] = face.flat(v);
                    [(x - pic.left) / step, (y - pic.bottom) / step, z]
                });
                let uv = p.uvs.get(t * 3..t * 3 + 3);
                fill(&mut pic, f, |b| {
                    let c = match (tex, uv) {
                        (Some(tex), Some(uv)) => {
                            let at = |k: usize| (0..3).map(|i| b[i] * uv[i][k]).sum::<f32>();
                            texel(tex, at(0), at(1))
                        }
                        _ => [150, 152, 156, if glass { 60 } else { 255 }],
                    };
                    if glass {
                        (c[3] > 8).then_some((c, f32::from(c[3]) / 255.0))
                    } else {
                        (!cutout || c[3] >= 128).then_some((c, 1.0))
                    }
                });
            }
        }
    }
    Some(pic)
}

fn texel(t: &Rgba, u: f32, v: f32) -> [u8; 4] {
    let at = |x: f32, n: u32| ((x.rem_euclid(1.0) * n as f32) as usize).min(n as usize - 1);
    if t.width == 0 || t.height == 0 {
        return [150, 150, 150, 255];
    }
    let i = (at(v, t.height) * t.width as usize + at(u, t.width)) * 4;
    t.pixels
        .get(i..i + 4)
        .map_or([150, 150, 150, 255], |p| [p[0], p[1], p[2], p[3]])
}

/// Fill one triangle, given in pixels from the bottom left and metres out. `colour`
/// gets the weights of the corners and says the colour and how solid it is.
fn fill(pic: &mut Picture, t: [[f32; 3]; 3], colour: impl Fn([f32; 3]) -> Option<([u8; 4], f32)>) {
    let area =
        (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
    if area.abs() < 1e-9 || !area.is_finite() {
        return;
    }
    let (w, h) = (pic.image.width as usize, pic.image.height as usize);
    // Brighter where it faces the viewer, a little more so from the upper left.
    let s = pic.step;
    let a = [0, 1, 2].map(|k| (t[1][k] - t[0][k]) * if k < 2 { s } else { 1.0 });
    let b = [0, 1, 2].map(|k| (t[2][k] - t[0][k]) * if k < 2 { s } else { 1.0 });
    let mut n = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    let len = n.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
    let sign = if n[2] < 0.0 { -1.0 } else { 1.0 };
    n = n.map(|v| v / len * sign);
    let light = 0.35 + 0.65 * (-0.3 * n[0] + 0.4 * n[1] + 0.866 * n[2]).max(0.0);
    let range = |k: usize, max: usize| {
        let lo = t.iter().map(|v| v[k]).fold(f32::MAX, f32::min);
        let hi = t.iter().map(|v| v[k]).fold(f32::MIN, f32::max);
        (lo.floor().max(0.0) as usize)..(hi.ceil().max(0.0) as usize).min(max)
    };
    for y in range(1, h) {
        for x in range(0, w) {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let edge = |p: [f32; 3], q: [f32; 3]| {
                ((q[0] - p[0]) * (py - p[1]) - (px - p[0]) * (q[1] - p[1])) / area
            };
            let b = [edge(t[1], t[2]), edge(t[2], t[0]), edge(t[0], t[1])];
            if b.iter().any(|v| *v < 0.0) {
                continue;
            }
            let z = b[0] * t[0][2] + b[1] * t[1][2] + b[2] * t[2][2];
            let i = (h - 1 - y) * w + x;
            if z <= pic.depth[i] {
                continue;
            }
            let Some((c, solid)) = colour(b) else {
                continue;
            };
            let p = &mut pic.image.pixels[i * 4..i * 4 + 4];
            for k in 0..3 {
                let new = f32::from(c[k]) * light;
                p[k] = (f32::from(p[k]) * (1.0 - solid) + new * solid).min(255.0) as u8;
            }
            p[3] = p[3].max((solid * 255.0) as u8);
            // A disc goes on the glass, not behind it.
            pic.depth[i] = z;
        }
    }
}

/// Where the lamps probably are: round pieces of the size of a lens that can be seen
/// head on. Red ones are taken for taillights, small white ones for marker lights.
fn suggest(sc: &Scene, pic: &Picture) -> Vec<Lamp> {
    struct Round {
        at: [f32; 2],
        radius: f32,
    }
    let mut found: Vec<Round> = Vec::new();
    for p in &sc.parts {
        let mut pieces: BTreeMap<u32, Vec<[f32; 3]>> = BTreeMap::new();
        for (t, id) in loose_pieces(&p.positions).into_iter().enumerate() {
            pieces.entry(id).or_default().extend(
                p.positions[t * 3..t * 3 + 3]
                    .iter()
                    .map(|v| pic.face.flat(*v)),
            );
        }
        for v in pieces.values() {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for q in v {
                for k in 0..3 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let [w, h] = [hi[0] - lo[0], hi[1] - lo[1]];
            let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
            if !(0.03..=0.45).contains(&w) || !(0.75..=1.34).contains(&(w / h)) {
                continue;
            }
            // How far each corner is from the middle: 1 on the ellipse, 1.4 at the
            // corner of its box. A round outline reaches the ellipse all the way round.
            let mut sectors = [false; 8];
            let mut round = true;
            for q in v {
                let (x, y) = ((q[0] - c[0]) / (w / 2.0), (q[1] - c[1]) / (h / 2.0));
                let r = x.hypot(y);
                round &= r < 1.08;
                if r > 0.88 {
                    let a = y.atan2(x) / std::f32::consts::TAU + 1.0625;
                    sectors[(a * 8.0) as usize % 8] = true;
                }
            }
            let seen = pic.out(c).is_some_and(|d| d <= hi[2] + 0.06);
            if round && seen && sectors.iter().all(|s| *s) {
                found.push(Round {
                    at: c,
                    radius: (w + h) / 4.0,
                });
            }
        }
    }
    // A lens sits in a ring and behind a glass: one lamp, the size of the lens.
    found.sort_by(|a, b| b.radius.total_cmp(&a.radius));
    let mut lamps: Vec<(Round, f32)> = Vec::new();
    for r in found {
        let near = |o: &Round| (o.at[0] - r.at[0]).hypot(o.at[1] - r.at[1]);
        match lamps.iter_mut().find(|(o, _)| near(o) < o.radius * 0.4) {
            // Not a bulb or a screw in the middle of it.
            Some((o, outer)) if r.radius > *outer * 0.45 => *o = r,
            Some(_) => {}
            None => lamps.push((Round { ..r }, r.radius)),
        }
    }
    lamps.truncate(8);
    let mut out: Vec<Lamp> = lamps
        .into_iter()
        .map(|(r, _)| Lamp {
            kind: if is_red(pic, &r.at, r.radius) {
                LampKind::Taillight
            } else {
                LampKind::Headlight
            },
            at: r.at,
            radius: r.radius,
        })
        .collect();
    // Beside a bigger white one, a small one is a marker light.
    let white = |l: &&mut Lamp| l.kind == LampKind::Headlight;
    let biggest = out
        .iter_mut()
        .filter(white)
        .fold(0.0, |r: f32, l| r.max(l.radius));
    for l in out.iter_mut().filter(white) {
        if l.radius < biggest * 0.75 {
            l.kind = LampKind::Marker;
        }
    }
    out.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
    out
}

fn is_red(pic: &Picture, at: &[f32; 2], radius: f32) -> bool {
    let mut sum = [0u32; 3];
    for i in -3..=3 {
        for j in -3..=3 {
            let q = [i, j].map(|v| v as f32 / 3.0 * radius * 0.5);
            if let Some(i) = pic.pixel([at[0] + q[0], at[1] + q[1]]) {
                (0..3).for_each(|k| sum[k] += u32::from(pic.image.pixels[i * 4 + k]));
            }
        }
    }
    sum[0] > 49 * 40 && sum[0] * 10 > sum[1].max(sum[2]) * 16
}

/// What the lamps of a part have in common.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Bluish white like LEDs, instead of the yellowish white of a bulb.
    pub cool: bool,
    /// Lit all day, instead of when it gets dark.
    pub all_day: bool,
    /// Strength of a headlight's beam.
    pub beam: f64,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            cool: false,
            all_day: false,
            beam: 1.0,
        }
    }
}

const ROUND: usize = 24;

/// The disc of a lamp in its own space, where it shines along +X, and where that
/// space sits in the part's own model.
fn disc(pic: &Picture, lamp: &Lamp) -> Result<(Vec<[f32; 3]>, [f64; 16]), String> {
    let r = lamp.radius;
    let around = |share: f32, i: usize| {
        let (sin, cos) = (i as f32 / ROUND as f32 * std::f32::consts::TAU).sin_cos();
        [cos * r * share, sin * r * share]
    };
    let out = |q: [f32; 2]| pic.out([lamp.at[0] + q[0], lamp.at[1] + q[1]]);
    let middle = out([0.0, 0.0])
        .or_else(|| {
            (0..ROUND)
                .filter_map(|i| out(around(0.5, i)))
                .reduce(f32::max)
        })
        .ok_or_else(|| {
            format!(
                "a {} isn't on the part: drag it onto a lens",
                lamp.kind.label().to_lowercase()
            )
        })?;
    // The middle, then two rings. Each point lies on the surface, but doesn't jump
    // onto the rim round a lens or fall through a gap.
    let mut points = vec![[0.0, 0.0, 0.0]];
    for (ring, share) in [0.5, 1.0].into_iter().enumerate() {
        for i in 0..ROUND {
            let inner = points[if ring == 0 { 0 } else { 1 + i }][0];
            let q = around(share, i);
            // A little inside the edge, where a lens ends and its housing begins.
            let x = out(q.map(|v| v * 0.9))
                .map(|d| d - middle)
                .filter(|x| (x - inner).abs() <= r * 0.35)
                .unwrap_or(inner);
            points.push([x, q[0], q[1]]);
        }
    }
    let (o, s) = (pic.face.out(), pic.face.right());
    // Just clear of the surface, so the two don't flicker.
    let at = pic.face.point(
        f64::from(lamp.at[0]),
        f64::from(lamp.at[1]),
        f64::from(middle) + 0.004,
    );
    let m = [
        o[0], o[1], o[2], 0.0, s[0], s[1], s[2], 0.0, 0.0, 0.0, 1.0, 0.0, at[0], at[1], at[2], 1.0,
    ];
    Ok((points, m))
}

/// Corners of the disc's triangles, as numbers into its points.
fn triangles() -> Vec<u32> {
    let mut out = Vec::new();
    for i in 0..ROUND as u32 {
        let j = (i + 1) % ROUND as u32;
        let (a, b) = (1 + i, 1 + j);
        let (c, d) = (a + ROUND as u32, b + ROUND as u32);
        out.extend([0, a, b, a, c, d, a, d, b]);
    }
    out
}

fn disc_mesh(points: &[[f32; 3]], radius: f32) -> RawMesh {
    let mut attrs = [("position", 3), ("uv0", 2), ("normal", 3), ("tangent", 4)]
        .map(|(n, c)| RawAttr::new(n, c));
    for p in points {
        attrs[0].push(p);
        attrs[1].push(&[0.5 + p[1] / radius / 2.0, 0.5 - p[2] / radius / 2.0]);
    }
    attrs[2].push(&[1.0, 0.0, 0.0]);
    attrs[3].push(&[0.0, 1.0, 0.0, -1.0]);
    let list = triangles();
    let same = vec![0; list.len()];
    let lists = [list.clone(), list, same.clone(), same];
    RawMesh {
        submeshes: vec![RawSubMesh {
            indices: attrs.iter().map(|a| a.name.clone()).zip(lists).collect(),
            extra: Vec::new(),
        }],
        attrs: attrs.into(),
        extra: Vec::new(),
    }
}

/// The lamps' discs as triangles in the part's own model, to show them before they
/// are written. One that isn't on the part is left out.
pub fn shape(pic: &Picture, lamp: &Lamp) -> Vec<[f64; 3]> {
    let Ok((points, m)) = disc(pic, lamp) else {
        return Vec::new();
    };
    triangles()
        .into_iter()
        .map(|i| apply(&m, points[i as usize].map(f64::from)))
        .collect()
}

/// Colour of the glow, 0 to 1.
fn colour(kind: LampKind, look: &Look) -> [f64; 3] {
    match (kind, look.cool) {
        (LampKind::Taillight, _) => [1.0, 0.05, 0.03],
        // The yellowish white of the docs' example headlight, and an LED's.
        (_, false) => [1.0, 0.926, 0.7],
        (_, true) => [0.9, 0.95, 1.0],
    }
}

/// When it's lit: `fromTime` and `toTime`. -1 leaves it to the game (night, rain).
fn hours(look: &Look) -> (f64, f64) {
    if look.all_day {
        (0.0, 24.0)
    } else {
        (-1.0, -1.0)
    }
}

/// The material's file name without `.mtl`, its text and its texture.
fn glow(kind: LampKind, look: &Look, sampler: &str) -> Result<(String, String, Vec<u8>), String> {
    let name = match (kind, look.cool) {
        (LampKind::Taillight, _) => "lamp_red",
        (_, false) => "lamp_white",
        (_, true) => "lamp_white_cool",
    };
    let stem = format!("{name}{}", if look.all_day { "_day" } else { "" });
    let mut cat = Catalog::default();
    cat.samplers.insert("map_emissive".into(), sampler.into());
    let text = material::blank("EMISSIVE");
    let text = material::remove_param(&text, "light_receiver")?;
    let text = material::set_texture(&text, "map_emissive", &format!("tex/{name}_emi.dds"), &cat)?;
    let s = material::setting("emissive_scale").ok_or("no emissive_scale setting")?;
    let text = material::set_value(&text, s, "emissiveScale", Some("{ 1, 1, 1 }"))?;
    let (from, to) = hours(look);
    let text = material::set_value(&text, s, "fromTime", Some(&num(from)))?;
    let text = material::set_value(&text, s, "toTime", Some(&num(to)))?;
    // Brightest in the middle, like a bulb in its reflector.
    let c = colour(kind, look);
    let image = image::RgbaImage::from_fn(64, 64, |x, y| {
        let r = (f64::from(x) - 31.5).hypot(f64::from(y) - 31.5) / 32.0;
        let v = 1.0 - 0.45 * r.min(1.0).powi(2);
        let [r, g, b] = c.map(|k| (k * v * 255.0).round() as u8);
        image::Rgba([r, g, b, 255])
    });
    Ok((stem, text, to_dds(&image)))
}

/// The pair of events that show a lamp at the end of a vehicle that `ahead` says:
/// its front (+X) or its back.
fn event(kind: LampKind, ahead: bool) -> &'static str {
    match (kind, ahead) {
        // The front of the vehicle leads when it runs forwards, and trails backwards.
        (LampKind::Taillight, true) => "back_backward_parts",
        (LampKind::Taillight, false) => "back_forward_parts",
        (_, true) => "front_forward_parts",
        (_, false) => "front_backward_parts",
    }
}

/// Put `lamps` into the model along with the parts that `change` adds.
///
/// `copies` are the places `change` was made for. Every LOD gets the lights, so that
/// they can be seen from far away.
pub fn add(
    file: &Path,
    pic: &Picture,
    lamps: &[Lamp],
    look: &Look,
    copies: &[Copy],
    mut change: Change,
) -> Result<Change, String> {
    if lamps.is_empty() {
        return Ok(change);
    }
    let mdl = Mdl::parse(change.text.clone()).map_err(|e| e.to_string())?;
    let dir = file.parent().ok_or("the model has no folder")?;
    let meta = mdl.table().get_table("metadata");
    let vehicle = meta.and_then(|m| m.get_table("transportVehicle"));
    let train = vehicle
        .and_then(|v| v.get_str("carrier"))
        .map_or(meta.is_some_and(|m| m.get("railVehicle").is_some()), |c| {
            c == "RAIL"
        });
    let nodes: Vec<_> = (0..mdl.lods().len()).map(|l| mdl.nodes(l)).collect();
    let mut taken: BTreeSet<String> = nodes
        .iter()
        .flatten()
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let mut free = |base: &str| {
        let n = (1..)
            .map(|i| match i {
                1 => base.to_string(),
                i => format!("{base}_{i}"),
            })
            .find(|n| !taken.contains(n))
            .expect("there is always a free number");
        taken.insert(n.clone());
        n
    };

    let mut new: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    let mut lights = Vec::new();
    let mut points = Vec::new();
    let mut only_reversible = false;
    let mut sideways = false;
    for lamp in lamps {
        let (disc, own) = disc(pic, lamp)?;
        let (text, blob) = disc_mesh(&disc, lamp.radius).write();
        let mesh = free_mesh(dir, &change, lamp.kind.node());
        change
            .files
            .push((PathBuf::from(msh::blob_path(&mesh.to_string_lossy())), blob));
        change.files.push((mesh.clone(), text.into_bytes()));
        let mesh = mesh.file_name().unwrap_or_default().to_string_lossy();
        let material = material_file(dir, &mut change, lamp.kind, look, &pic.sampler)?;
        for (copy, top) in copies.iter().zip(&change.tops.clone()) {
            let world = mat_mul(&copy.place, &own);
            points.push([world[12], world[13], world[14]]);
            let size = (world[0].powi(2) + world[1].powi(2) + world[2].powi(2)).sqrt();
            let along = world[0] / size.max(1e-9);
            let shown = (train && along.abs() > 0.5).then(|| event(lamp.kind, along > 0.0));
            sideways |= train && shown.is_none();
            only_reversible |= shown.is_some_and(|e| e.contains("backward"));
            let name = free(lamp.kind.node());
            let animations = shown.map_or(String::new(), |e| {
                let one = |e: String| {
                    format!("{e} = {{ params = {{ id = \"::/vehicle/shared/ani/{e}.ani\" }}, type = \"FILE_REF\" }}")
                };
                format!(
                    "animations = {{ {}, {} }}, ",
                    one(format!("{e}_off")),
                    one(format!("{e}_on"))
                )
            });
            for (lod, infos) in nodes.iter().enumerate() {
                if infos.is_empty() {
                    continue;
                }
                let on = holder(infos, top, &copy.parent);
                let inv = invert(&world_of(&mdl, lod, on))
                    .ok_or("the part it sits on is scaled to nothing")?;
                new.entry((lod, on)).or_default().push(format!(
                    "{{ name = {}, mesh = {}, materials = {{ {} }}, {animations}transf = {} }}",
                    quote(&name),
                    quote(&format!("msh/{mesh}")),
                    quote(&material),
                    mat_lua(&mat_mul(&inv, &world))
                ));
            }
            if lamp.kind == LampKind::Headlight && look.beam > 0.0 {
                lights.push(beam(&name, look));
            }
        }
    }
    let mut e = Edits::new();
    insert_children(&mut e, &mdl, new)?;
    insert_lights(&mut e, &mdl, &lights);
    change.text = checked(e, &change.text)?;

    if let Some((mut lo, mut hi)) = mdl.bounding_box() {
        let was = (lo, hi);
        for p in points {
            for k in 0..3 {
                lo[k] = lo[k].min(((p[k] - 0.05) * 1000.0).floor() / 1000.0);
                hi[k] = hi[k].max(((p[k] + 0.05) * 1000.0).ceil() / 1000.0);
            }
        }
        if was != (lo, hi) {
            let m = Mdl::parse(change.text).map_err(|e| e.to_string())?;
            change.text = set_bounding_box(&m, lo, hi).map_err(|e| e.to_string())?;
        }
    }
    let count: Vec<String> = LampKind::ALL
        .into_iter()
        .filter_map(|k| {
            let n = lamps.iter().filter(|l| l.kind == k).count() * copies.len();
            let name = k.label().to_lowercase();
            (n > 0).then(|| format!("{n} {name}{}", if n == 1 { "" } else { "s" }))
        })
        .collect();
    let count = match &count[..] {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => count.join(""),
    };
    change.what = format!("{} with {count}", change.what);
    let reversible = vehicle
        .and_then(|v| v.get("reversible"))
        .is_some_and(|n| matches!(n.value, crate::lua::Value::Bool(true)));
    if only_reversible && !reversible {
        change.notes.push("Some of these lights shine only when the train runs backwards, and this vehicle isn't set as reversible (Edit model, Details).".into());
    }
    if sideways {
        change.notes.push("Lights that face sideways are lit at both ends of the train, because they belong to neither.".into());
    }
    Ok(change)
}

/// The node a lamp hangs on: the part it belongs to, unless that isn't in this LOD or
/// is itself hidden at one end of the train.
fn holder(nodes: &[crate::mdl::NodeInfo], top: &str, parent: &str) -> usize {
    let find = |name: &str| {
        let is = |f: &dyn Fn(&str) -> bool| nodes.iter().position(|n| f(leaf(&n.node_path)));
        let want = without_lod(name);
        is(&|n| n == name).or_else(|| is(&|n| without_lod(n) == want))
    };
    match find(top) {
        Some(i) if nodes[i].animations.iter().any(|(e, _)| by_direction(e)) => {
            nodes[i].parent.unwrap_or(0)
        }
        Some(i) => i,
        None if parent.is_empty() => 0,
        None => find(parent).unwrap_or(0),
    }
}

/// A headlight's light source. It points a little down, as in the docs' example.
fn beam(node: &str, look: &Look) -> String {
    let (sin, cos) = 5f64.to_radians().sin_cos();
    let m = [
        cos, 0.0, -sin, 0.0, 0.0, 1.0, 0.0, 0.0, sin, 0.0, cos, 0.0, 0.02, 0.0, 0.0, 1.0,
    ];
    let c = colour(LampKind::Headlight, look).map(num).join(", ");
    let (from, to) = hours(look);
    format!(
        "{{ lightId = \"\", meshId = {}, transf = {}, mask = 0, invertMask = true, \
         backFaceLit = false, mode = \"LIGHT\", color = {{ {c} }}, strength = {}, \
         type = \"SPOT\", angleMin = 5, angleMax = 25, radius = 30, fromTime = {}, \
         toTime = {}, visibleFrom = -1, visibleTo = 1600, fadeOutStart = 1400 }}",
        quote(node),
        mat_lua(&m),
        num(look.beam),
        num(from),
        num(to),
    )
}

/// A mesh file beside the model that isn't there yet.
fn free_mesh(dir: &Path, change: &Change, base: &str) -> PathBuf {
    (1..)
        .map(|i| dir.join(format!("msh/lamp_{base}_{i}.msh")))
        .find(|p| !p.exists() && !change.files.iter().any(|(q, _)| q == p))
        .expect("there is always a free number")
}

/// The glowing material as the model names it. One that is there already is used
/// again, also after it was changed by hand.
fn material_file(
    dir: &Path,
    change: &mut Change,
    kind: LampKind,
    look: &Look,
    sampler: &str,
) -> Result<String, String> {
    let (stem, text, texture) = glow(kind, look, sampler)?;
    let file = dir.join(format!("mat/{stem}.mtl"));
    let known = |p: &Path, c: &Change| p.exists() || c.files.iter().any(|(q, _)| q == p);
    if !known(&file, change) {
        let t = dir.join(format!("mat/tex/{}_emi.dds", stem.trim_end_matches("_day")));
        if !known(&t, change) {
            change.files.push((t, texture));
        }
        change.files.push((file, text.into_bytes()));
    }
    Ok(format!("mat/{stem}.mtl"))
}
