//! The light effect round the model when Validate is pressed. Rings turn on the
//! ground and climb the model while the check runs. Then a pillar of light goes
//! up, gold for a clean mod and violet for one with warnings. With errors, red
//! spreads round the rings instead and they fall away as sand.
//!
//! Everything is set out in the model's own space and put on the view here, with
//! its depth, so the model hides what is behind it.

use std::f32::consts::{PI, TAU};

use eframe::egui::{pos2, vec2, Color32, Pos2, Vec2};

use crate::theme;

pub type Rgb = [f32; 3];

const GOLD: Rgb = [1.0, 0.745, 0.196];
const VIOLET: Rgb = [0.69, 0.47, 1.0];
pub const RED: Rgb = [1.0, 0.23, 0.22];
pub const DARK_RED: Rgb = [0.41, 0.055, 0.07];
pub const WHITE: Rgb = [1.0; 3];
const NEAR_BLACK: Rgb = [0.055, 0.016, 0.03];

/// When the result has to be in, in seconds from the start. While it isn't, the
/// rings climb once more, which takes `LOOP`.
const DECIDE: f32 = 0.8;
const LOOP: f32 = 1.1;
/// When the pillar of light goes up.
const HIT: f32 = 1.25;
const CLEAN_LENGTH: f32 = 2.6;
const ERROR_LENGTH: f32 = 3.4;
/// Climbing rings start this long after one another.
const CLIMBERS: [f32; 3] = [0.0, 0.16, 0.32];

/// What Validate found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Clean,
    Warnings,
    Errors,
}

impl Outcome {
    fn colour(self) -> Rgb {
        match self {
            Outcome::Clean => GOLD,
            Outcome::Warnings => VIOLET,
            Outcome::Errors => RED,
        }
    }
}

/// One run of the effect.
#[derive(Debug, Clone, Copy)]
pub struct Run {
    began: f64,
    /// `began`, plus the times the rings went round again.
    start: f64,
    /// None while the check still runs.
    pub outcome: Option<Outcome>,
    waiting: bool,
    settled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Moment {
    t: f32,
    /// Seconds since the very start, for the turning rings.
    turned: f32,
    /// None until the ending has begun.
    ending: Option<Outcome>,
}

impl Run {
    pub fn new(now: f64, outcome: Option<Outcome>) -> Self {
        Run {
            began: now,
            start: now,
            outcome,
            waiting: false,
            settled: false,
        }
    }

    /// The moment to draw, or None once it is over.
    fn moment(&mut self, now: f64) -> Option<Moment> {
        let mut t = (now - self.start).max(0.0) as f32;
        if !self.settled && !self.waiting && t >= DECIDE {
            self.waiting = self.outcome.is_none();
            self.settled = !self.waiting;
        }
        if self.waiting && t >= DECIDE + LOOP {
            let rounds = ((t - DECIDE) / LOOP).floor();
            self.start += f64::from(rounds * LOOP);
            t -= rounds * LOOP;
            self.settled = self.outcome.is_some();
            self.waiting = !self.settled;
        }
        let ending = self.outcome.filter(|_| self.settled);
        let length = match ending {
            Some(Outcome::Errors) => ERROR_LENGTH,
            _ => CLEAN_LENGTH,
        };
        (t < length).then_some(Moment {
            t,
            turned: (now - self.began).max(0.0) as f32,
            ending,
        })
    }
}

/// How a batch of triangles goes on what is already drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Add,
    Mix,
}

/// Triangles in drawing order: per vertex the position on the view (-1 to 1, with
/// its depth), the colour, how see-through it is (0 to 1) and an unused number.
pub type Batches = Vec<(Blend, Vec<f32>)>;

/// One frame of the effect.
#[derive(Debug, Default)]
pub struct Flare {
    /// Drawn before the model, which covers it.
    pub under: Batches,
    /// Drawn after the model and hidden by what is in front.
    pub around: Batches,
    /// Drawn last, over everything.
    pub over: Batches,
    /// A colour laid over the model, and how strongly.
    pub wash: Option<(Rgb, f32)>,
    /// An outline round the model: colour, strength, and its width as a share of
    /// half the view, across and up.
    pub outline: Option<(Rgb, f32, [f32; 2])>,
}

impl Flare {
    /// Draws another effect's frame over this one.
    pub fn add(&mut self, other: Flare) {
        self.under.extend(other.under);
        self.around.extend(other.around);
        self.over.extend(other.over);
        self.wash = other.wash.or(self.wash);
        self.outline = other.outline.or(self.outline);
    }
}

/// The view and the model the effect is drawn for.
#[derive(Debug, Clone, Copy)]
pub struct Scenery {
    pub view_proj: [f32; 16],
    /// Where the camera is.
    pub eye: [f32; 3],
    /// The view, in points.
    pub size: Vec2,
    /// The box round the model.
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Added light doesn't show on a light background.
    pub light_background: bool,
}

/// Draws one frame, or None once the effect is over.
pub fn draw(run: &mut Run, now: f64, scenery: &Scenery) -> Option<Flare> {
    let m = run.moment(now)?;
    let mut stage = Stage::new(scenery);
    match m.ending {
        Some(Outcome::Errors) => stage.sick(m),
        ending => stage.burst(m, ending),
    }
    Some(stage.out)
}

// ----- Small sums -----

/// How far `t` is from `a` to `b`, 0 to 1.
pub fn part(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

pub fn quick(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// A number from 0 to 1 that is always the same for the same `i`.
pub fn chance(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
    x = (x ^ (x >> 12)).wrapping_mul(0x297a_2d39);
    ((x ^ (x >> 15)) >> 8) as f32 / 16_777_216.0
}

/// Chance that changes smoothly along `x` and repeats every `every`.
pub fn drift(x: f32, every: u32, seed: u32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let i = i.max(0.0) as u32;
    let at = |k: u32| chance((k % every).wrapping_add(seed * 977));
    at(i) + (at(i + 1) - at(i)) * f * f * (3.0 - 2.0 * f)
}

// ----- Drawing -----

/// A ring round the model: how far outside it, along its longer and its shorter
/// side, and how wide the band is.
#[derive(Clone, Copy)]
struct Ring {
    out: (f32, f32),
    wide: f32,
    /// Dashes in the ring, or 0 for a whole one.
    dashes: u32,
    turn: f32,
    alpha: f32,
}

const CLIMBING: (f32, f32) = (0.95, 1.15);

/// What one frame is drawn on. The Model Splicer's effects ([`crate::splice_fx`])
/// use it too.
pub struct Stage<'a> {
    pub s: &'a Scenery,
    pub out: Flare,
    pub accent: Rgb,
    pub centre: [f32; 2],
    half: [f32; 2],
    /// The model is longer from side to side (y) than from end to end (x).
    across: bool,
    pub ground: f32,
    height: f32,
    /// What counts as a metre beside a locomotive, for a model of this size.
    unit: f32,
    /// Points on screen per point of a view 560 points high.
    pub scale: f32,
    /// How far away the model is, as its fourth coordinate on the view.
    pub away: f32,
}

#[derive(Clone, Copy)]
pub enum Layer {
    Under,
    Around,
    Over,
}

pub type Spot = [f32; 3];

impl<'a> Stage<'a> {
    pub fn new(s: &'a Scenery) -> Self {
        let half = [0, 1].map(|i| ((s.max[i] - s.min[i]) * 0.5).max(0.005));
        let centre = [0, 1].map(|i| (s.max[i] + s.min[i]) * 0.5);
        // Foundations reach below the ground, the rings lie on it.
        let ground = if s.min[2] < 0.0 && s.max[2] > 0.0 {
            0.0
        } else {
            s.min[2]
        };
        let a = theme::p().accent;
        let mut stage = Stage {
            s,
            out: Flare::default(),
            accent: rgb(a),
            centre,
            half,
            across: half[1] > half[0],
            ground,
            height: (s.max[2] - ground).max(half[0].max(half[1]) * 0.05),
            unit: half[0].max(half[1]) * 0.106,
            scale: s.size.y / 560.0,
            away: 1.0,
        };
        let middle = [centre[0], centre[1], ground + stage.height * 0.5];
        stage.away = stage.project(middle).map_or(1.0, |(_, w)| w);
        stage
    }

    /// A place in the model's space on the view, and its distance.
    pub fn project(&self, p: [f32; 3]) -> Option<(Spot, f32)> {
        let m = &self.s.view_proj;
        let c = |r: usize| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
        let w = c(3);
        (w > 1e-4).then(|| ([c(0) / w, c(1) / w, c(2) / w], w))
    }

    fn batch(&mut self, layer: Layer, blend: Blend) -> &mut Vec<f32> {
        let blend = if self.s.light_background {
            Blend::Mix
        } else {
            blend
        };
        let list = match layer {
            Layer::Under => &mut self.out.under,
            Layer::Around => &mut self.out.around,
            Layer::Over => &mut self.out.over,
        };
        if list.last().is_none_or(|(b, _)| *b != blend) {
            list.push((blend, Vec::new()));
        }
        &mut list.last_mut().expect("one was just added").1
    }

    pub fn triangle(&mut self, to: (Layer, Blend), t: [(Spot, f32); 3], c: Rgb) {
        let out = self.batch(to.0, to.1);
        for (p, alpha) in t {
            out.extend(p);
            out.extend(c);
            out.extend([1.0 - alpha.clamp(0.0, 1.0), 0.0]);
        }
    }

    /// Four corners in order round the edge, any of which may be behind the camera.
    pub fn quad(&mut self, to: (Layer, Blend), q: [Option<Spot>; 4], alpha: [f32; 4], c: Rgb) {
        if let [Some(p), Some(q), Some(r), Some(s)] = q {
            let v = [(p, alpha[0]), (q, alpha[1]), (r, alpha[2]), (s, alpha[3])];
            self.triangle(to, [v[0], v[1], v[2]], c);
            self.triangle(to, [v[0], v[2], v[3]], c);
        }
    }

    /// Half the length and width of a ring this far outside the model. A model
    /// that fills its corners pushes the ring out until they fit.
    fn radii(&self, (long, short): (f32, f32)) -> [f32; 2] {
        let far = if self.across {
            [short, long]
        } else {
            [long, short]
        };
        let r = [0, 1].map(|i| (self.half[i] + far[i] * self.unit).max(1e-3));
        let corner = (self.half[0] / r[0]).hypot(self.half[1] / r[1]).max(1.0);
        r.map(|v| v * corner)
    }

    /// A place on a ring: `angle` round it, `more` further out, `up` above ground.
    fn on(&self, r: [f32; 2], angle: f32, more: f32, up: f32) -> [f32; 3] {
        let (s, c) = angle.sin_cos();
        [
            self.centre[0] + c * (r[0] + more),
            self.centre[1] + s * (r[1] + more),
            self.ground + up,
        ]
    }

    fn at(&self, r: [f32; 2], angle: f32, more: f32, up: f32) -> Option<Spot> {
        self.project(self.on(r, angle, more, up)).map(|(p, _)| p)
    }

    fn ring(&mut self, layer: Layer, ring: Ring, up: f32, c: Rgb) {
        if ring.alpha <= 0.0 {
            return;
        }
        let r = self.radii(ring.out);
        let wide = ring.wide * self.unit;
        const FINE: u32 = 4;
        let n = if ring.dashes > 0 {
            ring.dashes * FINE * 2
        } else {
            160
        };
        for i in 0..n {
            if ring.dashes > 0 && i % (FINE * 2) > FINE {
                continue;
            }
            let a = i as f32 / n as f32 * TAU + ring.turn;
            let b = a + TAU / n as f32;
            let q = [(a, 0.0), (b, 0.0), (b, wide), (a, wide)];
            let q = q.map(|(angle, more)| self.at(r, angle, more, up));
            self.quad((layer, Blend::Add), q, [ring.alpha; 4], c);
        }
    }

    /// The whole view in one colour.
    fn veil(&mut self, layer: Layer, blend: Blend, c: Rgb, alpha: f32) {
        if alpha > 0.0 {
            let q = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
            let q = q.map(|[x, y]| Some([x, y, 0.0]));
            self.quad((layer, blend), q, [alpha; 4], c);
        }
    }

    /// A point `x`, `y` points away from a place on the view.
    pub fn beside(&self, p: Spot, x: f32, y: f32) -> Spot {
        let s = self.s.size;
        [p[0] + x / s.x * 2.0, p[1] - y / s.y * 2.0, p[2]]
    }

    /// A star with four points and a glow round it, `r` points large.
    pub fn star(&mut self, layer: Layer, p: Spot, r: f32, c: Rgb) {
        let to = (layer, Blend::Add);
        let pale = mix(c, WHITE, 0.75);
        for i in 0..8 {
            let reach = |i: u32| {
                let far = match i % 4 {
                    0 => r,
                    2 => r * 0.62,
                    _ => r * 0.13,
                };
                let (s, k) = (i as f32 * PI / 4.0).sin_cos();
                (s * far, -k * far)
            };
            let (a, b) = (reach(i), reach(i + 1));
            let (a, b) = (self.beside(p, a.0, a.1), self.beside(p, b.0, b.1));
            self.triangle(to, [(p, 1.0), (a, 1.0), (b, 1.0)], pale);
        }
        for i in 0..12 {
            let edge = |i: u32| {
                let (s, k) = (i as f32 / 12.0 * TAU).sin_cos();
                self.beside(p, k * r * 0.5, s * r * 0.5)
            };
            let (a, b) = (edge(i), edge(i + 1));
            self.triangle(to, [(p, 0.5), (a, 0.0), (b, 0.0)], c);
        }
    }

    /// The rings on the ground, from the outside in. `tight` is 1 at rest.
    fn ground_rings(&self, turned: f32, tight: f32, alpha: f32) -> [Ring; 4] {
        let ring = |out: (f32, f32), wide, dashes, turn, a| {
            // Tighter or wider by a share of the whole ring, not of the gap.
            let more = |far: f32, side: f32| {
                let half = side / self.unit;
                (half + far) * tight - half
            };
            let (long, short) = (
                self.half[0].max(self.half[1]),
                self.half[0].min(self.half[1]),
            );
            Ring {
                out: (more(out.0, long), more(out.1, short)),
                wide,
                dashes,
                turn,
                alpha: a * alpha,
            }
        };
        [
            ring((4.15, 5.35), 0.3, 18, -turned * 1.1, 0.5),
            ring((2.95, 4.15), 0.22, 0, 0.0, 1.0),
            ring((2.15, 3.35), 0.5, 44, turned * 1.6, 0.75),
            ring((1.35, 2.15), 0.1, 0, 0.0, 1.0),
        ]
    }

    /// How high a climbing ring is and how bright, `t` seconds into a round.
    fn climb(&self, t: f32, late: f32) -> (f32, f32) {
        let up = part(t, 0.3 + late, 1.1 + late).powi(3) * self.height * 1.19;
        let bright = (part(t, 0.3 + late, 1.15 + late) * PI).sin();
        (up, bright)
    }

    /// The rings, and the pillar of light once the result is in.
    fn burst(&mut self, m: Moment, ending: Option<Outcome>) {
        // Until then everything but the climbing rings holds still at DECIDE.
        let t = if ending.is_some() {
            m.t
        } else {
            m.t.min(DECIDE)
        };
        let result = ending.map_or(self.accent, Outcome::colour);
        let on = quick(part(t, 0.0, 0.35));
        let off = 1.0 - part(t, HIT + 0.55, HIT + 1.0);
        let c = mix(self.accent, result, part(t, HIT - 0.12, HIT));
        let lit = part(t, HIT, HIT + 0.12);
        let fade = 1.0 - part(t, HIT + 0.3, HIT + 0.85).powi(3);
        let tight =
            on * (1.0 - 0.1 * quick(part(t, 0.9, HIT)) + 0.2 * quick(part(t, HIT, HIT + 0.3)));

        self.veil(
            Layer::Under,
            Blend::Mix,
            [0.016, 0.03, 0.07],
            0.45 * on * off,
        );
        for ring in self.ground_rings(m.turned, tight, on * off) {
            self.ring(Layer::Under, ring, 0.0, c);
        }
        if lit > 0.0 && fade > 0.0 {
            self.pillar(result, lit * fade, 0.4 + 0.6 * fade);
            let k = part(t, HIT, HIT + 0.6);
            if k < 1.0 {
                let far = quick(k);
                for (out, wide, c) in [
                    ((12.0, 7.0), 1.4, result),
                    ((7.0, 7.0), 0.5, mix(result, WHITE, 0.6)),
                ] {
                    let ring = Ring {
                        out: (out.0 * far - 0.4, out.1 * far + 0.5),
                        wide: wide * (1.0 - k) + 0.05,
                        dashes: 0,
                        turn: 0.0,
                        alpha: (1.0 - k) * 0.85,
                    };
                    self.ring(Layer::Under, ring, 0.0, c);
                }
            }
        }
        for t in [m.t, m.t - LOOP] {
            // The second round only comes while the result isn't in.
            if t < 0.0 || (ending.is_some() && t < m.t) {
                continue;
            }
            for late in CLIMBERS {
                let (up, alpha) = self.climb(t, late);
                let ring = Ring {
                    out: CLIMBING,
                    wide: 0.35,
                    dashes: 0,
                    turn: 0.0,
                    alpha,
                };
                self.ring(Layer::Around, ring, up, mix(c, WHITE, 0.15));
            }
        }
        if ending.is_none() {
            return;
        }
        let wash = lit * (1.0 - part(t, HIT + 0.08, HIT + 0.6));
        if wash > 0.0 {
            self.out.wash = Some((mix(result, WHITE, 0.85), wash));
        }
        self.motes(t - HIT, result);
        let flash = 0.35 * lit * (1.0 - part(t, HIT + 0.05, HIT + 0.35));
        self.veil(Layer::Over, Blend::Add, result, flash);
    }

    /// Light going up from the ground round the model.
    fn pillar(&mut self, c: Rgb, alpha: f32, narrow: f32) {
        let r = self.radii((1.55, 2.35)).map(|v| v * narrow);
        let high = self.height + 1.6 * self.half[0].max(self.half[1]);
        // Brightest where the wall faces the camera and nothing at its edges, so it
        // looks filled.
        let (centre, eye) = (self.centre, self.s.eye);
        let facing = |angle: f32| {
            let (s, c) = angle.sin_cos();
            let look = vec2(eye[0] - centre[0] - c * r[0], eye[1] - centre[1] - s * r[1]);
            let n = vec2(c / r[0], s / r[1]).normalized();
            n.dot(look.normalized()).abs().powf(1.3)
        };
        const N: u32 = 72;
        for i in 0..N {
            let (a, b) = (i as f32 / N as f32 * TAU, (i + 1) as f32 / N as f32 * TAU);
            let (ga, gb) = (facing(a) * alpha * 0.42, facing(b) * alpha * 0.42);
            for (low, top, k0, k1) in [(0.0, 0.45, 1.0, 0.75), (0.45, 1.0, 0.75, 0.0)] {
                let q = [
                    self.at(r, a, 0.0, low * high),
                    self.at(r, b, 0.0, low * high),
                    self.at(r, b, 0.0, top * high),
                    self.at(r, a, 0.0, top * high),
                ];
                let alpha = [ga * k0, gb * k0, gb * k1, ga * k1];
                self.quad((Layer::Under, Blend::Add), q, alpha, c);
            }
        }
    }

    /// Sparks rising off the model, `t` seconds after the pillar went up.
    fn motes(&mut self, t: f32, c: Rgb) {
        for i in 0..46 {
            let k = |n: u32| chance(i * 11 + n);
            let done = (t - k(0) * 0.35) / (0.6 + k(1) * 0.4);
            if !(0.0..1.0).contains(&done) {
                continue;
            }
            let r = self.radii((1.5, 2.5));
            let p = [
                self.centre[0] + (k(2) * 2.0 - 1.0) * r[0],
                self.centre[1] + (k(3) * 2.0 - 1.0) * r[1],
                self.ground + quick(done) * self.height * (0.7 + 1.4 * k(4)),
            ];
            if let Some((p, _)) = self.project(p) {
                let size = (5.0 + 13.0 * k(5)) * (done * PI).sin() * self.scale;
                self.star(Layer::Around, p, size, c);
            }
        }
    }

    // ----- Errors -----

    fn sick(&mut self, m: Moment) {
        let t = m.t;
        let ill = part(t, DECIDE, 1.45);
        let end = 1.0 - part(t, 2.95, ERROR_LENGTH);
        let pulse = 0.5 - 0.5 * ((t - 1.1).max(0.0) * TAU / 0.95).cos();
        // The rings slow down and stop.
        let since = t - DECIDE;
        let turned = m.turned - since + (1.0 - (-since * 3.2).exp()) / 3.2;

        self.veil(
            Layer::Under,
            Blend::Mix,
            [0.016, 0.03, 0.07],
            0.45 * (1.0 - ill),
        );
        self.veil(
            Layer::Under,
            Blend::Mix,
            [0.04, 0.008, 0.024],
            0.5 * ill * end,
        );
        self.edges(RED, (0.12 + 0.18 * pulse) * ill * end);
        for (i, ring) in self.ground_rings(turned, 1.0, 1.0).into_iter().enumerate() {
            self.wasting(ring, t, i as u32, None, end);
        }
        for (i, late) in CLIMBERS.into_iter().enumerate() {
            let (_, bright) = self.climb(DECIDE, late);
            let ring = Ring {
                out: CLIMBING,
                wide: 0.35,
                dashes: 0,
                turn: 0.0,
                alpha: bright + (1.0 - bright) * part(t, DECIDE, DECIDE + 0.2),
            };
            self.wasting(ring, t, 4 + i as u32, Some(late), end);
        }
        let outline = part(t, 1.2, 1.45) * end;
        if outline > 0.0 {
            let w = 3.0 * self.scale.max(0.6);
            let wide = [w / self.s.size.x * 2.0, w / self.s.size.y * 2.0];
            self.out.outline = Some((RED, outline, wide));
        }
        self.out.wash = Some(([0.1, 0.012, 0.03], (0.4 - 0.12 * pulse) * ill * end));
        let k = part(t, 1.4, 1.5);
        self.sign(k * end, (1.0 + 0.6 * (1.0 - k)) * (1.0 + 0.03 * pulse));
    }

    /// How high a climbing ring got before it stopped, `t` seconds in.
    fn stalled(&self, t: f32, late: f32) -> f32 {
        let from = self.climb(DECIDE.min(t), late).0;
        let to = self.height * (0.87 - late * 1.9);
        from + (to - from) * (1.0 - (-(t - DECIDE).max(0.0) * 3.6).exp())
    }

    /// A ring that red spreads round from three spots. Behind the red it wears
    /// thin, breaks up, and its grains fall. `late` is given for a climbing ring.
    fn wasting(&mut self, mut ring: Ring, t: f32, id: u32, late: Option<f32>, end: f32) {
        ring.alpha *= end;
        let layer = if late.is_some() {
            Layer::Around
        } else {
            Layer::Under
        };
        let (add, over) = ((layer, Blend::Add), (layer, Blend::Mix));
        let seed = id * 7919;
        let spots = [0.0, 2.2, 4.2].map(|a| a + chance(seed + a as u32) * 2.0);
        // Seconds since the red got to this angle, less than 0 before it does.
        let since = |angle: f32| {
            let a = angle.rem_euclid(TAU);
            let near = spots
                .iter()
                .map(|s| {
                    let d = (a - s).abs();
                    d.min((TAU - d).abs())
                })
                .fold(PI, f32::min);
            let uneven = drift(a / TAU * 64.0, 64, id + 1) * 0.14;
            t - (DECIDE + near * 0.36 + uneven + (id % 4) as f32 * 0.03)
        };
        let r = self.radii(ring.out);
        let wide = ring.wide * self.unit;
        let up = late.map_or(0.0, |l| self.stalled(t, l));
        let n = if ring.dashes > 0 {
            ring.dashes * 8
        } else {
            300
        };
        let mut pieces: Vec<([Option<Spot>; 4], Rgb)> = Vec::new();
        for i in 0..n {
            if ring.dashes > 0 && i % 8 > 4 {
                continue;
            }
            let k = |j: u32| chance(seed + 1000 + i * 13 + j);
            let a = i as f32 / n as f32 * TAU + ring.turn;
            let b = a + TAU / n as f32;
            let age = since(a);
            // Some stretches last longer than others.
            let lasts = 0.75 + drift(i as f32 * 0.3, n, id + 40) * 0.5;
            let worn = part(age, 0.2, 0.2 + lasts);
            if worn < 1.0 && k(0) > worn * worn * 0.9 {
                let (lo, hi) = (wide * worn * k(1) * 0.9, wide * (1.0 - worn * k(2) * 0.9));
                if hi > lo {
                    // It runs ahead of itself as a pale edge.
                    let hot = (1.0 - ((age - 0.03) / 0.09).abs()).clamp(0.0, 1.0);
                    let c = if age < 0.0 {
                        mix(self.accent, RED, hot * 0.6)
                    } else {
                        let live = mix(RED, [1.0, 0.78, 0.7], hot * 0.7);
                        mix(live, DARK_RED, part(age, 0.25, 1.15))
                    };
                    let q = [(a, lo), (b, lo), (b, hi), (a, hi)];
                    let q = q.map(|(angle, more)| self.at(r, angle, more, up));
                    if age > 0.25 {
                        pieces.push((q, c));
                    } else {
                        self.quad(add, q, [ring.alpha; 4], c);
                    }
                }
            }
            if age > 0.2 {
                self.sand(
                    over,
                    (r, wide),
                    (i, seed),
                    (a, t, age - 0.2, lasts),
                    late,
                    end,
                );
            }
        }
        for (q, c) in pieces {
            self.quad(over, q, [ring.alpha; 4], c);
        }
    }

    /// The grains of one piece of a ring. `free` is how long they have been
    /// coming loose, `lasts` how long that goes on.
    fn sand(
        &mut self,
        to: (Layer, Blend),
        (r, wide): ([f32; 2], f32),
        (i, seed): (u32, u32),
        (angle, t, free, lasts): (f32, f32, f32, f32),
        late: Option<f32>,
        strength: f32,
    ) {
        // They fall as if the model were as high as a locomotive.
        const PUSH: f32 = 0.25;
        const PULL: f32 = 3.6;
        let tall = self.height / 4.0;
        for j in 0..if late.is_some() { 22 } else { 7 } {
            let k = |n: u32| chance(seed.wrapping_mul(31) + (i * 32 + j) * 9 + n);
            let fell = free - k(0) * lasts;
            if fell <= 0.0 {
                continue;
            }
            let from = late.map_or(0.12, |l| self.stalled(t - fell, l) / tall);
            let lands = (-PUSH + (PUSH * PUSH + 4.0 * PULL * from).sqrt()) / (2.0 * PULL);
            let down = (fell - lands).max(0.0);
            let alpha = strength * (1.0 - down / 0.55);
            if alpha <= 0.0 {
                continue;
            }
            let air = fell.min(lands);
            let up = (from - PUSH * air - PULL * air * air).max(0.0) * tall;
            let spread = quick((down / 0.4).min(1.0));
            let slid = if late.is_some() { 0.9 } else { 1.6 };
            let away = (k(1) - 0.5) * (0.5 * air + slid * spread) + 0.35 * air;
            let aside = (k(2) - 0.5) * (0.3 * air + spread);
            let mut p = self.on(r, angle, wide * k(3) + away * self.unit, up);
            p[usize::from(!self.across)] += aside * self.unit;
            let Some((p, w)) = self.project(p) else {
                continue;
            };
            let near = self.away / w;
            let size = ((1.0 + 1.2 * k(4)) * near).clamp(1.1, 2.9) * self.scale.max(0.6);
            let c = if k(5) > 0.7 {
                [1.0, 0.59, 0.49]
            } else {
                mix(RED, DARK_RED, air * 0.45 + k(6) * 0.6)
            };
            // Drawn out a little as it gets faster.
            let long = size * 0.6 + (air * 5.0).min(3.5) * if down > 0.0 { 0.0 } else { 1.0 };
            let corners = [(-size * 0.6, 0.0), (size * 0.6, 0.0), (0.0, -size - long)];
            let corners = corners.map(|(x, y)| (self.beside(p, x, y), alpha));
            self.triangle(to, corners, c);
        }
    }

    /// The edges of the view, clear in the middle.
    fn edges(&mut self, c: Rgb, alpha: f32) {
        const N: u32 = 40;
        for i in 0..N {
            let at = |i: u32, r: f32| {
                let (s, k) = (i as f32 / N as f32 * TAU).sin_cos();
                Some([k * r, s * r, 0.0])
            };
            let q = [at(i, 0.25), at(i + 1, 0.25), at(i + 1, 1.5), at(i, 1.5)];
            let a = [0.0, 0.0, alpha * 1.1, alpha * 1.1];
            self.quad((Layer::Under, Blend::Add), q, a, c);
        }
    }

    /// The warning sign above the model.
    fn sign(&mut self, alpha: f32, grown: f32) {
        if alpha <= 0.0 {
            return;
        }
        let (size, r) = (self.s.size, 46.0 * self.scale);
        let mut top = f32::INFINITY;
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        for i in 0..8 {
            let p = [0, 1, 2].map(|k| {
                if i >> k & 1 == 0 {
                    self.s.min[k]
                } else {
                    self.s.max[k]
                }
            });
            if let Some((p, _)) = self.project(p) {
                let x = (p[0] * 0.5 + 0.5) * size.x;
                left = left.min(x);
                right = right.max(x);
                top = top.min((0.5 - p[1] * 0.5) * size.y);
            }
        }
        if left > right {
            return;
        }
        let side = (r * 1.4).min(size.x * 0.5);
        let x = ((left + right) * 0.5).clamp(side, size.x - side);
        let low = (r * 1.5).min(size.y * 0.5);
        let y = (top - r * 0.9).clamp(low, size.y - low);
        let at = pos2(x, y);
        let r = r * grown;
        for (k, c) in [(1.42, NEAR_BLACK), (1.22, RED), (0.78, NEAR_BLACK)] {
            self.blunt_triangle(at, r * k, c, alpha);
        }
        let pale = [1.0, 0.92, 0.9];
        let bar = [(-0.1, -0.42), (0.1, -0.42), (0.055, 0.12), (-0.055, 0.12)];
        let dot = [(-0.075, 0.2), (0.075, 0.2), (0.075, 0.35), (-0.075, 0.35)];
        for q in [bar, dot] {
            let q = q.map(|(x, y)| Some(self.flat(at + vec2(x, y) * r)));
            self.quad((Layer::Over, Blend::Mix), q, [alpha; 4], pale);
        }
    }

    /// A triangle standing on its side with its corners rounded off.
    fn blunt_triangle(&mut self, at: Pos2, r: f32, c: Rgb, alpha: f32) {
        let mut edge = Vec::new();
        for corner in [-PI / 2.0, PI / 6.0, PI * 5.0 / 6.0] {
            let middle = at + vec2(corner.cos(), corner.sin()) * r * 0.78;
            for i in 0..=6 {
                let a = corner + (i as f32 / 6.0 - 0.5) * TAU / 3.0;
                edge.push(self.flat(middle + vec2(a.cos(), a.sin()) * r * 0.16));
            }
        }
        let middle = self.flat(at);
        for i in 0..edge.len() {
            let t = [middle, edge[i], edge[(i + 1) % edge.len()]];
            self.triangle((Layer::Over, Blend::Mix), t.map(|p| (p, alpha)), c);
        }
    }

    /// A point of the view, counted from its top left.
    fn flat(&self, p: Pos2) -> Spot {
        let s = self.s.size;
        [p.x / s.x * 2.0 - 1.0, 1.0 - p.y / s.y * 2.0, 0.0]
    }
}

fn rgb(c: Color32) -> Rgb {
    [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks along y at a model near the origin, with a real perspective.
    fn scenery(half: [f32; 3], away: f32, size: Vec2) -> Scenery {
        let (near, far) = (0.1, 1000.0);
        let (a, b) = (
            (far + near) / (far - near),
            -2.0 * far * near / (far - near),
        );
        Scenery {
            // x stays, z goes up, y goes away from the camera.
            view_proj: [
                1.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                a,
                1.0,
                0.0,
                1.0,
                0.0,
                0.0,
                0.0,
                0.0,
                a * away + b,
                away,
            ],
            eye: [0.0, -away, 0.0],
            size,
            min: [-half[0], -half[1], 0.0],
            max: [half[0], half[1], half[2]],
            light_background: false,
        }
    }

    fn frames(outcome: Outcome, s: &Scenery) -> Vec<Flare> {
        let mut run = Run::new(10.0, Some(outcome));
        let mut all = Vec::new();
        while let Some(f) = draw(&mut run, 10.0 + all.len() as f64 / 60.0, s) {
            all.push(f);
            assert!(all.len() < 60 * 5, "it never ends");
        }
        all
    }

    #[test]
    fn every_ending_ends_and_draws_sound_triangles() {
        for s in [
            scenery([9.4, 1.4, 4.0], 30.0, vec2(1000.0, 560.0)),
            scenery([1.0, 12.0, 30.0], 8.0, vec2(300.0, 700.0)),
            scenery([0.2, 0.2, 0.0], 1.0, vec2(20.0, 20.0)),
        ] {
            for (outcome, length) in [
                (Outcome::Clean, CLEAN_LENGTH),
                (Outcome::Warnings, CLEAN_LENGTH),
                (Outcome::Errors, ERROR_LENGTH),
            ] {
                let all = frames(outcome, &s);
                assert!((all.len() as f32 / 60.0 - length).abs() < 0.05);
                for f in &all {
                    for (_, v) in f.under.iter().chain(&f.around).chain(&f.over) {
                        assert_eq!(v.len() % 24, 0);
                        assert!(v.iter().all(|x| x.is_finite()));
                        assert!(v.chunks(8).all(|v| (0.0..=1.0).contains(&v[6])));
                    }
                }
            }
        }
    }

    #[test]
    fn only_errors_outline_the_model() {
        let s = scenery([9.4, 1.4, 4.0], 30.0, vec2(1000.0, 560.0));
        let outlined = |o| frames(o, &s).iter().any(|f| f.outline.is_some());
        assert!(outlined(Outcome::Errors));
        assert!(!outlined(Outcome::Clean) && !outlined(Outcome::Warnings));
    }

    #[test]
    fn it_waits_for_the_result_without_a_jump() {
        let mut run = Run::new(0.0, None);
        for i in 0..600 {
            let m = run.moment(f64::from(i) / 60.0).expect("still waiting");
            assert!(m.ending.is_none() && m.t < DECIDE + LOOP);
        }
        run.outcome = Some(Outcome::Errors);
        let begins = (600..800).find(|i| {
            let m = run.moment(f64::from(*i) / 60.0);
            m.is_some_and(|m| m.ending.is_some())
        });
        // At most one more round, and the ending starts from its first moment.
        let i = begins.expect("the ending comes");
        assert!(i <= 600 + 67);
        let m = run.moment(f64::from(i) / 60.0).unwrap();
        assert!((m.t - DECIDE).abs() < 0.03);
        assert!(run.moment(f64::from(i) / 60.0 + 4.0).is_none());
    }

    #[test]
    fn a_ring_goes_round_the_corners() {
        for half in [[9.4, 1.4, 4.0], [1.4, 9.4, 4.0], [5.0, 5.0, 5.0]] {
            let s = scenery(half, 40.0, vec2(1000.0, 560.0));
            let r = Stage::new(&s).radii(CLIMBING);
            assert!((half[0] / r[0]).hypot(half[1] / r[1]) <= 1.0001);
        }
    }
}
