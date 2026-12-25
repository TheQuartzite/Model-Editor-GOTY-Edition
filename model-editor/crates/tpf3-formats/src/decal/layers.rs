//! The face of a raised plate as one net of triangles.
//!
//! The plate's outline and those of its raised parts go into the same net, so what
//! stands out is cut out of the face around it and both share their corners. The
//! faces are then evened out with corners of their own, which keeps triangles from
//! getting long and thin.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};

use spade::handles::FixedVertexHandle;
use spade::{
    AngleLimit, ConstrainedDelaunayTriangulation, Point2, RefinementParameters, Triangulation,
};

type Net = ConstrainedDelaunayTriangulation<Point2<f64>>;
pub(super) type D2 = [f64; 2];

/// No corner sharper than this (degrees), where the outline allows: close up, and
/// from further away.
const SHARPEST: [f64; 2] = [15.0, 5.0];
/// Sides are at most this part of the plate's length.
const STEPS: f64 = 10.0;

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
/// Seen from `far` away it gets by with fewer triangles.
pub(super) fn cut(
    base: &[Vec<D2>],
    raised: &[Vec<D2>],
    fine: f64,
    span: Option<f64>,
    far: bool,
) -> Option<Layers> {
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
    // from each other.
    let longest = {
        let range = |k: usize| {
            let v = points.iter().map(|p| p[k]);
            v.clone().fold(f64::MIN, f64::max) - v.fold(f64::MAX, f64::min)
        };
        range(0).max(range(1)) / if far { 1.0 } else { STEPS }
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
        sharpest: SHARPEST[far as usize],
        fine,
        span,
    };
    let mut triangles = Vec::new();
    // What the face around the raised parts splits, they have to follow. The other way
    // round, a narrow rim would cut up everything.
    even_out(
        &mut points,
        &mut borders,
        PLATE,
        &limits,
        false,
        &mut triangles,
    )?;
    if !raised.is_empty() {
        even_out(
            &mut points,
            &mut borders,
            RAISED,
            &limits,
            true,
            &mut triangles,
        )?;
    }
    Some(Layers { points, triangles })
}

struct Limits {
    sharpest: f64,
    fine: f64,
    span: Option<f64>,
}

/// Triangles for everything of one kind, with corners added until none is too sharp:
/// inside it, and on its borders unless they're to `stay`.
fn even_out(
    points: &mut Vec<D2>,
    borders: &mut Vec<Border>,
    kind: u8,
    limits: &Limits,
    stay: bool,
    triangles: &mut Vec<([usize; 3], u8)>,
) -> Option<()> {
    let mut net = Net::new();
    let mut handles: HashMap<usize, FixedVertexHandle> = HashMap::new();
    // The points of the net, in the order it has them.
    let mut names: Vec<usize> = Vec::new();
    let own: Vec<usize> = (0..borders.len())
        .filter(|i| borders[*i].2.contains(&kind))
        .collect();
    for i in &own {
        for v in [borders[*i].0, borders[*i].1] {
            if let Entry::Vacant(e) = handles.entry(v) {
                let h = net.insert(Point2::new(points[v][0], points[v][1])).ok()?;
                e.insert(h);
                if h.index() == names.len() {
                    names.push(v);
                }
            }
        }
    }
    for i in &own {
        let [a, b] = [borders[*i].0, borders[*i].1].map(|v| handles[&v]);
        if a != b {
            net.try_add_constraint(a, b);
        }
    }
    let mut more = net.num_vertices() * 2 + 200;
    let mut limit = RefinementParameters::new()
        .exclude_outer_faces(true)
        .with_angle_limit(AngleLimit::from_deg(limits.sharpest))
        .with_min_required_area(limits.fine * limits.fine);
    if let Some(s) = limits.span {
        // As big as a triangle with sides that long gets.
        limit = limit.with_max_allowed_area((s * s * 0.45).max(limits.fine.powi(2) * 2.0));
        more += 2000;
    }
    if stay {
        limit = limit.keep_constraint_edges();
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
    if !stay {
        for i in own {
            let (a, b, kinds) = borders[i];
            let mut last = a;
            let mut at = handles[&a];
            let end = handles[&b];
            // Follow the pieces it's in now.
            while at != end {
                let from = net.vertex(at);
                let (p, q) = (from.position(), net.vertex(end).position());
                let to = [q.x - p.x, q.y - p.y];
                let next = from
                    .out_edges()
                    .filter(|e| e.is_constraint_edge())
                    .map(|e| {
                        let o = e.to().position();
                        let d = [o.x - p.x, o.y - p.y];
                        let straight = (d[0] * to[0] + d[1] * to[1]) / d[0].hypot(d[1]);
                        (straight / to[0].hypot(to[1]), e.to().fix())
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .filter(|n| n.0 > 0.999)?
                    .1;
                let name = names[next.index()];
                if at == handles[&a] {
                    borders[i].1 = name;
                } else {
                    borders.push((last, name, kinds));
                }
                (last, at) = (name, next);
            }
        }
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
