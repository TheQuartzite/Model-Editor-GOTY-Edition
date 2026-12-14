//! Node animations: what a `.mdl` node's `animations` table says, `.ani` files,
//! and sampling a pose at a given time for the 3D preview.
//!
//! The three forms a node can use (times in milliseconds):
//!
//! ```lua
//! animations = {
//!   open_doors_left = { params = { id = "ani/open_doors_left/d1.ani" }, type = "FILE_REF" },
//!   open = { forward = true, type = "KEYFRAME", params = {
//!       origin = { 0, 0, 0 },
//!       keyframes = { { time = 0, rot = { 0, 0, 0 }, transl = { 0, 0, 0 } }, ... } } },
//!   wave = { type = "KEYFRAME_MATRIX", params = { keyframes = { { time = 0, transf = { ...16 } } } } },
//! }
//! ```
//!
//! An `.ani` file returns `{ times = { ... }, transfs = { { ...16 }, ... } }`.
//!
//! How the game combines an animation with the node's own `transf` isn't
//! documented. The preview applies the animation on top of it
//! (`node transf × animation`): the base game shares one `.ani` (brake lights,
//! blinkers) between many vehicles whose light nodes sit in different places, which
//! only works that way. `rot` is read as degrees about X, then Y, then Z.

use crate::lua::{LuaFile, Node, Table};
use crate::mdl::{mat_mul, IDENTITY};

/// Matrices over time (milliseconds), as an `.ani` file holds them.
pub type MatrixKeys = Vec<(f64, [f64; 16])>;

#[derive(Debug, Clone, PartialEq)]
pub struct Keyframe {
    pub time: f64,
    pub rot: [f64; 3],
    pub transl: [f64; 3],
}

/// One animation of one node, as written in the `.mdl`.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimSource {
    Keyframes {
        forward: bool,
        origin: [f64; 3],
        keys: Vec<Keyframe>,
    },
    Matrices {
        forward: bool,
        keys: Vec<(f64, [f64; 16])>,
    },
    /// `FILE_REF`: the `.ani` file's path as written.
    File { forward: bool, id: String },
    /// A form the preview doesn't know, with its `type`.
    Unknown(String),
}

fn vec3(t: Option<&Table>) -> Option<[f64; 3]> {
    let v: Vec<f64> = t?.array().map(Node::as_number).collect::<Option<_>>()?;
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

fn mat16(t: Option<&Table>) -> Option<[f64; 16]> {
    let v: Vec<f64> = t?.array().map(Node::as_number).collect::<Option<_>>()?;
    v.try_into().ok()
}

/// The `animations` table of a node, in file order.
pub fn node_animations(node: &Table) -> Vec<(String, AnimSource)> {
    let Some(anims) = node.get_table("animations") else {
        return Vec::new();
    };
    anims
        .named()
        .filter_map(|(event, n)| Some((event.to_string(), parse_one(n.as_table()?))))
        .collect()
}

fn parse_one(a: &Table) -> AnimSource {
    let kind = a.get_str("type").unwrap_or("").to_string();
    let forward = !matches!(
        a.get("forward").map(|n| &n.value),
        Some(crate::lua::Value::Bool(false))
    );
    let params = a.get_table("params");
    let keyframes = params.and_then(|p| p.get_table("keyframes"));
    match kind.as_str() {
        "FILE_REF" => match params.and_then(|p| p.get_str("id")) {
            Some(id) => AnimSource::File {
                forward,
                id: id.to_string(),
            },
            None => AnimSource::Unknown("FILE_REF without params.id".into()),
        },
        "KEYFRAME" => AnimSource::Keyframes {
            forward,
            origin: vec3(params.and_then(|p| p.get_table("origin"))).unwrap_or([0.0; 3]),
            keys: keyframes
                .map(|k| {
                    k.array()
                        .filter_map(Node::as_table)
                        .map(|f| Keyframe {
                            time: f.get_number("time").unwrap_or(0.0),
                            rot: vec3(f.get_table("rot")).unwrap_or([0.0; 3]),
                            transl: vec3(f.get_table("transl")).unwrap_or([0.0; 3]),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        "KEYFRAME_MATRIX" => AnimSource::Matrices {
            forward,
            keys: keyframes
                .map(|k| {
                    k.array()
                        .filter_map(Node::as_table)
                        .filter_map(|f| {
                            Some((f.get_number("time")?, mat16(f.get_table("transf"))?))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        other => AnimSource::Unknown(other.to_string()),
    }
}

/// Read an `.ani` file: `times` and one `transfs` matrix per time.
pub fn parse_ani(src: &str) -> Result<MatrixKeys, String> {
    let f = LuaFile::parse(src).map_err(|e| format!("the .ani isn't readable: {e}"))?;
    let t = f.table();
    let times: Vec<f64> = t
        .get_table("times")
        .ok_or("the .ani has no `times` list")?
        .array()
        .map(Node::as_number)
        .collect::<Option<_>>()
        .ok_or("the .ani's `times` aren't all plain numbers")?;
    let transfs: Vec<[f64; 16]> = t
        .get_table("transfs")
        .ok_or("the .ani has no `transfs` list")?
        .array()
        .map(|n| mat16(n.as_table()))
        .collect::<Option<_>>()
        .ok_or("an entry in the .ani's `transfs` isn't 16 plain numbers")?;
    if times.len() != transfs.len() {
        return Err(format!(
            "the .ani has {} times but {} transfs",
            times.len(),
            transfs.len()
        ));
    }
    Ok(times.into_iter().zip(transfs).collect())
}

fn translation(v: [f64; 3]) -> [f64; 16] {
    let mut m = IDENTITY;
    m[12] = v[0];
    m[13] = v[1];
    m[14] = v[2];
    m
}

/// Rotation by `deg` degrees about X, then Y, then Z.
fn rotation(deg: [f64; 3]) -> [f64; 16] {
    let [x, y, z] = deg.map(f64::to_radians);
    let rx = [
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        x.cos(),
        x.sin(),
        0.0,
        0.0,
        -x.sin(),
        x.cos(),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ];
    let ry = [
        y.cos(),
        0.0,
        -y.sin(),
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        y.sin(),
        0.0,
        y.cos(),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ];
    let rz = [
        z.cos(),
        z.sin(),
        0.0,
        0.0,
        -z.sin(),
        z.cos(),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ];
    mat_mul(&rz, &mat_mul(&ry, &rx))
}

fn keyframe_matrix(origin: [f64; 3], rot: [f64; 3], transl: [f64; 3]) -> [f64; 16] {
    let neg = origin.map(|v| -v);
    mat_mul(
        &translation(transl),
        &mat_mul(
            &translation(origin),
            &mat_mul(&rotation(rot), &translation(neg)),
        ),
    )
}

/// A ready-to-play animation of one node: matrices over time.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    keys: Vec<(f64, [f64; 16])>,
    forward: bool,
}

impl Track {
    /// Build from keyframes, or `.ani` contents for `File`. `None` for `Unknown`
    /// or a `File` whose contents weren't given.
    pub fn new(src: &AnimSource, file_keys: Option<MatrixKeys>) -> Option<Track> {
        let (forward, mut keys) = match src {
            AnimSource::Keyframes {
                forward,
                origin,
                keys,
            } => {
                // Rotations are interpolated as angles, so add in-between keys
                // (every 1/30 s) and the matrices can be blended linearly.
                let mut out = Vec::new();
                for w in keys.windows(2) {
                    let (a, b) = (&w[0], &w[1]);
                    let steps = (((b.time - a.time) / 33.0).ceil() as usize).clamp(1, 600);
                    for s in 0..steps {
                        let f = s as f64 / steps as f64;
                        let lerp =
                            |p: [f64; 3], q: [f64; 3]| [0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * f);
                        out.push((
                            a.time + (b.time - a.time) * f,
                            keyframe_matrix(*origin, lerp(a.rot, b.rot), lerp(a.transl, b.transl)),
                        ));
                    }
                }
                if let Some(l) = keys.last() {
                    out.push((l.time, keyframe_matrix(*origin, l.rot, l.transl)));
                }
                (*forward, out)
            }
            AnimSource::Matrices { forward, keys } => (*forward, keys.clone()),
            AnimSource::File { forward, .. } => (*forward, file_keys?),
            AnimSource::Unknown(_) => return None,
        };
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        (!keys.is_empty()).then_some(Track { keys, forward })
    }

    /// Length in milliseconds.
    pub fn duration(&self) -> f64 {
        self.keys.last().map_or(0.0, |k| k.0)
    }

    /// The animation's matrix at `t` milliseconds (held at the ends).
    pub fn sample(&self, t: f64) -> [f64; 16] {
        let t = if self.forward { t } else { self.duration() - t };
        let k = &self.keys;
        if t <= k[0].0 {
            return k[0].1;
        }
        let i = k.partition_point(|x| x.0 <= t);
        if i >= k.len() {
            return k[k.len() - 1].1;
        }
        let (a, b) = (&k[i - 1], &k[i]);
        let f = if b.0 > a.0 {
            (t - a.0) / (b.0 - a.0)
        } else {
            1.0
        };
        std::array::from_fn(|j| a.1[j] + (b.1[j] - a.1[j]) * f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(src: &str) -> Vec<(String, AnimSource)> {
        let f = LuaFile::parse(format!("function data() return {src} end")).unwrap();
        node_animations(f.table())
    }

    #[test]
    fn reads_the_three_forms() {
        let a = node(
            r#"{ animations = {
                open = { forward = false, params = { origin = { 1, 0, 0 },
                    keyframes = { { rot = { 0, 0, 0 }, time = 0, transl = { 0, 0, 0 } },
                                  { rot = { 0, 0, 90 }, time = 1000, transl = { 0, 0, 0 } } } },
                    type = "KEYFRAME" },
                lights = { params = { id = "ani/x.ani" }, type = "FILE_REF" },
                m = { params = { keyframes = { { time = 0, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } } } },
                    type = "KEYFRAME_MATRIX" },
            } }"#,
        );
        assert_eq!(a.len(), 3);
        assert!(
            matches!(&a[0].1, AnimSource::Keyframes { forward: false, keys, .. } if keys.len() == 2)
        );
        assert_eq!(
            a[1].1,
            AnimSource::File {
                forward: true,
                id: "ani/x.ani".into()
            }
        );
        assert!(matches!(&a[2].1, AnimSource::Matrices { keys, .. } if keys.len() == 1));
    }

    #[test]
    fn keyframes_rotate_about_the_origin() {
        let src = AnimSource::Keyframes {
            forward: true,
            origin: [1.0, 0.0, 0.0],
            keys: vec![
                Keyframe {
                    time: 0.0,
                    rot: [0.0; 3],
                    transl: [0.0; 3],
                },
                Keyframe {
                    time: 1000.0,
                    rot: [0.0, 0.0, 90.0],
                    transl: [0.0, 0.0, 2.0],
                },
            ],
        };
        let t = Track::new(&src, None).unwrap();
        assert_eq!(t.duration(), 1000.0);
        let m = t.sample(1000.0);
        // The point (0,0,0) turns 90° about (1,0,0) → (1,-1,0), then moves up 2.
        let p = [m[12], m[13], m[14]];
        assert!(
            (p[0] - 1.0).abs() < 1e-9 && (p[1] + 1.0).abs() < 1e-9 && (p[2] - 2.0).abs() < 1e-9,
            "{p:?}"
        );
        assert_eq!(t.sample(0.0), IDENTITY);
    }

    #[test]
    fn reads_ani_files_and_plays_backwards() {
        let keys = parse_ani(
            "function data() return { times = { 0, 500 },
               transfs = { { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 }, { 1,0,0,0, 0,1,0,0, 0,0,1,0, 4,0,0,1 } } } end",
        )
        .unwrap();
        let t = Track::new(
            &AnimSource::File {
                forward: false,
                id: String::new(),
            },
            Some(keys),
        )
        .unwrap();
        assert_eq!(t.sample(0.0)[12], 4.0);
        assert_eq!(t.sample(250.0)[12], 2.0);
        assert!(parse_ani("function data() return { times = { 0 }, transfs = { } } end").is_err());
    }
}
