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
}

impl Bone {
    pub const MOVING: [Bone; 5] = [
        Bone::Lower,
        Bone::Upper,
        Bone::Head,
        Bone::Lower2,
        Bone::Upper2,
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
    fn arms(&self) -> (f64, f64) {
        (len(self.hinge, self.elbow), len(self.elbow, self.head))
    }

    fn mirror(&self, p: Side) -> Side {
        [2.0 * self.head[0] - p[0], p[1]]
    }

    /// Elbow and head joint with the head's top at `z`, or `None` if the arms don't
    /// reach that way.
    fn solve(&self, z: f64) -> Option<(Side, Side)> {
        let h = self.hinge;
        let top = [self.head[0], self.head[1] + z - self.contact];
        let (a, b) = self.arms();
        if a < 1e-3 || b < 1e-3 {
            return None;
        }
        // The elbow stays on the side of the line from hinge to head it is on now.
        let was = (self.head[0] - h[0]) * (self.elbow[1] - h[1])
            - (self.head[1] - h[1]) * (self.elbow[0] - h[0]);
        let d = len(h, top);
        let straight_up = (d > 1e-6 && d <= a + b && d >= (a - b).abs()).then(|| {
            let u = [(top[0] - h[0]) / d, (top[1] - h[1]) / d];
            let along = (a * a - b * b + d * d) / (2.0 * d);
            let up = (a * a - along * along).max(0.0).sqrt() * was.signum();
            [
                h[0] + along * u[0] - up * u[1],
                h[1] + along * u[1] + up * u[0],
            ]
        });
        let lowest = self.elbow[1].min(h[1] + 0.02);
        if let Some(e) = straight_up.filter(|e| e[1] >= lowest) {
            return Some((e, top));
        }
        // Lying flat, the lower arm can go no further. The upper one still can, and
        // takes the head a little way along the roof.
        if self.kind == Kind::Diamond || d > a + b || top[1] < lowest {
            return None;
        }
        let way = (self.elbow[0] - h[0]).signum();
        let e = [
            h[0] + way * (a * a - (lowest - h[1]).powi(2)).max(0.0).sqrt(),
            lowest,
        ];
        let along = (b * b - (top[1] - lowest).powi(2)).max(0.0).sqrt();
        let x = e[0] + (self.head[0] - self.elbow[0]).signum() * along;
        ((x - top[0]).abs() < 0.6).then_some((e, [x, top[1]]))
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
    /// is in: a piece that is mostly on one part goes with it whole, and only what
    /// is one piece from base to head is split up.
    pub fn sort(&self, triangles: &[[[f64; 3]; 3]], pieces: &[u32]) -> Vec<Bone> {
        use std::collections::{BTreeMap, HashMap};
        let mut votes: HashMap<u32, BTreeMap<Bone, f64>> = HashMap::new();
        let mut own = Vec::with_capacity(triangles.len());
        for (t, piece) in triangles.iter().zip(pieces) {
            let mid = [0, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
            own.push(self.nearest(mid).0);
            // Long triangles say more than the small ones round a bolt.
            for i in 0..3 {
                for (p, w) in along_edge(t[i], t[(i + 1) % 3]) {
                    let bone = self.nearest([p[0], p[2]]).0;
                    *votes.entry(*piece).or_default().entry(bone).or_default() += w;
                }
            }
        }
        let whole: HashMap<u32, Bone> = votes
            .into_iter()
            .filter_map(|(piece, v)| {
                let all: f64 = v.values().sum();
                let (bone, most) = v.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
                (most >= all * 0.7).then_some((piece, bone))
            })
            .collect();
        own.into_iter()
            .zip(pieces)
            .map(|(b, p)| whole.get(p).copied().unwrap_or(b))
            .collect()
    }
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
        if b - a < (y1 - y0) * 0.5 {
            break;
        }
        under -= 0.02;
    }
    let (sum, n) = pts
        .iter()
        .filter(|(p, _)| p[2] > under - 0.02 && (p[1] - mid).abs() < (y1 - y0) * 0.6)
        .fold((0.0, 0.0), |(s, n), (p, w)| (s + p[0] * w, n + w));
    let head = [if n > 0.0 { sum / n } else { 0.0 }, under];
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
    let cm = |v: f64| (v * 1000.0).round() / 1000.0;
    Some(Linkage {
        kind,
        hinge: [cm(v[0]), cm(v[1])],
        elbow: [cm(v[2]), cm(v[3])],
        head: head.map(cm),
        contact: cm(contact),
    })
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
