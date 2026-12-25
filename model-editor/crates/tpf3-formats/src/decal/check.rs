//! Measuring meshes, for the tests: loose corners, thin triangles and gaps.

use std::collections::HashMap;

use super::geom::{cross, dot, scale, sub, Piece, V3};

#[derive(Debug)]
pub struct Report {
    pub triangles: usize,
    /// Corners that lie on the side of a triangle that doesn't have a corner there.
    /// A modelling program shows such a triangle as a face with four or more sides.
    pub loose: usize,
    /// Sides that only one triangle has.
    pub open: usize,
    /// Sides that more than two triangles have.
    pub crowded: usize,
    /// Triangles whose smallest angle is less than 5 and 15 degrees.
    pub thin: usize,
    pub narrow: usize,
}

fn key(v: V3) -> [i64; 3] {
    v.map(|c| (c as f64 * 5e4).round() as i64)
}

pub fn report(p: &Piece) -> Report {
    let tris = p.positions.as_chunks::<3>().0;
    let mut points: HashMap<[i64; 3], V3> = HashMap::new();
    let mut edges: HashMap<[[i64; 3]; 2], usize> = HashMap::new();
    let (mut thin, mut narrow) = (0, 0);
    for t in tris {
        let mut least = 180.0f32;
        for k in 0..3 {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            points.insert(key(a), a);
            let mut e = [key(a), key(b)];
            e.sort_unstable();
            *edges.entry(e).or_default() += 1;
            let (u, v) = (sub(b, a), sub(c, a));
            let n = cross(u, v);
            least = least.min(dot(n, n).sqrt().atan2(dot(u, v)).to_degrees());
        }
        thin += (least < 5.0) as usize;
        narrow += (least < 15.0) as usize;
    }
    let mut loose = 0;
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let d = sub(b, a);
            let len2 = dot(d, d);
            loose += points
                .values()
                .filter(|p| {
                    let r = sub(**p, a);
                    let s = dot(r, d) / len2;
                    let off = sub(r, scale(d, s));
                    let end = 3e-5 / len2.sqrt();
                    s > end && s < 1.0 - end && dot(off, off) < 1e-10
                })
                .count();
        }
    }
    Report {
        triangles: tris.len(),
        loose,
        open: edges.values().filter(|n| **n == 1).count(),
        crowded: edges.values().filter(|n| **n > 2).count(),
        thin,
        narrow,
    }
}
