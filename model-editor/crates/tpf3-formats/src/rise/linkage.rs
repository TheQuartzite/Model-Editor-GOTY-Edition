//! The shape of a pantograph seen from the side, and how it folds.
//!
//! Two arms: the lower one turns on a hinge at the base, the upper one on the elbow
//! between them, and the head on top stays level and goes straight up and down. A
//! diamond is the same thing twice, mirrored about the head.

use crate::mdl::IDENTITY;

/// A place seen from the side: along the vehicle, and up.
pub type Side = [f64; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    OneArm,
    Diamond,
}

/// What a triangle of a pantograph belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bone {
    /// Stays where it is.
    Base,
    Lower,
    Upper,
    Head,
    /// The other half of a diamond.
    Lower2,
    Upper2,
    /// The thin rod below the lower arm: from the base to the knuckle.
    Rod,
    /// The one below the upper arm: from the lower arm to the head.
    Rod2,
    /// Not of the pantograph: the rest of a vehicle it is one mesh with.
    Other,
}

impl Bone {
    pub const MOVING: [Bone; 7] = [
        Bone::Lower,
        Bone::Upper,
        Bone::Head,
        Bone::Lower2,
        Bone::Upper2,
        Bone::Rod,
        Bone::Rod2,
    ];

    /// What its part and files are called.
    pub fn name(self) -> &'static str {
        match self {
            Bone::Base => "base",
            Bone::Lower => "lower",
            Bone::Upper => "upper",
            Bone::Head => "head",
            Bone::Lower2 => "lower2",
            Bone::Upper2 => "upper2",
            Bone::Rod => "rod",
            Bone::Rod2 => "rod2",
            Bone::Other => "other",
        }
    }
}

/// The joints as the model has them, and the height at which it touches the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Linkage {
    pub kind: Kind,
    pub hinge: Side,
    pub elbow: Side,
    pub head: Side,
    /// Top of the middle of the head, where the wire runs.
    pub contact: f64,
    /// Ends of the two rods, lower end first, if it has them.
    pub rods: [Option<[Side; 2]>; 2],
}

fn len(a: Side, b: Side) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Distance from `p` to the line from `a` to `b`.
fn off(p: Side, a: Side, b: Side) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    len(p, [a[0] + t * dx, a[1] + t * dz])
}

/// The move that takes `a` to `a2` and turns the line to `b` into the line to `b2`.
fn swing(a: Side, b: Side, a2: Side, b2: Side) -> [f64; 16] {
    let angle = |a: Side, b: Side| (b[1] - a[1]).atan2(b[0] - a[0]);
    let (s, c) = (angle(a2, b2) - angle(a, b)).sin_cos();
    let mut m = IDENTITY;
    (m[0], m[2], m[8], m[10]) = (c, s, -s, c);
    m[12] = a2[0] - (c * a[0] - s * a[1]);
    m[14] = a2[1] - (s * a[0] + c * a[1]);
    m
}

impl Linkage {
    /// The joints as a setting of the model, and back. The height of the contact is
    /// a setting of its own.
    pub fn text(&self) -> String {
        let kind = match self.kind {
            Kind::OneArm => "one_arm",
            Kind::Diamond => "diamond",
        };
        let mut out = kind.to_string();
        for v in [self.hinge, self.elbow, self.head].iter().flatten() {
            out += &format!(" {v:.4}");
        }
        for (i, r) in self.rods.iter().enumerate() {
            if let Some(r) = r {
                out += &format!(" rod{}", i + 1);
                for v in r.iter().flatten() {
                    out += &format!(" {v:.4}");
                }
            }
        }
        out
    }

    pub fn from_text(text: &str, contact: f64) -> Option<Linkage> {
        let mut groups = text.split(" rod");
        let mut words = groups.next()?.split_whitespace();
        let kind = match words.next()? {
            "one_arm" => Kind::OneArm,
            "diamond" => Kind::Diamond,
            _ => return None,
        };
        let v: Vec<f64> = words.map_while(|w| w.parse().ok()).collect();
        let [a, b, c, d, e, f] = v[..] else {
            return None;
        };
        let mut rods = [None; 2];
        for g in groups {
            let v: Vec<f64> = g.split_whitespace().map_while(|w| w.parse().ok()).collect();
            if let [n, a, b, c, d] = v[..] {
                *rods.get_mut((n as usize).checked_sub(1)?)? = Some([[a, b], [c, d]]);
            }
        }
        Some(Linkage {
            kind,
            rods,
            hinge: [a, b],
            elbow: [c, d],
            head: [e, f],
            contact,
        })
    }

    /// The joints of the same pantograph with its head's top at `z`.
    pub fn moved_to(&self, z: f64) -> Option<Linkage> {
        let (elbow, head) = self.solve(z)?;
        let mut rods = self.rods;
        for ((_, ends), r) in self.rod_ends(elbow, head).into_iter().zip(rods.iter_mut()) {
            *r = r.and(ends);
        }
        Some(Linkage {
            rods,
            elbow,
            head,
            contact: z,
            ..*self
        })
    }

    fn arms(&self) -> (f64, f64) {
        (len(self.hinge, self.elbow), len(self.elbow, self.head))
    }

    fn mirror(&self, p: Side) -> Side {
        [2.0 * self.head[0] - p[0], p[1]]
    }

    /// How far the head drifts along the roof from up to folded, and the height of its
    /// joint folded. Arms of about the same length only lie down flat if it does.
    fn drift(&self) -> (f64, f64) {
        let h = self.hinge;
        let (a, b) = self.arms();
        let folded = h[1] + 0.16 * a;
        if self.kind == Kind::Diamond || self.head[1] < folded + 0.2 {
            return (0.0, folded);
        }
        let way = (self.elbow[0] - h[0]).signum();
        let up = 0.14 * a;
        let e = [h[0] + way * (a * a - up * up).sqrt(), h[1] + up];
        let along = (b * b - (folded - e[1]).powi(2)).max(0.0).sqrt();
        let x = e[0] + (self.head[0] - self.elbow[0]).signum() * along;
        ((x - self.head[0]).clamp(-0.6, 0.6), folded)
    }

    /// Elbow and head joint with the head's top at `z`, or `None` if the arms don't
    /// reach that way.
    fn solve(&self, z: f64) -> Option<(Side, Side)> {
        let h = self.hinge;
        let up = self.head[1] + z - self.contact;
        let (drift, folded) = self.drift();
        // Hardly at all near the wire, and most of it near the roof.
        let share = ((self.head[1] - up) / (self.head[1] - folded)).max(0.0);
        let top = [
            self.head[0]
                + if drift == 0.0 {
                    0.0
                } else {
                    drift * share.min(1.1).powi(2)
                },
            up,
        ];
        let (a, b) = self.arms();
        if a < 1e-3 || b < 1e-3 {
            return None;
        }
        // The elbow stays on the side of the line from hinge to head it is on now.
        let was = (self.head[0] - h[0]) * (self.elbow[1] - h[1])
            - (self.head[1] - h[1]) * (self.elbow[0] - h[0]);
        let d = len(h, top);
        if d < 1e-6 || d > a + b || d < (a - b).abs() {
            return None;
        }
        let u = [(top[0] - h[0]) / d, (top[1] - h[1]) / d];
        let along = (a * a - b * b + d * d) / (2.0 * d);
        let off = (a * a - along * along).max(0.0).sqrt() * was.signum();
        let e = [
            h[0] + along * u[0] - off * u[1],
            h[1] + along * u[1] + off * u[0],
        ];
        Some((e, top))
    }

    /// Where the ends of both rods go with the elbow and the head there.
    fn rod_ends(&self, elbow: Side, top: Side) -> [(Bone, Option<[Side; 2]>); 2] {
        let go = |m: [f64; 16], p: Side| {
            [
                m[0] * p[0] + m[8] * p[1] + m[12],
                m[2] * p[0] + m[10] * p[1] + m[14],
            ]
        };
        let lower = swing(self.hinge, self.elbow, self.hinge, elbow);
        let upper = swing(self.elbow, self.head, elbow, top);
        let shift = |p: Side| [p[0] + top[0] - self.head[0], p[1] + top[1] - self.head[1]];
        [
            (Bone::Rod, self.rods[0].map(|[a, b]| [a, go(upper, b)])),
            (
                Bone::Rod2,
                self.rods[1].map(|[a, b]| [go(lower, a), shift(b)]),
            ),
        ]
    }

    /// How each part moves from where the model has it, with the head's top at `z`.
    pub fn pose(&self, z: f64) -> Option<Vec<(Bone, [f64; 16])>> {
        let (elbow, top) = self.solve(z)?;
        let mut out = vec![
            (
                Bone::Lower,
                swing(self.hinge, self.elbow, self.hinge, elbow),
            ),
            (Bone::Upper, swing(self.elbow, self.head, elbow, top)),
            (Bone::Head, {
                let mut m = IDENTITY;
                (m[12], m[14]) = (top[0] - self.head[0], top[1] - self.head[1]);
                m
            }),
        ];
        for ((bone, to), from) in self.rod_ends(elbow, top).into_iter().zip(self.rods) {
            if let (Some([a2, b2]), Some([a, b])) = (to, from) {
                out.push((bone, swing(a, b, a2, b2)));
            }
        }
        if self.kind == Kind::Diamond {
            let [h, e, t, e2, t2] =
                [self.hinge, self.elbow, self.head, elbow, top].map(|p| self.mirror(p));
            out.push((Bone::Lower2, swing(h, e, h, e2)));
            out.push((Bone::Upper2, swing(e, t, e2, t2)));
        }
        Some(out)
    }

    /// The lowest and highest the top of its head goes: down until the head or the
    /// elbow would sink below the hinge, up until the arms are nearly straight.
    pub fn reach(&self) -> Option<(f64, f64)> {
        let ok = |z: f64| {
            let (a, b) = self.arms();
            self.solve(z).is_some_and(|(elbow, top)| {
                top[1] >= self.hinge[1] + 0.05
                    && elbow[1] >= self.elbow[1].min(self.hinge[1]) - 0.03
                    && len(self.hinge, top) <= (a + b) * 0.99
            })
        };
        let step = 0.005;
        let mut start = self.contact;
        // A model that has it nearly straight, or folded flat, is just outside.
        for i in 0..80 {
            let d = f64::from(i) * step;
            if let Some(z) = [self.contact - d, self.contact + d]
                .into_iter()
                .find(|z| ok(*z))
            {
                start = z;
                break;
            }
        }
        if !ok(start) {
            return None;
        }
        let go = |way: f64| {
            let mut z = start;
            while ok(z + way * step) && (z - start).abs() < 20.0 {
                z += way * step;
            }
            z
        };
        Some((go(-1.0), go(1.0)))
    }

    /// How low its head goes when it is put away: a little above the hinge, as the
    /// base and what stands round it are in the way.
    pub fn folded(&self) -> f64 {
        self.contact - self.head[1] + self.drift().1
    }

    /// Which part a point is on, and how far off its middle line.
    fn nearest(&self, p: Side) -> (Bone, f64) {
        let above = |z: f64, d: f64| if d > 0.0 { d + z } else { 0.0 };
        let mut all = vec![
            (Bone::Base, above(0.02, p[1] - self.hinge[1])),
            (Bone::Head, above(0.02, self.head[1] - p[1])),
            (Bone::Lower, off(p, self.hinge, self.elbow)),
            (Bone::Upper, off(p, self.elbow, self.head)),
        ];
        if self.kind == Kind::Diamond {
            let [h, e] = [self.hinge, self.elbow].map(|p| self.mirror(p));
            all.push((Bone::Lower2, off(p, h, e)));
            all.push((Bone::Upper2, off(p, e, self.head)));
        }
        all.into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((Bone::Base, 0.0))
    }

    /// The part each triangle belongs to. `pieces` numbers the loose piece each one
    /// is in. A piece goes with one part whole: a knuckle or a bolt torn between two
    /// arms would come apart when they turn. Only what runs along two arms, so was
    /// modelled as one piece, is split up.
    pub fn sort(&self, triangles: &[[[f64; 3]; 3]], pieces: &[u32]) -> Vec<Bone> {
        use std::collections::{BTreeMap, HashMap};
        let mut by_piece: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (i, p) in pieces.iter().enumerate() {
            by_piece.entry(*p).or_default().push(i);
        }
        let whole: HashMap<u32, Bone> = by_piece
            .into_iter()
            .filter_map(|(id, list)| {
                let tris: Vec<[[f64; 3]; 3]> = list.iter().map(|i| triangles[*i]).collect();
                Some((id, self.whole(&tris)?))
            })
            .collect();
        triangles
            .iter()
            .zip(pieces)
            .map(|(t, p)| {
                whole.get(p).copied().unwrap_or_else(|| {
                    self.nearest([0, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0))
                        .0
                })
            })
            .collect()
    }

    /// The part a loose piece is on, or `None` for one that is several of them.
    fn whole(&self, tris: &[[[f64; 3]; 3]]) -> Option<Bone> {
        use std::collections::BTreeMap;
        let shape = Shape::of(tris);
        for (bone, r) in [Bone::Rod, Bone::Rod2].into_iter().zip(self.rods) {
            if shape.is_long() && r.is_some_and(|r| shape.is_between(r[0], r[1], 0.06)) {
                return Some(bone);
            }
        }
        let mid = [0, 1].map(|k| (shape.lo[k] + shape.hi[k]) / 2.0);
        // Everything about the head goes with it, also what hangs a little below its
        // joint. What reaches down from there is the end of the arm.
        if shape.lo[1] > self.head[1] - 0.15
            && len(mid, self.head) < 0.35
            && (shape.hi[0] - self.head[0])
                .abs()
                .max((shape.lo[0] - self.head[0]).abs())
                < 0.45
        {
            return Some(Bone::Head);
        }
        let mut votes: BTreeMap<Bone, f64> = BTreeMap::new();
        // How far it goes along each part: from and to.
        let mut along: BTreeMap<Bone, (f64, f64)> = BTreeMap::new();
        for t in tris {
            // Long triangles say more than the small ones round a bolt.
            for i in 0..3 {
                for (q, w) in along_edge(t[i], t[(i + 1) % 3]) {
                    let q = [q[0], q[2]];
                    let bone = self.nearest(q).0;
                    *votes.entry(bone).or_default() += w;
                    if let Some((a, b)) = self.ends(bone) {
                        let at = share(q, a, b);
                        let r = along.entry(bone).or_insert((at, at));
                        *r = (r.0.min(at), r.1.max(at));
                    }
                }
            }
        }
        let sum: f64 = votes.values().sum();
        let (bone, most) = votes.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
        let arms = along.values().filter(|(a, b)| b - a > 0.4).count();
        let enough = match arms {
            0 => true,
            1 => most >= sum * 0.6,
            _ => most >= sum * 0.85,
        };
        if !enough {
            return None;
        }
        // The knuckle is the upper arm's lower end: the rod below pulls on it.
        if arms == 0 && matches!(bone, Bone::Lower | Bone::Lower2) {
            if let Some((a, b)) = self.ends(bone) {
                if share(mid, a, b) > 0.8 {
                    return Some(if bone == Bone::Lower {
                        Bone::Upper
                    } else {
                        Bone::Upper2
                    });
                }
            }
        }
        // What only stands round the hinge is the base's.
        if arms == 0 && matches!(bone, Bone::Lower | Bone::Lower2) {
            if let Some((a, b)) = self.ends(bone) {
                if share(mid, a, b) < 0.15 {
                    return Some(Bone::Base);
                }
            }
        }
        Some(bone)
    }

    /// The two joints of an arm.
    fn ends(&self, bone: Bone) -> Option<(Side, Side)> {
        match bone {
            Bone::Lower => Some((self.hinge, self.elbow)),
            Bone::Upper => Some((self.elbow, self.head)),
            Bone::Lower2 => Some((self.mirror(self.hinge), self.mirror(self.elbow))),
            Bone::Upper2 => Some((self.mirror(self.elbow), self.head)),
            _ => None,
        }
    }
}

/// How far along the line from `a` to `b` a point is: 0 at `a`, 1 at `b`.
fn share(p: Side, a: Side, b: Side) -> f64 {
    let l = len(a, b).max(1e-6);
    ((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / (l * l)
}

/// A loose piece seen from the side.
struct Shape {
    lo: Side,
    hi: Side,
    /// Across the vehicle.
    y: (f64, f64),
    /// Ends of its middle line, the lower one first.
    ends: [Side; 2],
    thick: f64,
}

impl Shape {
    fn of(tris: &[[[f64; 3]; 3]]) -> Shape {
        let all = || tris.iter().flatten();
        let range = |k: usize| {
            all().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p[k]), hi.max(p[k]))
            })
        };
        let (x, y, z) = (range(0), range(1), range(2));
        let mid = [(x.0 + x.1) / 2.0, (z.0 + z.1) / 2.0];
        // The direction in which it is longest, to half a degree.
        let width = |angle: f64| {
            let (s, c) = angle.sin_cos();
            all().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                let at = (p[0] - mid[0]) * c + (p[2] - mid[1]) * s;
                (lo.min(at), hi.max(at))
            })
        };
        // It is thinnest across; near its corners a box is a little longer.
        let across = (0..360)
            .map(|i| f64::from(i) * std::f64::consts::PI / 360.0)
            .map(|a| {
                let w = width(a);
                (w.1 - w.0, a)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap_or((0.0, 0.0));
        let angle = across.1 + std::f64::consts::FRAC_PI_2;
        let (long, side) = (width(angle), width(across.1));
        let m = (side.0 + side.1) / 2.0;
        let end = |at: f64| {
            [
                mid[0] + at * angle.cos() + m * across.1.cos(),
                mid[1] + at * angle.sin() + m * across.1.sin(),
            ]
        };
        let mut ends = [end(long.0), end(long.1)];
        if ends[0][1] > ends[1][1] {
            ends.reverse();
        }
        Shape {
            lo: [x.0, z.0],
            hi: [x.1, z.1],
            y,
            ends,
            thick: across.0,
        }
    }

    fn long(&self) -> f64 {
        len(self.ends[0], self.ends[1])
    }

    fn is_long(&self) -> bool {
        self.long() > self.thick * 5.0
    }

    fn is_between(&self, a: Side, b: Side, by: f64) -> bool {
        let one = |a: Side, b: Side| len(self.ends[0], a) < by && len(self.ends[1], b) < by;
        one(a, b) || one(b, a)
    }

    /// The middle of a pin or a cross tube: round from the side.
    fn round(&self) -> Option<Side> {
        let (w, h) = (self.hi[0] - self.lo[0], self.hi[1] - self.lo[1]);
        (w > 0.02 && w < 0.25 && (w - h).abs() < w * 0.15).then(|| {
            [
                (self.lo[0] + self.hi[0]) / 2.0,
                (self.lo[1] + self.hi[1]) / 2.0,
            ]
        })
    }
}

/// Take the joints from the arms themselves, where those are pieces of their own.
/// `l` has the head's place already. False if there are no such arms.
/// The surface near the hinge is mostly the base's, which draws a fit away from it.
fn from_bars(l: &mut Linkage, triangles: &[[[f64; 3]; 3]], y: (f64, f64), z: (f64, f64)) -> bool {
    let flat: Vec<[f32; 3]> = triangles
        .iter()
        .flatten()
        .map(|p| p.map(|v| v as f32))
        .collect();
    let mut by_piece: std::collections::BTreeMap<u32, Vec<[[f64; 3]; 3]>> = Default::default();
    for (t, i) in triangles.iter().zip(crate::parts::loose_pieces(&flat)) {
        by_piece.entry(i).or_default().push(*t);
    }
    let shapes: Vec<Shape> = by_piece.values().map(|t| Shape::of(t)).collect();
    let tall = z.1 - z.0;
    let slope = |s: &Shape| (s.ends[1][0] - s.ends[0][0]).signum();
    let steep = |s: &Shape| (s.ends[1][1] - s.ends[0][1]) > s.long() * 0.15;
    let bars: Vec<&Shape> = shapes
        .iter()
        .filter(|s| s.is_long() && steep(s) && s.long() > tall * 0.3)
        .collect();
    // Two arms on each side of the head: every bar has a mirror image.
    let mirrored = |s: &Shape| {
        let m = |p: Side| [2.0 * l.head[0] - p[0], p[1]];
        bars.iter()
            .any(|o| o.is_between(m(s.ends[0]), m(s.ends[1]), 0.12) && slope(o) != slope(s))
    };
    let main: f64 = bars.iter().map(|s| s.thick).fold(0.0, f64::max);
    let two = bars.len() > 3
        && bars
            .iter()
            .filter(|s| s.thick > main * 0.5)
            .all(|s| mirrored(s));
    let thickest = |ok: &dyn Fn(&Shape) -> bool| {
        bars.iter()
            .copied()
            .filter(|s| ok(s))
            // Of a diamond's two lower arms, the one in front.
            .filter(|s| !two || s.ends[0][0] + s.ends[1][0] > 2.0 * l.head[0])
            .max_by(|a, b| a.thick.total_cmp(&b.thick))
    };
    let mid = z.0 + tall * 0.5;
    let Some(lower) = thickest(&|s| s.ends[0][1] < mid && s.ends[1][1] < z.0 + tall * 0.8) else {
        return false;
    };
    let Some(upper) = thickest(&|s| {
        s.ends[1][1] > z.0 + tall * 0.7
            && slope(s) != slope(lower)
            && s.ends[0][1] > lower.ends[0][1] + tall * 0.1
    }) else {
        return false;
    };
    // Where their middle lines meet.
    let [a, b] = lower.ends;
    let [c, d] = upper.ends;
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
    let cross = u[0] * v[1] - u[1] * v[0];
    if cross.abs() < 1e-6 {
        return false;
    }
    let t = ((c[0] - a[0]) * v[1] - (c[1] - a[1]) * v[0]) / cross;
    let meet = [a[0] + t * u[0], a[1] + t * u[1]];
    let near = tall * 0.15;
    if len(meet, b) > near || len(meet, c) > near {
        return false;
    }
    let middle = (y.0 + y.1) / 2.0;
    let pin = |p: Side, by: f64, wide: f64| {
        shapes
            .iter()
            .filter(|s| ((s.y.0 + s.y.1) / 2.0 - middle).abs() < 0.03 && s.y.1 - s.y.0 > wide)
            .filter_map(Shape::round)
            .filter(|c| len(*c, p) < by)
            .min_by(|a, b| len(*a, p).total_cmp(&len(*b, p)))
    };
    let inside = |p: Side, to: Side, by: f64| {
        let l = len(p, to).max(1e-6);
        [
            p[0] + (to[0] - p[0]) / l * by,
            p[1] + (to[1] - p[1]) / l * by,
        ]
    };
    let hinge = inside(a, b, lower.thick / 2.0);
    l.kind = if two { Kind::Diamond } else { Kind::OneArm };
    l.hinge = pin(hinge, 0.12, 0.05).unwrap_or(hinge);
    l.elbow = pin(meet, 0.12, 0.05).unwrap_or(meet);
    // The head turns on a tube across the top of the arm.
    let top = inside(d, c, upper.thick / 2.0);
    let tube = shapes
        .iter()
        .filter(|s| {
            s.y.1 - s.y.0 > (y.1 - y.0) * 0.2
                && s.hi[1] > l.contact - 0.3
                && s.hi[1] < l.contact - 0.02
        })
        .filter_map(Shape::round)
        .filter(|c| len(*c, top) < 0.6)
        .min_by(|a, b| len(*a, top).total_cmp(&len(*b, top)));
    if let Some(p) = tube {
        l.head = p;
    } else if top[1] > l.head[1] - 0.1 && top[1] < l.contact {
        l.head = top;
    }
    if two {
        return true;
    }
    // What runs beside an arm, with ends of its own.
    let rod = |arm: &Shape| {
        bars.iter()
            .copied()
            .filter(|s| {
                slope(s) == slope(arm)
                    && s.thick < arm.thick * 0.8
                    && s.long() > arm.long() * 0.6
                    && !s.is_between(arm.ends[0], arm.ends[1], 0.08)
                    && s.ends[0][1] > arm.ends[0][1] - 0.4
                    && s.ends[1][1] < arm.ends[1][1] + 0.4
                    && off(s.ends[0], arm.ends[0], arm.ends[1]) < 0.5
                    && off(s.ends[1], arm.ends[0], arm.ends[1]) < 0.5
            })
            .max_by(|a, b| a.long().total_cmp(&b.long()))
            .map(|s| s.ends)
    };
    l.rods = [rod(lower), rod(upper)];
    true
}

/// Points along an edge, each with the length it stands for.
fn along_edge(a: [f64; 3], b: [f64; 3]) -> impl Iterator<Item = ([f64; 3], f64)> {
    let l = (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>().sqrt();
    let n = ((l / 0.05).ceil() as usize).clamp(1, 60);
    (0..n).map(move |i| {
        let t = (i as f64 + 0.5) / n as f64;
        ([0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t), l / n as f64)
    })
}

/// Find the joints of a pantograph from its triangles.
pub fn guess(triangles: &[[[f64; 3]; 3]]) -> Option<Linkage> {
    let mut pts: Vec<([f64; 3], f64)> = triangles
        .iter()
        .flat_map(|t| (0..3).flat_map(move |i| along_edge(t[i], t[(i + 1) % 3])))
        .collect();
    if pts.len() < 12 {
        return None;
    }
    let stride = pts.len().div_ceil(900);
    let corners = || triangles.iter().flatten();
    let range = |k: usize| {
        corners().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[k]), hi.max(p[k]))
        })
    };
    let ((y0, y1), (z0, z1)) = (range(1), range(2));
    if z1 - z0 < 0.05 {
        return None;
    }
    // The wire runs along the middle; the horns at the sides may be higher or lower.
    let mid = (y0 + y1) / 2.0;
    let half = ((y1 - y0) * 0.2).clamp(0.05, 0.3);
    let contact = pts
        .iter()
        .filter(|(p, _)| (p[1] - mid).abs() < half)
        .map(|(p, _)| p[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let contact = if contact > z0 + (z1 - z0) * 0.6 {
        contact
    } else {
        z1
    };
    // The head: from the top down, as long as it is about as wide as the whole.
    let deep = ((contact - z0) * 0.3).min(0.35);
    let mut under = contact - 0.05f64.min(deep);
    while under > contact - deep {
        let (a, b) = pts
            .iter()
            .filter(|(p, _)| p[2] < under && p[2] > under - 0.04)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (p, _)| {
                (a.min(p[1]), b.max(p[1]))
            });
        if b - a < (y1 - y0) * 0.65 {
            break;
        }
        under -= 0.02;
    }
    let (sum, n) = pts
        .iter()
        .filter(|(p, _)| p[2] > under - 0.02 && (p[1] - mid).abs() < (y1 - y0) * 0.6)
        .fold((0.0, 0.0), |(s, n), (p, w)| (s + p[0] * w, n + w));
    let head = [if n > 0.0 { sum / n } else { 0.0 }, under];
    let cm = |v: f64| (v * 1000.0).round() / 1000.0;
    let rounded = |l: Linkage| Linkage {
        hinge: l.hinge.map(cm),
        elbow: l.elbow.map(cm),
        head: l.head.map(cm),
        contact: cm(l.contact),
        ..l
    };
    let mut l = Linkage {
        kind: Kind::OneArm,
        hinge: head,
        elbow: head,
        head,
        contact,
        rods: [None; 2],
    };
    if from_bars(&mut l, triangles, (y0, y1), (z0, contact)) {
        return Some(rounded(l));
    }
    pts.retain(|(p, _)| p[2] <= under);
    let pts: Vec<(Side, f64)> = pts
        .iter()
        .step_by(stride)
        .map(|(p, w)| ([p[0], p[2]], *w))
        .collect();
    let all: f64 = pts.iter().map(|p| p.1).sum();
    if all <= 0.0 {
        return None;
    }

    let tall = under - z0;
    // Hinge and elbow that the arms' surface lies closest to.
    let fit = |pts: &[(Side, f64)], folded: bool| -> ([f64; 4], f64) {
        let cost = |v: &[f64; 4]| -> f64 {
            let (h, e) = ([v[0], v[1]], [v[2], v[3]]);
            let out = |ok: bool| if ok { 0.0 } else { 1.0 };
            let bad = out(h[1] >= z0 && h[1] <= z0 + tall * 0.6)
                + out(e[1] > h[1] - 0.05 && e[1] < under + 0.05)
                + out(!folded || (h[0] >= head[0] && e[0] > head[0] + 0.05))
                + out(len(h, e) > tall * 0.15 && len(e, head) > tall * 0.15);
            let s: f64 = pts
                .iter()
                .map(|(p, w)| {
                    // Being part of the base costs something too, or everything would be.
                    let base = if p[1] <= h[1] {
                        0.35 * (p[1] - z0)
                    } else {
                        p[1] - h[1] + 0.35 * tall
                    };
                    w * off(*p, h, e).min(off(*p, e, head)).min(base).min(0.3)
                })
                .sum();
            s / all + bad
        };
        let mut starts: Vec<([f64; 4], f64)> = Vec::new();
        for hx in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            for hz in [0.1, 0.3] {
                for ex in [-1.3, -0.9, -0.5, 0.5, 0.9, 1.3] {
                    for ez in [0.25, 0.45, 0.65] {
                        let v = [
                            head[0] + hx * tall * 0.7,
                            z0 + hz * tall,
                            head[0] + ex * tall * 0.8,
                            z0 + ez * tall,
                        ];
                        starts.push((v, cost(&v)));
                    }
                }
            }
        }
        starts.sort_by(|a, b| a.1.total_cmp(&b.1));
        starts.truncate(6);
        starts
            .into_iter()
            .map(|(mut v, mut c)| {
                let mut step = 0.2;
                while step > 0.004 {
                    let mut better = false;
                    for k in 0..4 {
                        for way in [step, -step] {
                            let mut t = v;
                            t[k] += way;
                            let tc = cost(&t);
                            if tc < c - 1e-9 {
                                (v, c, better) = (t, tc, true);
                            }
                        }
                    }
                    if !better {
                        step /= 2.0;
                    }
                }
                (v, c)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or(([0.0; 4], f64::INFINITY))
    };
    let (one, one_cost) = fit(&pts, false);
    let folded: Vec<(Side, f64)> = pts
        .iter()
        .map(|(p, w)| ([head[0] + (p[0] - head[0]).abs(), p[1]], *w))
        .collect();
    let (two, two_cost) = fit(&folded, true);
    // One arm folded over still fits a diamond, so that has to fit much better.
    let (kind, v) = if two_cost < one_cost * 0.6 {
        (Kind::Diamond, two)
    } else {
        (Kind::OneArm, one)
    };
    Some(rounded(Linkage {
        kind,
        hinge: [v[0], v[1]],
        elbow: [v[2], v[3]],
        ..l
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Linkage = Linkage {
        kind: Kind::OneArm,
        hinge: [0.0, 4.0],
        elbow: [1.2, 4.7],
        head: [0.1, 5.7],
        contact: 5.8,
        rods: [None; 2],
    };

    fn at(m: &[f64; 16], p: Side) -> Side {
        [
            m[0] * p[0] + m[8] * p[1] + m[12],
            m[2] * p[0] + m[10] * p[1] + m[14],
        ]
    }

    #[test]
    fn the_arms_stay_joined_at_every_height() {
        for l in [
            ONE,
            Linkage {
                kind: Kind::Diamond,
                hinge: [0.4, 4.0],
                ..ONE
            },
        ] {
            let (lo, hi) = l.reach().unwrap();
            assert!(lo < 4.6 || l.kind == Kind::Diamond, "{lo}");
            assert!(hi > 5.9, "{hi}");
            for i in 0..=20 {
                let z = lo + (hi - lo) * f64::from(i) / 20.0;
                let p: std::collections::BTreeMap<_, _> = l.pose(z).unwrap().into_iter().collect();
                let same = |a: Side, b: Side| assert!(len(a, b) < 1e-9, "{a:?} {b:?} at {z}");
                same(at(&p[&Bone::Lower], l.hinge), l.hinge);
                same(at(&p[&Bone::Lower], l.elbow), at(&p[&Bone::Upper], l.elbow));
                same(at(&p[&Bone::Upper], l.head), at(&p[&Bone::Head], l.head));
                let top = at(&p[&Bone::Head], [0.1, 5.8]);
                assert!((top[1] - z).abs() < 1e-9 && (top[0] - 0.1).abs() < 0.3);
                if l.kind == Kind::Diamond {
                    let e = l.mirror(l.elbow);
                    same(at(&p[&Bone::Lower2], e), at(&p[&Bone::Upper2], e));
                    same(at(&p[&Bone::Upper2], l.head), at(&p[&Bone::Head], l.head));
                }
            }
        }
    }

    #[test]
    fn nothing_moves_at_the_height_it_was_modelled() {
        for (_, m) in ONE.pose(ONE.contact).unwrap() {
            assert!(m.iter().zip(&IDENTITY).all(|(a, b)| (a - b).abs() < 1e-9));
        }
    }

    #[test]
    fn it_does_not_reach_past_its_arms() {
        assert!(ONE.pose(7.5).is_none());
        let (_, hi) = ONE.reach().unwrap();
        assert!(ONE.pose(hi).is_some());
    }
}
