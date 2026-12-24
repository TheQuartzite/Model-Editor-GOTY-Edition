//! From an imported mesh to a TPF3 one, and the small matrix work around it.

use std::collections::HashMap;

use super::read::{Mesh, M4};
use crate::msh::{RawAttr, RawMesh, RawSubMesh};

/// Three rows of three.
pub type M3 = [[f64; 3]; 3];
pub const ONE: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn mul3(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

pub fn apply3(m: &M3, v: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

pub fn det(m: &M3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

pub fn inverse3(m: &M3) -> Option<M3> {
    let d = det(m);
    if d.abs() < 1e-15 {
        return None;
    }
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let (a, b) = ((c + 1) % 3, (c + 2) % 3);
            let (e, f) = ((r + 1) % 3, (r + 2) % 3);
            (m[a][e] * m[b][f] - m[a][f] * m[b][e]) / d
        })
    }))
}

/// The turning and scaling part of a placement.
pub fn linear(m: &M4) -> M3 {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r]))
}

pub fn placement(l: &M3, t: [f64; 3]) -> M4 {
    let mut m = crate::mdl::IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            m[c * 4 + r] = l[r][c];
        }
        m[12 + r] = t[r];
    }
    m
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(v, v).sqrt();
    (l > 1e-12).then(|| v.map(|x| x / l))
}

/// Split `m` into a pure turn and what is left (scale, mirroring, shear), so that
/// `m = turn × rest`. The rest goes into the mesh, which leaves the node clean:
/// the TPF3 docs say nothing about mirrored nodes.
pub fn turn_and_rest(m: &M3) -> (M3, M3) {
    let col = |c: usize| [m[0][c], m[1][c], m[2][c]];
    let x = unit(col(0));
    let y = x.and_then(|x| {
        let c = col(1);
        let d = dot(x, c);
        unit([0, 1, 2].map(|k| c[k] - d * x[k]))
    });
    let (Some(x), Some(y)) = (x, y) else {
        return (ONE, *m);
    };
    let mut axes = [x, y, cross(x, y)];
    if det(m) < 0.0 {
        // Mirrored: some axis has to turn round. The one that leaves the node
        // turned the least is the one the author flipped.
        axes[2] = axes[2].map(|v| -v);
        let trace: f64 = (0..3).map(|k| axes[k][k]).sum();
        let flip = (0..3)
            .max_by(|&a, &b| {
                let t = |k: usize| trace - 2.0 * axes[k][k];
                t(a).total_cmp(&t(b))
            })
            .unwrap_or(2);
        axes[flip] = axes[flip].map(|v| -v);
    }
    let turn: M3 = std::array::from_fn(|r| std::array::from_fn(|c| axes[c][r]));
    let back: M3 = axes;
    let rest = mul3(&back, m);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-5;
    if (0..3).all(|r| (0..3).all(|c| near(rest[r][c], ONE[r][c]))) {
        return (*m, ONE);
    }
    (turn, rest)
}

/// Gathers the items of an attribute, each kept once.
struct Items {
    attr: RawAttr,
    seen: HashMap<Vec<u32>, u32>,
}

impl Items {
    fn new(name: &str, n: usize) -> Self {
        Items {
            attr: RawAttr::new(name, n),
            seen: HashMap::new(),
        }
    }

    fn add(&mut self, v: &[f64]) -> u32 {
        let v: Vec<f32> = v.iter().map(|x| *x as f32 + 0.0).collect();
        let key = v.iter().map(|x| x.to_bits()).collect();
        let attr = &mut self.attr;
        *self.seen.entry(key).or_insert_with(|| attr.push(&v))
    }
}

/// The mesh as the game reads it, with `by` applied to its shape.
pub fn to_msh(m: &Mesh, by: &M3) -> RawMesh {
    let back = inverse3(by).unwrap_or(ONE);
    let mirrored = det(by) < 0.0;
    let pos: Vec<[f64; 3]> = m.positions.iter().map(|p| apply3(by, *p)).collect();
    // Normals go by the transposed inverse, to stay square on the surface.
    let turned = |n: &[f64; 3]| {
        unit([0, 1, 2].map(|c| (0..3).map(|r| back[r][c] * n[r]).sum())).unwrap_or([0.0, 0.0, 1.0])
    };
    let nrm: Vec<[f64; 3]> = m.normals.iter().map(turned).collect();
    let uv = |i: u32| m.uvs.get(i as usize).copied().unwrap_or_default();
    let tangents = tangents(m, &pos, &nrm, mirrored);

    let mut items = vec![
        Items::new("position", 3),
        Items::new("uv0", 2),
        Items::new("normal", 3),
        Items::new("tangent", 4),
    ];
    if !m.uvs1.is_empty() {
        items.push(Items::new("uv1", 2));
    }
    let mut submeshes = Vec::new();
    let mut at = 0;
    for part in &m.parts {
        let mut lists = vec![Vec::with_capacity(part.corners.len()); items.len()];
        for tri in 0..part.corners.len() / 3 {
            // A mirrored triangle faces the other way unless its corners swap.
            for k in if mirrored { [0, 2, 1] } else { [0, 1, 2] } {
                let c = part.corners[tri * 3 + k];
                let t = tangents[at + tri * 3 + k];
                lists[0].push(items[0].add(&pos[c[0] as usize]));
                lists[1].push(items[1].add(&uv(c[2])));
                lists[2].push(items[2].add(&nrm[c[1] as usize]));
                lists[3].push(items[3].add(&t));
                if let Some(i) = items.get_mut(4) {
                    lists[4].push(i.add(&m.uvs1[c[3] as usize]));
                }
            }
        }
        at += part.corners.len();
        submeshes.push(RawSubMesh {
            indices: items
                .iter()
                .map(|i| i.attr.name.clone())
                .zip(lists)
                .collect(),
            extra: Vec::new(),
        });
    }
    RawMesh {
        attrs: items.into_iter().map(|i| i.attr).collect(),
        submeshes,
        extra: Vec::new(),
    }
}

/// A tangent for each corner: along +u on the surface, with which side +v is on
/// as the fourth number. Corners that share a place, a normal and a UV share it.
fn tangents(m: &Mesh, pos: &[[f64; 3]], nrm: &[[f64; 3]], mirrored: bool) -> Vec<[f64; 4]> {
    let corners: Vec<[u32; 4]> = m.parts.iter().flat_map(|p| p.corners.clone()).collect();
    let uv = |i: u32| m.uvs.get(i as usize).copied().unwrap_or_default();
    let mut sums: HashMap<([u32; 3], bool), [f64; 3]> = HashMap::new();
    let mut sides = Vec::with_capacity(corners.len() / 3);
    for tri in corners.as_chunks::<3>().0 {
        let p = tri.map(|c| pos[c[0] as usize]);
        let w = tri.map(|c| uv(c[2]));
        let sub = |a: [f64; 3], b: [f64; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
        let (e1, e2) = (sub(p[1], p[0]), sub(p[2], p[0]));
        let (u1, v1) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
        let (u2, v2) = (w[2][0] - w[0][0], w[2][1] - w[0][1]);
        let area = u1 * v2 - u2 * v1;
        // Which side +v is on: the turn of the UVs against the turn of the triangle.
        let side = (area > 0.0) != mirrored;
        sides.push(side);
        if area.abs() < 1e-14 {
            continue;
        }
        let t = [0, 1, 2].map(|k| (e1[k] * v2 - e2[k] * v1) / area);
        let Some(t) = unit(t) else { continue };
        for k in 0..3 {
            let a = unit(sub(p[(k + 1) % 3], p[k]));
            let b = unit(sub(p[(k + 2) % 3], p[k]));
            let (Some(a), Some(b)) = (a, b) else { continue };
            let angle = dot(a, b).clamp(-1.0, 1.0).acos();
            let c = tri[k];
            let s = sums.entry(([c[0], c[1], c[2]], side)).or_default();
            for i in 0..3 {
                s[i] += t[i] * angle;
            }
        }
    }
    corners
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let side = sides[i / 3];
            let n = nrm[c[1] as usize];
            let t = sums
                .get(&([c[0], c[1], c[2]], side))
                .and_then(|t| {
                    let d = dot(*t, n);
                    unit([0, 1, 2].map(|k| t[k] - n[k] * d))
                })
                // Without UVs any direction on the surface will do.
                .or_else(|| unit(cross([0.0, 0.0, 1.0], n)))
                .unwrap_or([1.0, 0.0, 0.0]);
            [t[0], t[1], t[2], if side { 1.0 } else { -1.0 }]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fbx::read::Part;

    fn close(a: &M3, b: &M3) -> bool {
        (0..9).all(|i| (a[i / 3][i % 3] - b[i / 3][i % 3]).abs() < 1e-9)
    }

    #[test]
    fn scale_and_mirroring_go_into_the_mesh() {
        for m in [
            [[2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 1.0]],
            [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]],
            [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ] {
            let (turn, rest) = turn_and_rest(&m);
            assert!(close(&turn, &ONE), "{turn:?}");
            assert!(close(&rest, &m), "{rest:?}");
        }
        // A sheared, turned and mirrored one still comes out exactly.
        let m = [[0.3, -1.2, 0.4], [1.0, 0.2, 0.9], [-0.5, 0.1, 2.0]];
        let m = if det(&m) > 0.0 {
            m.map(|r| [-r[0], r[1], r[2]])
        } else {
            m
        };
        let (turn, rest) = turn_and_rest(&m);
        assert!((det(&turn) - 1.0).abs() < 1e-9);
        assert!(close(&mul3(&turn, &rest), &m));
        assert!(close(&mul3(&inverse3(&m).unwrap(), &m), &ONE));
    }

    /// A square facing up with the image's top at +y, so v (which runs down the
    /// image) grows towards -y.
    fn square() -> Mesh {
        let c = |i: u32| [i, 0, i, 0];
        Mesh {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
            normals: vec![[0., 0., 1.]],
            uvs: vec![[0., 1.], [1., 1.], [1., 0.], [0., 0.]],
            parts: vec![Part {
                slot: 0,
                corners: [0, 1, 2, 0, 2, 3].map(c).to_vec(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn tangents_follow_the_image() {
        let m = to_msh(&square(), &ONE);
        m.check().unwrap();
        let t = m.attr("tangent").unwrap();
        // The same as the decals have, which are known to work in the game.
        assert_eq!(t.data, [1.0, 0.0, 0.0, -1.0]);
        assert_eq!(m.attr("position").unwrap().len(), 4);
    }

    #[test]
    fn a_mirrored_mesh_still_faces_outwards() {
        let by = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let m = to_msh(&square(), &by);
        let p = m.attr("position").unwrap();
        let ix = m.submeshes[0].get("position").unwrap();
        let at = |i: usize| p.get(ix[i] as usize).unwrap();
        let (a, b, c) = (at(0), at(1), at(2));
        let z = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!(z > 0.0, "the triangle's front is up, like its normal");
        assert_eq!(m.attr("normal").unwrap().data, [0.0, 0.0, 1.0]);
        // The image now runs towards -x, so v is on the other side.
        assert_eq!(m.attr("tangent").unwrap().data, [-1.0, 0.0, 0.0, 1.0]);
    }
}
