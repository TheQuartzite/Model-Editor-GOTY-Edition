//! The short light effects of the Model Splicer, one for each thing it does. They
//! play once the changed model is on screen, over the place that was changed, and
//! nothing waits for them.
//!
//! The piece is drawn as a shape of light, lit from above, not with its own paint.
//! Placing, blending and the stars are those of the validation effect ([`crate::flare`]).

use std::f32::consts::PI;

use crate::flare::{
    chance, drift, mix, part, quick, Blend, Flare, Layer, Rgb, Scenery, Spot, Stage, DARK_RED, RED,
    WHITE,
};

type Point = [f32; 3];
type Triangle = [Point; 3];
type Line = [Point; 2];

const WARM: Rgb = [1.0, 0.84, 0.47];
const NAVY: Rgb = [0.05, 0.09, 0.14];

/// Triangles drawn in one frame at most. The largest stay if there are more.
const MOST: usize = 9000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Cut,
    Delete,
    Paste,
    Shorten,
    Wall,
    Attach,
    Place,
}

impl Kind {
    fn length(self) -> f32 {
        match self {
            Kind::Copy | Kind::Wall => 0.75,
            Kind::Cut | Kind::Shorten => 0.85,
            Kind::Delete => 0.95,
            Kind::Paste => 0.9,
            Kind::Attach => 0.8,
            Kind::Place => 0.5,
        }
    }
}

/// An effect and the piece it is for, in model space.
#[derive(Debug, Clone)]
pub struct Effect {
    kind: Kind,
    shape: Vec<Triangle>,
    lo: Point,
    hi: Point,
    /// Where it was cut or is joined, in order round the middle.
    seam: Vec<Line>,
    /// The body the pulse goes down, when attaching.
    body: Vec<Triangle>,
    /// The corners of the box round a single part. Bit 0 is far along x, bit 1
    /// along y, bit 2 along z.
    corners: Option<[Point; 8]>,
}

impl Effect {
    /// None if there is nothing to play it on.
    pub fn new(kind: Kind, corners: &[Point]) -> Option<Effect> {
        let whole = corners.as_chunks::<3>().0;
        let (lo, hi) = around(whole)?;
        Some(Effect {
            kind,
            shape: refined(whole.to_vec(), size(lo, hi) / 24.0),
            lo,
            hi,
            seam: Vec::new(),
            body: Vec::new(),
            corners: None,
        })
    }

    pub fn seam(mut self, mut lines: Vec<Line>) -> Self {
        let n = lines.len().max(1) as f32;
        let c = [0, 1, 2].map(|k| lines.iter().map(|l| l[0][k]).sum::<f32>() / n);
        // Every cut is upright or level: height and the wider of the other two give
        // the way round it.
        let spread = |k: usize| {
            let v = || lines.iter().map(|l| l[0][k]);
            v().fold(f32::MIN, f32::max) - v().fold(f32::MAX, f32::min)
        };
        let k = usize::from(spread(1) > spread(0));
        let angle = |l: &Line| (l[0][k] - c[k]).atan2(c[2] - l[0][2]);
        lines.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
        self.seam = lines;
        self
    }

    pub fn body(mut self, corners: &[Point]) -> Self {
        self.body = corners.as_chunks::<3>().0.to_vec();
        self
    }

    pub fn corners(mut self, corners: [Point; 8]) -> Self {
        self.corners = Some(corners);
        self
    }

    fn centre(&self) -> Point {
        lerp(self.lo, self.hi, 0.5)
    }

    fn size(&self) -> f32 {
        size(self.lo, self.hi)
    }
}

/// The edges of a cut piece that lie on the sides of the box it was cut with.
pub fn cut_edges(corners: &[Point], lo: [f64; 3], hi: [f64; 3]) -> Vec<Line> {
    let mut out = Vec::new();
    for t in corners.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let on = |k: usize, side: f64| {
                let near = |p: Point| (f64::from(p[k]) - side).abs() < 2e-4;
                near(a) && near(b)
            };
            if a != b && (0..3).any(|k| on(k, lo[k]) || on(k, hi[k])) {
                out.push([a, b]);
            }
        }
    }
    out
}

/// One playing of an effect.
#[derive(Debug, Clone)]
pub struct Playing {
    effect: Effect,
    /// None until its first frame.
    began: Option<f64>,
    /// It starts when the changed model is there.
    pub waits: bool,
}

impl Playing {
    pub fn new(effect: Effect, waits: bool) -> Self {
        Playing {
            effect,
            began: None,
            waits,
        }
    }

    /// One frame, or None once it is over.
    pub fn draw(&mut self, now: f64, scenery: &Scenery) -> Option<Flare> {
        if self.waits {
            return Some(Flare::default());
        }
        let t = (now - *self.began.get_or_insert(now)) as f32;
        (t < self.effect.kind.length()).then(|| frame(&self.effect, t, scenery))
    }
}

fn frame(e: &Effect, t: f32, scenery: &Scenery) -> Flare {
    let mut stage = Stage::new(scenery);
    match e.kind {
        Kind::Copy => stage.copy(e, t),
        Kind::Cut => stage.cut(e, t),
        Kind::Delete => stage.delete(e, t),
        Kind::Paste => stage.paste(e, t),
        Kind::Shorten => stage.shorten(e, t),
        Kind::Wall => stage.wall(e, t),
        Kind::Attach => stage.attach(e, t),
        Kind::Place => stage.place(e, t),
    }
    stage.out
}

// ----- Shapes -----

fn lerp(a: Point, b: Point, t: f32) -> Point {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

fn size(lo: Point, hi: Point) -> f32 {
    dist(lo, hi).max(1e-3)
}

fn dist(a: Point, b: Point) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

fn normal(t: &Triangle) -> Point {
    let [u, v] = [1, 2].map(|i| [0, 1, 2].map(|k| t[i][k] - t[0][k]));
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn area(t: &Triangle) -> f32 {
    dist(normal(t), [0.0; 3])
}

fn middle(t: &Triangle) -> Point {
    [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0)
}

fn around(list: &[Triangle]) -> Option<(Point, Point)> {
    let first = list.first()?[0];
    let all = || list.iter().flatten();
    Some((
        all().fold(first, |a, p| [0, 1, 2].map(|k| a[k].min(p[k]))),
        all().fold(first, |a, p| [0, 1, 2].map(|k| a[k].max(p[k]))),
    ))
}

/// Splits triangles until no side is longer than `side`, so that the shape can wear
/// away bit by bit, as far as `MOST` allows.
fn refined(mut list: Vec<Triangle>, side: f32) -> Vec<Triangle> {
    list.retain(|t| area(t) > 0.0);
    if list.len() > MOST {
        list.sort_by(|a, b| area(b).total_cmp(&area(a)));
        list.truncate(MOST);
    }
    let longest = |t: &Triangle| {
        let l = [0, 1, 2].map(|i| dist(t[i], t[(i + 1) % 3]));
        let i = (0..3).max_by(|a, b| l[*a].total_cmp(&l[*b])).unwrap_or(0);
        (i, l[i])
    };
    // Round by round, so that what doesn't fit any more is spread evenly.
    for _ in 0..14 {
        let before = list.len();
        for n in 0..before {
            let t = list[n];
            let (i, l) = longest(&t);
            if l > side && list.len() < MOST {
                let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
                let m = lerp(a, b, 0.5);
                list[n] = [a, m, c];
                list.push([m, b, c]);
            }
        }
        if list.len() == before {
            break;
        }
    }
    list
}

/// Where a plane square to an axis cuts the triangles.
fn slice(list: &[Triangle], axis: usize, at: f32) -> Vec<Line> {
    let mut out = Vec::new();
    for t in list {
        let mut ends = [[0.0; 3]; 2];
        let mut n = 0;
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if (a[axis] < at) != (b[axis] < at) && n < 2 {
                ends[n] = lerp(a, b, (at - a[axis]) / (b[axis] - a[axis]));
                n += 1;
            }
        }
        if n == 2 {
            out.push(ends);
        }
    }
    out
}

/// The same points on the shape every time, spread over its surface.
fn grains(list: &[Triangle], n: u32) -> impl Iterator<Item = (u32, Point)> + '_ {
    let mut sums = Vec::with_capacity(list.len());
    let mut sum = 0.0;
    for t in list {
        sum += area(t);
        sums.push(sum);
    }
    (0..if list.is_empty() { 0 } else { n }).map(move |i| {
        let at = chance(i * 7 + 1) * sum;
        let t = &list[sums.partition_point(|s| *s < at).min(list.len() - 1)];
        let (mut u, mut v) = (chance(i * 7 + 2), chance(i * 7 + 3));
        if u + v > 1.0 {
            (u, v) = (1.0 - u, 1.0 - v);
        }
        let p = [0, 1, 2].map(|k| t[0][k] + (t[1][k] - t[0][k]) * u + (t[2][k] - t[0][k]) * v);
        (i, p)
    })
}

// ----- Drawing -----

impl Stage<'_> {
    /// A place on the view, a little nearer than it is, so that a shape lying on the
    /// model's surface isn't lost in it.
    fn near(&self, p: Point) -> Option<(Spot, f32)> {
        self.project(lerp(p, self.s.eye, 0.004))
    }

    /// Triangles from the farthest to the nearest. `put` places them on the view,
    /// `look` gives the colour and strength of one, or None to leave it out.
    fn solid(
        &mut self,
        list: &[Triangle],
        put: impl Fn(&Self, Point) -> Option<(Spot, f32)>,
        look: impl Fn(usize, Point) -> Option<(Rgb, f32)>,
    ) {
        let mut all = Vec::new();
        for (i, t) in list.iter().enumerate() {
            let Some((c, alpha)) = look(i, middle(t)).filter(|l| l.1 > 0.0) else {
                continue;
            };
            if let [Some(p), Some(q), Some(r)] = t.map(|p| put(self, p)) {
                let n = normal(t);
                // From above and a little from one side, whichever way it faces.
                let l = (n[2].abs() + 0.5 * n[1].abs() + 0.25 * n[0].abs()) / area(t).max(1e-9);
                let c = c.map(|v| v * (0.45 + 0.55 * l.min(1.0)));
                all.push((p.1 + q.1 + r.1, [p.0, q.0, r.0].map(|p| (p, alpha)), c));
            }
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, t, c) in all {
            self.triangle((Layer::Around, Blend::Mix), t, c);
        }
    }

    /// A line `wide` points wide.
    fn line(&mut self, layer: Layer, [a, b]: Line, wide: f32, c: Rgb, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let (Some((p, _)), Some((q, _))) = (self.near(a), self.near(b)) else {
            return;
        };
        let s = self.s.size;
        let (x, y) = ((q[0] - p[0]) * s.x, (p[1] - q[1]) * s.y);
        let l = x.hypot(y);
        if l < 1e-4 {
            return;
        }
        let half = wide * self.scale.max(0.6) / 2.0;
        let (x, y) = (-y / l * half, x / l * half);
        let q = [
            self.beside(p, x, y),
            self.beside(q, x, y),
            self.beside(q, -x, -y),
            self.beside(p, -x, -y),
        ];
        self.quad((layer, Blend::Add), q.map(Some), [alpha; 4], c);
    }

    /// Lines with a glow round them.
    fn glowing(&mut self, lines: &[Line], wide: f32, c: Rgb, alpha: f32) {
        for (times, share) in [(4.0, 0.14), (2.0, 0.3), (1.0, 1.0)] {
            let c = if times > 1.0 { c } else { mix(c, WHITE, 0.6) };
            for l in lines {
                self.line(Layer::Around, *l, wide * times, c, alpha * share);
            }
        }
    }

    /// A square grain, `r` points large beside the middle of the model.
    fn grain(&mut self, blend: Blend, p: Point, r: f32, c: Rgb, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        if let Some((p, w)) = self.near(p) {
            let r = (r * self.away / w).clamp(0.8, r * 1.6) * self.scale.max(0.6) / 2.0;
            let q = [(-r, -r), (r, -r), (r, r), (-r, r)];
            let q = q.map(|(x, y)| Some(self.beside(p, x, y)));
            self.quad((Layer::Around, blend), q, [alpha; 4], c);
        }
    }

    /// Sparks thrown from the lines, `t` seconds after they flew.
    fn sparks(&mut self, lines: &[Line], t: f32, n: u32, far: f32, c: Rgb) {
        if t <= 0.0 || lines.is_empty() {
            return;
        }
        for i in 0..n {
            let k = |j: u32| chance(i * 9 + j);
            let life = 0.25 + k(0) * 0.3;
            let done = t / life;
            if done >= 1.0 {
                continue;
            }
            let l = lines[(k(1) * lines.len() as f32) as usize % lines.len()];
            let from = lerp(l[0], l[1], k(2));
            let way = [k(3) - 0.5, k(4) - 0.5, k(5) - 0.2];
            let at = |done: f32| {
                let go = quick(done.max(0.0)) * far * (0.5 + k(6));
                let mut p = [0, 1, 2].map(|j| from[j] + way[j] * go);
                p[2] -= done * done * far * 0.3;
                p
            };
            let tail = [at(done - 0.14), at(done)];
            let wide = 2.4 * (1.0 - done) + 0.5;
            self.line(Layer::Around, tail, wide, mix(c, WHITE, 0.5), 1.0 - done);
        }
    }

    fn glint(&mut self, p: Point, r: f32, c: Rgb) {
        if let Some((p, _)) = self.near(p).filter(|_| r > 0.0) {
            self.star(Layer::Over, p, r * self.scale, c);
        }
    }

    /// The double lifts off and shrinks away towards the panel's edge.
    fn copy(&mut self, e: &Effect, t: f32) {
        let c = self.accent;
        let on = |s: &Self, p| s.near(p);
        let flash = 0.6 * (1.0 - part(t, 0.0, 0.18));
        self.solid(&e.shape, on, |_, _| Some((WHITE, flash)));
        let Some((from, _)) = self.project(e.centre()) else {
            return;
        };
        let to = [0.97, 0.3, from[2]];
        for late in [0.06, 0.03, 0.0] {
            let k = part(t - late, 0.04, 0.68);
            if k <= 0.0 || k >= 1.0 {
                continue;
            }
            let far = k * k * (3.0 - 2.0 * k);
            let small = 1.0 - 0.9 * far;
            let up = (k * PI).sin() * 0.12;
            let put = |s: &Self, p| {
                let (p, w) = s.project(p)?;
                let x = from[0] + (to[0] - from[0]) * far + (p[0] - from[0]) * small;
                let y = from[1] + (to[1] - from[1]) * far + up + (p[1] - from[1]) * small;
                // Right at the front, so nothing hides it on its way.
                Some(([x, y, -0.9], w))
            };
            let alpha = if late > 0.0 { 0.14 } else { 0.7 };
            self.solid(&e.shape, put, |_, _| Some((c, alpha)));
        }
        let r = 40.0 * (part(t, 0.58, 0.75) * PI).sin() * self.scale;
        if r > 0.0 {
            self.star(Layer::Over, [to[0], to[1], 0.0], r, c);
        }
    }

    /// Light runs round the cut, the piece comes away and breaks up into light.
    fn cut(&mut self, e: &Effect, t: f32) {
        let c = self.accent;
        let off = quick(part(t, 0.24, 0.5)) * 0.07 * e.size();
        let gone = part(t, 0.38, 0.85);
        let away = self.outward(e);
        let shift = away.map(|v| v * off);
        let white = 1.0 - part(t, 0.24, 0.4);
        self.solid(
            &e.shape,
            |s, p| s.near([0, 1, 2].map(|k| p[k] + shift[k])),
            |i, _| {
                let stays = gone < 0.05 + 0.6 * chance(i as u32 + 77);
                stays.then_some((mix(c, WHITE, 0.35 * white), 0.8))
            },
        );
        for (i, p) in grains(&e.shape, 1400) {
            let f = (gone - chance(i + 5) * 0.4) / 0.6;
            if (0.0..1.0).contains(&f) && gone > 0.0 {
                let mut p = [0, 1, 2].map(|k| p[k] + shift[k] + away[k] * f * 0.1 * e.size());
                p[2] += quick(f) * e.size() * (0.06 + 0.2 * chance(i + 3));
                let c = if i % 5 == 0 { WHITE } else { c };
                self.grain(Blend::Add, p, 2.6, c, (1.0 - f) * 0.9);
            }
        }
        let round = part(t, 0.0, 0.26);
        let n = (e.seam.len() as f32 * round) as usize;
        self.glowing(&e.seam[..n], 2.6, c, 1.0 - part(t, 0.4, 0.7));
        if round < 1.0 {
            if let Some(l) = e.seam.get(n) {
                self.glint(l[0], 26.0, c);
            }
        }
        self.sparks(&e.seam, t - 0.1, 34, 0.35 * e.size(), WARM);
    }

    /// The way a piece leaves: from its cut, or else from the middle of the model.
    fn outward(&self, e: &Effect) -> Point {
        let c = e.centre();
        let from = if e.seam.is_empty() {
            [self.centre[0], self.centre[1], c[2]]
        } else {
            let n = e.seam.len() as f32;
            [0, 1, 2].map(|k| e.seam.iter().map(|l| l[0][k]).sum::<f32>() / n)
        };
        let l = dist(c, from);
        if l < 1e-3 {
            return [0.0, 0.0, 1.0];
        }
        [0, 1, 2].map(|k| (c[k] - from[k]) / l)
    }

    /// The piece turns red and wears away from the top down, into sand.
    fn delete(&mut self, e: &Effect, t: f32) {
        let red = part(t, 0.0, 0.16);
        let tall = (e.hi[2] - e.lo[2]).max(1e-3);
        // When the wearing gets to a place.
        let when = |p: Point, extra: f32| {
            let down = (e.hi[2] - p[2]) / tall;
            let along = (p[0] - e.lo[0] + p[1] - e.lo[1]) / e.size() * 12.0;
            0.13 + 0.34 * down + 0.09 * drift(along, 64, 3) + 0.04 * extra
        };
        let c = mix(self.accent, RED, red);
        self.solid(
            &e.shape,
            |s, p| s.near(p),
            |i, p| {
                let left = when(p, chance(i as u32)) - t;
                let c = mix(DARK_RED, c, 0.35 + left * 6.0);
                (left > 0.0).then_some((c, 0.85))
            },
        );
        let ground = self.ground.min(e.lo[2]);
        // As if it fell from the height of a locomotive.
        let pull = 11.0 * (e.hi[2] - ground).max(1e-3);
        for (i, p) in grains(&e.shape, 2600) {
            let k = |j: u32| chance(i * 5 + j);
            let fell = t - when(p, k(0));
            if fell <= 0.0 {
                continue;
            }
            let drop = pull * fell * fell * (0.8 + 0.4 * k(1));
            let lies = p[2] - drop < ground;
            let spread = e.size() * if lies { 0.07 } else { 0.02 } * (fell * 5.0).min(1.0);
            let p = [
                p[0] + (k(2) - 0.5) * spread,
                p[1] + (k(3) - 0.5) * spread,
                (p[2] - drop).max(ground),
            ];
            let c = if i % 4 == 0 {
                [1.0, 0.63, 0.55]
            } else {
                mix(RED, DARK_RED, k(4) * 0.7)
            };
            let alpha = 1.0 - part(t, 0.72, 0.95);
            self.grain(Blend::Mix, p, 2.1, c, alpha);
        }
        self.glowing(&e.seam, 2.0, RED, 0.7 * (1.0 - part(t, 0.3, 0.6)));
    }

    /// A sheet of light goes along the piece towards the model. Ahead of it the
    /// piece is a shape of light, behind it the piece itself.
    fn paste(&mut self, e: &Effect, t: f32) {
        let c = self.accent;
        let k = part(t, 0.0, 0.5);
        let k = k * k * (3.0 - 2.0 * k);
        let forward = e.centre()[0] <= self.centre[0];
        let (from, to) = if forward {
            (e.lo[0], e.hi[0])
        } else {
            (e.hi[0], e.lo[0])
        };
        let x = from + (to - from) * k;
        if k < 1.0 {
            let ahead = |p: Point| (p[0] > x) == forward;
            let look = |_, p| ahead(p).then_some((c, 0.88));
            self.solid(&e.shape, |s, p| s.near(p), look);
            let edge = slice(&e.shape, 0, x);
            self.glowing(&edge, 2.4, c, 1.0);
            for l in edge.iter().step_by(1 + edge.len() / 26) {
                let i = (t * 40.0) as u32 * 31 + (l[0][2] * 100.0).abs() as u32;
                let back = (from - x) * 0.12 * chance(i);
                let p = [l[0][0] + back, l[0][1], l[0][2]];
                self.grain(Blend::Add, p, 3.0, WHITE, 0.9);
            }
        }
        let flash = 0.5 * part(t, 0.48, 0.51) * (1.0 - part(t, 0.51, 0.7));
        let pale = mix(c, WHITE, 0.7);
        self.solid(&e.shape, |s, p| s.near(p), |_, _| Some((pale, flash)));
        let lit = part(t, 0.46, 0.52) * (1.0 - part(t, 0.55, 0.88));
        self.glowing(&e.seam, 3.4, c, lit);
        self.sparks(&e.seam, t - 0.5, 34, 0.35 * e.size(), c);
    }

    /// The section folds into the join as light, and sparks fly from it.
    fn shorten(&mut self, e: &Effect, t: f32) {
        let k = part(t, 0.06, 0.46);
        let k = k * k * (3.0 - 2.0 * k);
        let x = e.centre()[0];
        let at = |p: Point| [x + (p[0] - x) * (1.0 - k), p[1], p[2]];
        if k < 1.0 {
            let c = mix(WARM, WHITE, k * 0.8);
            self.solid(&e.shape, |s, p| s.near(at(p)), |_, _| Some((c, 0.85)));
            for end in [e.lo[0], e.hi[0]] {
                let mut lines = slice(&e.shape, 0, end + (x - end) * 0.02);
                for l in &mut lines {
                    *l = l.map(&at);
                }
                self.glowing(&lines, 2.0, WARM, 0.8);
            }
        }
        let lit = part(t, 0.42, 0.47) * (1.0 - part(t, 0.52, 0.85));
        self.glowing(&e.seam, 3.4, WARM, lit);
        let round = dist([0.0, e.lo[1], e.lo[2]], [0.0, e.hi[1], e.hi[2]]);
        self.sparks(&e.seam, t - 0.45, 60, 0.6 * round, WARM);
    }

    /// A grid goes up from the floor, and the wall fills in behind it.
    fn wall(&mut self, e: &Effect, t: f32) {
        let c = self.accent;
        let tall = e.hi[2] - e.lo[2];
        let k = part(t, 0.0, 0.36);
        let top = e.lo[2] + tall * quick(k);
        let blank = 1.0 - part(t, 0.3, 0.55);
        self.solid(
            &e.shape,
            |s, p| s.near(p),
            |_, _| Some((NAVY, 0.94 * blank)),
        );
        let lit = 1.0 - part(t, 0.48, 0.75);
        let step = (tall / 8.0).max(1e-3);
        let mut lines = Vec::new();
        for i in 0..8 {
            let z = e.lo[2] + step * (i as f32 + 0.3);
            if z < top {
                lines.extend(slice(&e.shape, 2, z));
            }
        }
        let across = ((e.hi[1] - e.lo[1]) / step).ceil().clamp(2.0, 24.0) as u32;
        for i in 0..across {
            let y = e.lo[1] + (e.hi[1] - e.lo[1]) * (i as f32 + 0.5) / across as f32;
            for [a, b] in slice(&e.shape, 1, y) {
                let (a, b) = if a[2] < b[2] { (a, b) } else { (b, a) };
                if a[2] < top {
                    let end = if b[2] > top {
                        lerp(a, b, (top - a[2]) / (b[2] - a[2]))
                    } else {
                        b
                    };
                    lines.push([a, end]);
                }
            }
        }
        for l in &lines {
            self.line(Layer::Around, *l, 1.6, c, 0.85 * lit);
            // Faintly through the body, which hides a wall inside it.
            self.line(Layer::Over, *l, 1.4, c, 0.4 * lit);
        }
        if k < 1.0 {
            let edge = slice(&e.shape, 2, top.min(e.hi[2] - tall * 1e-3));
            self.glowing(&edge, 2.8, c, 1.0);
        }
        let flash = 0.5 * part(t, 0.32, 0.42) * (1.0 - part(t, 0.42, 0.7));
        self.solid(&e.shape, |s, p| s.near(p), |_, _| Some((WHITE, flash)));
    }

    /// Light runs from the piece into the body, and one pulse goes down the model.
    fn attach(&mut self, e: &Effect, t: f32) {
        let c = self.accent;
        let look = 0.7 * part(t, 0.0, 0.06) * (1.0 - part(t, 0.22, 0.5));
        self.solid(&e.shape, |s, p| s.near(p), |_, _| Some((c, look)));
        let (lo, hi) = around(&e.body).unwrap_or((self.s.min, self.s.max));
        let mid = lerp(lo, hi, 0.5);
        for (i, p) in grains(&e.shape, 9) {
            let k = quick(part(t, 0.02 + 0.012 * i as f32, 0.2 + 0.012 * i as f32));
            let fade = 1.0 - part(t, 0.26, 0.42);
            // Along the outside of the body rather than through it.
            let reach = 0.3 * (mid[0] - p[0]);
            let end = [p[0] + reach * k, p[1], p[2]];
            self.line(Layer::Over, [p, end], 2.0, mix(c, WHITE, 0.4), 0.9 * fade);
            if let Some((p, _)) = self.near(end).filter(|_| fade > 0.0) {
                self.star(Layer::Over, p, 9.0 * fade * self.scale, c);
            }
        }
        let k = part(t, 0.24, 0.78);
        if k > 0.0 && k < 1.0 {
            let (from, to) = if e.centre()[0] > mid[0] {
                (hi[0], lo[0])
            } else {
                (lo[0], hi[0])
            };
            for (late, alpha) in [(0.0, 1.0), (0.02, 0.5), (0.04, 0.25), (0.06, 0.12)] {
                let x = from + (to - from) * (k - late).clamp(0.002, 0.998);
                let fade = 1.0 - part(k, 0.85, 1.0);
                self.glowing(&slice(&e.body, 0, x), 2.6, c, alpha * fade);
            }
        }
    }

    /// Four corners snap in round a single part, and it flashes once.
    fn place(&mut self, e: &Effect, t: f32) {
        let c = self.accent;
        let flash = 0.75 * part(t, 0.1, 0.14) * (1.0 - part(t, 0.16, 0.4));
        self.solid(&e.shape, |s, p| s.near(p), |_, _| Some((WHITE, flash)));
        let Some(q) = e.corners.and_then(|b| self.facing(&b)) else {
            return;
        };
        let k = quick(part(t, 0.0, 0.16));
        let grown = 1.9 - 0.82 * k;
        let mid = [0, 1, 2].map(|j| q.iter().map(|p| p[j]).sum::<f32>() / 4.0);
        let q = q.map(|p| lerp(mid, p, grown));
        let alpha = 1.0 - part(t, 0.3, 0.5);
        let c2 = if (0.12..0.24).contains(&t) { WHITE } else { c };
        for i in 0..4 {
            for next in [q[(i + 1) % 4], q[(i + 3) % 4]] {
                let l = [q[i], lerp(q[i], next, 0.28)];
                self.line(Layer::Over, l, 8.0, c, alpha * 0.25);
                self.line(Layer::Over, l, 3.2, c2, alpha);
            }
            self.glint(q[i], 13.0 * (part(t, 0.12, 0.36) * PI).sin(), c);
        }
    }

    /// The side of a box that shows best from here, not counting top and bottom.
    fn facing(&self, b: &[Point; 8]) -> Option<[Point; 4]> {
        // Each with a corner of the opposite side, to know which way it faces.
        let sides = [
            ([0, 2, 6, 4], 1),
            ([1, 3, 7, 5], 0),
            ([0, 1, 5, 4], 2),
            ([2, 3, 7, 6], 0),
        ];
        sides
            .into_iter()
            .map(|(side, behind)| {
                let q = side.map(|j| b[j]);
                let out = [0, 1, 2].map(|k| q[0][k] - b[behind][k]);
                let mid = [0, 1, 2].map(|k| (q[0][k] + q[2][k]) / 2.0);
                let look = [0, 1, 2].map(|k| self.s.eye[k] - mid[k]);
                let dot: f32 = (0..3).map(|k| out[k] * look[k]).sum();
                let deep = dist(out, [0.0; 3]).max(1e-6) * dist(look, [0.0; 3]).max(1e-6);
                let wide = dist(q[0], q[1]) * dist(q[1], q[2]);
                (dot / deep * wide, q)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, q)| q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    fn scenery(light_background: bool) -> Scenery {
        // Looks along y from 30 m away; x stays, z goes up.
        let mut view_proj = [0.0; 16];
        view_proj[0] = 1.0;
        view_proj[9] = 1.0;
        (view_proj[6], view_proj[7]) = (1.0, 1.0);
        (view_proj[14], view_proj[15]) = (29.8, 30.0);
        Scenery {
            view_proj,
            eye: [0.0, -30.0, 0.0],
            size: vec2(1000.0, 560.0),
            min: [-9.0, -1.4, 0.0],
            max: [9.0, 1.4, 4.0],
            light_background,
        }
    }

    /// The sides of a box, two triangles each.
    fn block(lo: Point, hi: Point) -> Vec<Point> {
        let at = |i: usize| [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] });
        let sides = [
            [0, 1, 3, 2],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 3, 7, 5],
        ];
        let split = |q: [usize; 4]| [q[0], q[1], q[2], q[0], q[2], q[3]];
        sides.into_iter().flat_map(split).map(at).collect()
    }

    const KINDS: [Kind; 8] = [
        Kind::Copy,
        Kind::Cut,
        Kind::Delete,
        Kind::Paste,
        Kind::Shorten,
        Kind::Wall,
        Kind::Attach,
        Kind::Place,
    ];

    #[test]
    fn every_effect_ends_and_draws_sound_triangles() {
        let (lo, hi) = ([5.0, -1.4, 0.0], [9.0, 1.4, 4.0]);
        let shape = block(lo, hi);
        let flat = block([5.0, -1.4, 0.0], [5.0, 1.4, 4.0]);
        for (kind, shape) in KINDS.into_iter().flat_map(|k| [(k, &shape), (k, &flat)]) {
            for light in [false, true] {
                let s = scenery(light);
                let corners = [0; 8].map(|_| lo);
                let effect = Effect::new(kind, shape)
                    .unwrap()
                    .seam(cut_edges(shape, [5.0, -9.0, -9.0], [9.5, 9.0, 9.0]))
                    .body(&block([-9.0, -1.4, 0.0], [5.0, 1.4, 4.0]))
                    .corners(corners);
                let mut p = Playing::new(effect, false);
                let (mut frames, mut drawn) = (0, 0);
                while let Some(f) = p.draw(3.0 + f64::from(frames) / 60.0, &s) {
                    frames += 1;
                    assert!(frames < 61, "{kind:?} takes longer than a second");
                    for (_, v) in f.under.iter().chain(&f.around).chain(&f.over) {
                        drawn += v.len();
                        assert_eq!(v.len() % 24, 0);
                        assert!(v.iter().all(|x| x.is_finite()), "{kind:?}");
                        assert!(v.chunks(8).all(|v| (0.0..=1.0).contains(&v[6])));
                    }
                }
                assert!(drawn > 0, "{kind:?} draws nothing");
            }
        }
    }

    #[test]
    fn it_waits_for_the_changed_model() {
        let e = Effect::new(Kind::Cut, &block([0.0; 3], [1.0; 3])).unwrap();
        let mut p = Playing::new(e, true);
        for now in [0.0, 5.0] {
            assert!(p.draw(now, &scenery(false)).unwrap().around.is_empty());
        }
        p.waits = false;
        assert!(!p.draw(6.0, &scenery(false)).unwrap().around.is_empty());
        assert!(p.draw(7.0, &scenery(false)).is_none());
    }

    #[test]
    fn a_cut_shows_only_on_the_box() {
        let shape = block([0.0; 3], [2.0, 1.0, 1.0]);
        let edges = cut_edges(&shape, [0.0, -5.0, -5.0], [5.0; 3]);
        assert!(!edges.is_empty());
        assert!(edges.iter().flatten().all(|p| p[0] == 0.0));
        assert!(cut_edges(&shape, [-5.0; 3], [5.0; 3]).is_empty());
    }

    #[test]
    fn refining_keeps_the_surface_and_the_limit() {
        let shape = block([0.0; 3], [2.0, 1.0, 1.0]);
        let whole = shape.as_chunks::<3>().0.to_vec();
        let sum = |l: &[Triangle]| l.iter().map(area).sum::<f32>();
        let fine = refined(whole.clone(), 0.1);
        assert!(fine.len() > whole.len() && fine.len() <= MOST);
        assert!((sum(&fine) - sum(&whole)).abs() < 1e-2);
        assert!(refined(whole, 0.001).len() <= MOST);
    }

    #[test]
    fn nothing_to_play_on() {
        assert!(Effect::new(Kind::Cut, &[]).is_none());
    }
}
