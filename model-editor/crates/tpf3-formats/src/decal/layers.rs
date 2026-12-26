//! The face of a raised plate as one net of triangles.
//!
//! The plate's outline and those of its raised parts go into the same net, so what
//! stands out is cut out of the face around it and both share their corners. The
//! faces are then evened out with a few corners of their own, which keeps triangles
//! from getting long and thin. The outlines get no more corners from that: one there
//! costs twice as many triangles, as the walls have to follow.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};

use spade::handles::FixedVertexHandle;
use spade::{
    AngleLimit, ConstrainedDelaunayTriangulation, Point2, RefinementParameters, Triangulation,
};

type Net = ConstrainedDelaunayTriangulation<Point2<f64>>;
pub(super) type D2 = [f64; 2];

/// What a face without long and thin triangles is worth.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Effort {
    /// No corner sharper than this (degrees), where the outline allows.
    sharpest: f64,
    /// Sides are at most this part of the plate's length. Every step in a side also
    /// costs two triangles in its wall, so not many.
    steps: f64,
    /// How much longer a side may be on a bend than it takes to follow it well.
    reach: f64,
}

impl Effort {
    pub const FAR: Effort = Effort {
        sharpest: 5.0,
        steps: 1.0,
        reach: 1.0,
    };

    /// Close up, for a fidelity from 0 to 1.
    pub fn at(fidelity: f32) -> Effort {
        let f = fidelity.clamp(0.0, 1.0) as f64;
        Effort {
            sharpest: 8.0 * f,
            steps: (2.0 + 4.0 * f).round(),
            reach: 2.0 - f,
        }
    }
}

/// What a triangle belongs to.
pub(super) const NOTHING: u8 = 0;
pub(super) const PLATE: u8 = 1;
pub(super) const RAISED: u8 = 2;

pub(super) struct Layers {
    pub points: Vec<D2>,
    /// Corners, anticlockwise, and what the triangle belongs to: never [`NOTHING`].
    pub triangles: Vec<([usize; 3], u8)>,
}

/// A side between two kinds: the first on its left, the second on its right.
type Border = (usize, usize, [u8; 2]);

/// Cut up the inside of the closed lines `base` and `raised`. Details smaller
/// than `fine` don't get more corners. `span` is how long a side may be.
pub(super) fn cut(
    base: &[Vec<D2>],
    raised: &[Vec<D2>],
    fine: f64,
    span: Option<f64>,
    effort: Effort,
) -> Option<Layers> {
    let span = span.map(|s| s * effort.reach);
    let mut points = Vec::new();
    let mut sides = Vec::new();
    for ring in base.iter().chain(raised) {
        let start = points.len();
        points.extend(ring.iter().map(|p| Point2::new(p[0], p[1])));
        sides.extend((0..ring.len()).map(|i| [start + i, start + (i + 1) % ring.len()]));
    }
    let mut net = Net::new();
    let at: Vec<FixedVertexHandle> = points
        .iter()
        .map(|p| net.insert(*p).ok())
        .collect::<Option<_>>()?;
    for [a, b] in sides {
        // Where two lines cross they get a corner.
        if at[a] != at[b] {
            net.add_constraint_and_split(at[a], at[b], |p| p);
        }
    }

    // Everything up to the next line is of one kind.
    let mut kind: Vec<Option<u8>> = vec![None; net.num_all_faces()];
    for seed in net.fixed_inner_faces() {
        if kind[seed.index()].is_some() {
            continue;
        }
        let mut part = vec![seed];
        let mut todo = VecDeque::from([seed]);
        kind[seed.index()] = Some(NOTHING);
        while let Some(f) = todo.pop_front() {
            for e in net.face(f).adjacent_edges() {
                let Some(o) = e.rev().face().as_inner() else {
                    continue;
                };
                let o = o.fix();
                if !e.is_constraint_edge() && kind[o.index()].is_none() {
                    kind[o.index()] = Some(NOTHING);
                    part.push(o);
                    todo.push_back(o);
                }
            }
        }
        // Its biggest triangle can't be mistaken for one next to it.
        let area = |f: &_| net.face(*f).area();
        let big = part.iter().max_by(|a, b| area(a).total_cmp(&area(b)))?;
        let p = net.face(*big).center();
        let is = match (inside(raised, p), inside(base, p)) {
            (true, _) => RAISED,
            (_, true) => PLATE,
            _ => NOTHING,
        };
        part.iter().for_each(|f| kind[f.index()] = Some(is));
    }
    let mut points: Vec<D2> = net
        .vertices()
        .map(|v| [v.position().x, v.position().y])
        .collect();
    let of = |f: Option<usize>| f.and_then(|i| kind[i]).unwrap_or(NOTHING);
    let mut borders: Vec<Border> = net
        .undirected_edges()
        .filter_map(|e| {
            let e = e.as_directed();
            let [l, r] =
                [e.face(), e.rev().face()].map(|f| of(f.as_inner().map(|f| f.fix().index())));
            (l != r).then(|| (e.from().fix().index(), e.to().fix().index(), [l, r]))
        })
        .collect();
    // Long sides in even steps, so that both sides of a rim have their corners across
    // from each other, and short enough to follow a bend.
    let longest = {
        let range = |k: usize| {
            let v = points.iter().map(|p| p[k]);
            v.clone().fold(f64::MIN, f64::max) - v.fold(f64::MAX, f64::min)
        };
        let longest = range(0).max(range(1)) / effort.steps;
        span.map_or(longest, |s| longest.min(s))
    };
    for i in 0..borders.len() {
        let (a, b, kinds) = borders[i];
        let (p, q) = (points[a], points[b]);
        let n = ((q[0] - p[0]).hypot(q[1] - p[1]) / longest).ceil() as usize;
        let mut last = a;
        for k in 1..n {
            let t = k as f64 / n as f64;
            points.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            if k == 1 {
                borders[i].1 = points.len() - 1;
            } else {
                borders.push((last, points.len() - 1, kinds));
            }
            last = points.len() - 1;
        }
        if n > 1 {
            borders.push((last, b, kinds));
        }
    }
    let limits = Limits {
        sharpest: effort.sharpest,
        fine,
        span,
    };
    let mut triangles = Vec::new();
    for kind in [PLATE, RAISED] {
        even_out(&mut points, &borders, kind, &limits, &mut triangles)?;
    }
    Some(Layers { points, triangles })
}

struct Limits {
    sharpest: f64,
    fine: f64,
    span: Option<f64>,
}

/// Triangles for everything of one kind, with corners added inside it until none is
/// too sharp, as far as its borders allow.
fn even_out(
    points: &mut Vec<D2>,
    borders: &[Border],
    kind: u8,
    limits: &Limits,
    triangles: &mut Vec<([usize; 3], u8)>,
) -> Option<()> {
    let mut net = Net::new();
    let mut handles: HashMap<usize, FixedVertexHandle> = HashMap::new();
    // The points of the net, in the order it has them.
    let mut names: Vec<usize> = Vec::new();
    let own: Vec<[usize; 2]> = (borders.iter())
        .filter(|b| b.2.contains(&kind))
        .map(|b| [b.0, b.1])
        .collect();
    if own.is_empty() {
        return Some(());
    }
    for side in &own {
        for v in *side {
            if let Entry::Vacant(e) = handles.entry(v) {
                let h = net.insert(Point2::new(points[v][0], points[v][1])).ok()?;
                e.insert(h);
                if h.index() == names.len() {
                    names.push(v);
                }
            }
        }
    }
    for side in own {
        let [a, b] = side.map(|v| handles[&v]);
        if a != b {
            net.try_add_constraint(a, b);
        }
    }
    let mut more = net.num_vertices() * 2 + 200;
    let mut limit = RefinementParameters::new()
        .exclude_outer_faces(true)
        .keep_constraint_edges()
        .with_angle_limit(AngleLimit::from_deg(limits.sharpest))
        .with_min_required_area(limits.fine * limits.fine);
    if let Some(s) = limits.span {
        // As big as a triangle with sides that long gets.
        limit = limit.with_max_allowed_area((s * s * 0.45).max(limits.fine.powi(2) * 2.0));
        more += 2000;
    }
    let outer = net
        .refine(limit.with_max_additional_vertices(more))
        .excluded_faces;
    let outer: HashSet<_> = outer.into_iter().collect();
    for v in net.vertices().skip(names.len()) {
        names.push(points.len());
        points.push([v.position().x, v.position().y]);
    }
    for f in net.inner_faces().filter(|f| !outer.contains(&f.fix())) {
        triangles.push((f.vertices().map(|v| names[v.fix().index()]), kind));
    }
    Some(())
}

fn inside(rings: &[Vec<D2>], p: Point2<f64>) -> bool {
    let mut odd = false;
    for ring in rings {
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            odd ^= (a[1] > p.y) != (b[1] > p.y)
                && p.x < (b[0] - a[0]) * (p.y - a[1]) / (b[1] - a[1]) + a[0];
        }
    }
    odd
}
