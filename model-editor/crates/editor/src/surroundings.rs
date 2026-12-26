//! What shiny surfaces in the 3D preview reflect: open country under a lightly
//! clouded sky, made here rather than shipped as a picture.
//!
//! It is a cube map with the scene ever more blurred from one mip level to the
//! next, so a surface's roughness picks how sharp its reflections are. The sun
//! isn't in it: it can be moved, so the shader adds it.

use std::sync::Mutex;

/// Pixels along a side of the sharpest level.
const SIDE: usize = 256;
/// Levels, 256 down to 4. The first is a mirror's view, the last fully rough.
pub const LEVELS: usize = 7;

type Rgb = [f32; 3];

/// One level: six faces in OpenGL's order (+X, -X, +Y, -Y, +Z, -Z), in linear light.
pub struct Level {
    pub side: usize,
    pub faces: Vec<Vec<Rgb>>,
}

/// Made ahead of time, until they're taken.
static MADE: Mutex<Option<Vec<Level>>> = Mutex::new(None);

/// The surroundings. They aren't kept: the graphics card has them from then on. Takes
/// a moment if [`prepare`] wasn't called, or isn't done.
pub fn take() -> Vec<Level> {
    let made = MADE.lock().unwrap_or_else(|e| e.into_inner()).take();
    made.unwrap_or_else(make)
}

/// Make them in the background, so they're ready when the first model is.
pub fn prepare() {
    let _ = std::thread::Builder::new()
        .name("surroundings".into())
        .spawn(|| {
            // Locked while they're made, so that `take` waits for them.
            let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
            *made = Some(make());
            drop(made);
            // What the blurring needed on the way.
            crate::memory::give_back();
        });
}

fn make() -> Vec<Level> {
    let sharp = Level {
        side: SIDE,
        faces: per_face(SIDE, scenery),
    };
    // Halved versions, for the blur to read from without speckles.
    let mut halves = vec![sharp];
    while halves[halves.len() - 1].side > 4 {
        let next = half(&halves[halves.len() - 1]);
        halves.push(next);
    }
    let blurred: Vec<Level> = (1..LEVELS)
        .map(|i| {
            let side = SIDE >> i;
            let rays = lobe(i as f32 / (LEVELS - 1) as f32);
            let from = &halves[i.min(halves.len() - 1)];
            Level {
                side,
                faces: per_face(side, |d| blur(from, &rays, d)),
            }
        })
        .collect();
    halves.truncate(1);
    halves.extend(blurred);
    halves
}

/// Fill six faces by direction, a thread for each.
fn per_face(side: usize, f: impl Fn(Rgb) -> Rgb + Sync) -> Vec<Vec<Rgb>> {
    let f = &f;
    std::thread::scope(|s| {
        let faces: Vec<_> = (0..6)
            .map(|face| {
                s.spawn(move || {
                    let at = |i: usize| (i as f32 + 0.5) / side as f32 * 2.0 - 1.0;
                    (0..side * side)
                        .map(|i| f(direction(face, at(i % side), at(i / side))))
                        .collect()
                })
            })
            .collect();
        faces.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

/// The direction through a point of a face, `u` and `v` from -1 to 1.
fn direction(face: usize, u: f32, v: f32) -> Rgb {
    normal(match face {
        0 => [1.0, -v, -u],
        1 => [-1.0, -v, u],
        2 => [u, 1.0, v],
        3 => [u, -1.0, -v],
        4 => [u, -v, 1.0],
        _ => [-u, -v, -1.0],
    })
}

/// The opposite of [`direction`].
fn face_of(d: Rgb) -> (usize, f32, f32) {
    let a = d.map(f32::abs);
    if a[0] >= a[1] && a[0] >= a[2] {
        let (face, u) = if d[0] > 0.0 { (0, -d[2]) } else { (1, d[2]) };
        (face, u / a[0], -d[1] / a[0])
    } else if a[1] >= a[2] {
        let (face, v) = if d[1] > 0.0 { (2, d[2]) } else { (3, -d[2]) };
        (face, d[0] / a[1], v / a[1])
    } else {
        let (face, u) = if d[2] > 0.0 { (4, d[0]) } else { (5, -d[0]) };
        (face, u / a[2], -d[1] / a[2])
    }
}

fn half(l: &Level) -> Level {
    let side = l.side / 2;
    let faces = l
        .faces
        .iter()
        .map(|f| {
            (0..side * side)
                .map(|i| {
                    let at = i / side * 2 * l.side + i % side * 2;
                    let four = [f[at], f[at + 1], f[at + l.side], f[at + l.side + 1]];
                    [0, 1, 2].map(|k| four.iter().map(|c| c[k]).sum::<f32>() / 4.0)
                })
                .collect()
        })
        .collect();
    Level { side, faces }
}

/// Where a surface of this roughness, seen straight on, picks up light: directions
/// around +Z and how much each counts (GGX).
fn lobe(roughness: f32) -> Vec<(Rgb, f32)> {
    const N: u32 = 64;
    let a = roughness * roughness;
    (0..N)
        .filter_map(|i| {
            let along = (i as f32 + 0.5) / N as f32;
            let round = i.reverse_bits() as f32 / u32::MAX as f32 * std::f32::consts::TAU;
            let cos = ((1.0 - along) / (1.0 + (a * a - 1.0) * along)).sqrt();
            let sin = (1.0 - cos * cos).max(0.0).sqrt();
            let h = [sin * round.cos(), sin * round.sin(), cos];
            // The viewer is at +Z: mirror that about h.
            let l = [2.0 * cos * h[0], 2.0 * cos * h[1], 2.0 * cos * cos - 1.0];
            (l[2] > 0.0).then_some((l, l[2]))
        })
        .collect()
}

fn blur(from: &Level, rays: &[(Rgb, f32)], n: Rgb) -> Rgb {
    let up = if n[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let x = normal(cross(up, n));
    let y = cross(n, x);
    let mut sum = [0.0; 3];
    let mut weight = 0.0;
    for (l, w) in rays {
        let d = [0, 1, 2].map(|k| x[k] * l[0] + y[k] * l[1] + n[k] * l[2]);
        let (face, u, v) = face_of(d);
        let at = |t: f32| (((t + 1.0) / 2.0 * from.side as f32) as usize).min(from.side - 1);
        let c = from.faces[face][at(v) * from.side + at(u)];
        for k in 0..3 {
            sum[k] += c[k] * w;
        }
        weight += w;
    }
    sum.map(|s| s / weight)
}

/// What is seen in direction `d` (Z up).
fn scenery(d: Rgb) -> Rgb {
    let round = d[1].atan2(d[0]);
    let around = [round.cos(), round.sin()];
    // How high the hills and the nearer trees reach.
    let hills = 0.035 + 0.05 * noise([around[0] * 2.0 + 9.0, around[1] * 2.0, 0.5], 3);
    let trees = 0.085 * noise([around[0] * 5.0, around[1] * 5.0, 3.0], 5) - 0.012;
    let height = d[2];
    if height > hills.max(trees) {
        let blue = height.clamp(0.0, 1.0).powf(0.55);
        let clear = mix([0.80, 0.88, 0.96], [0.22, 0.40, 0.74], blue);
        // Clouds on a flat layer overhead, thinning out towards the horizon.
        let far = height + 0.18;
        let cloud = noise([d[0] / far * 1.3, d[1] / far * 1.3, 7.0], 5);
        let much = smooth(0.48, 0.72, cloud) * smooth(0.03, 0.25, height);
        mix(clear, [1.15, 1.15, 1.13], much * 0.85)
    } else if height > trees {
        [0.20, 0.27, 0.27]
    } else if height > -0.015 {
        let leaves = noise([around[0] * 40.0, around[1] * 40.0, height * 60.0], 3);
        mix([0.025, 0.045, 0.02], [0.09, 0.13, 0.05], leaves)
    } else {
        // Grass, and the ballast close by the track.
        let far = -height;
        let grain = noise([d[0] / far * 2.0, d[1] / far * 2.0, 1.0], 4);
        let grass = mix([0.125, 0.145, 0.085], [0.21, 0.225, 0.14], grain);
        let stones = mix([0.15, 0.14, 0.125], [0.27, 0.255, 0.235], grain);
        mix(grass, stones, smooth(0.30, 0.42, far))
    }
}

/// Soft noise from 0 to 1, `layers` of it, each finer.
fn noise(p: Rgb, layers: u32) -> f32 {
    let mut sum = 0.0;
    let mut size = 0.5;
    let mut p = p;
    for _ in 0..layers {
        sum += size * value(p);
        size *= 0.5;
        p = p.map(|v| v * 2.03 + 17.0);
    }
    sum / (1.0 - 0.5f32.powi(layers as i32))
}

fn value(p: Rgb) -> f32 {
    let cell = p.map(f32::floor);
    let f = [0, 1, 2].map(|k| {
        let t = p[k] - cell[k];
        t * t * (3.0 - 2.0 * t)
    });
    let corner = |i: u32| {
        let mut h = 0x9e37_79b9u32;
        for (k, c) in cell.iter().enumerate() {
            h ^= (*c as i32 as u32).wrapping_add(i >> k & 1);
            h = h.wrapping_mul(0x85eb_ca6b);
            h ^= h >> 15;
        }
        (h & 0xffff) as f32 / 65535.0
    };
    (0..8)
        .map(|i| {
            let part = |k: usize| if i >> k & 1 == 1 { f[k] } else { 1.0 - f[k] };
            corner(i) * part(0) * part(1) * part(2)
        })
        .sum()
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn cross(a: Rgb, b: Rgb) -> Rgb {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normal(v: Rgb) -> Rgb {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.map(|x| x / l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_face_a_direction_came_from() {
        for face in 0..6 {
            for (u, v) in [(0.3, -0.7), (-0.9, 0.2)] {
                let (f, a, b) = face_of(direction(face, u, v));
                assert_eq!(f, face);
                assert!((a - u).abs() < 1e-5 && (b - v).abs() < 1e-5, "{face}");
            }
        }
    }

    #[test]
    fn blurs_more_with_each_level_and_keeps_the_sky_above() {
        let l = take();
        assert_eq!(l.len(), LEVELS);
        // How much the pixels of a level differ from one another.
        let spread = |l: &Level| {
            let all: Vec<f32> = l.faces.iter().flatten().map(|c| c[1]).collect();
            let mean = all.iter().sum::<f32>() / all.len() as f32;
            all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32
        };
        for w in l.windows(2) {
            assert_eq!(w[1].side * 2, w[0].side);
            assert!(spread(&w[1]) < spread(&w[0]));
        }
        for l in l {
            let mean = |f: usize| l.faces[f].iter().map(|c| c[2]).sum::<f32>();
            assert!(mean(4) > mean(5) * 1.5, "+Z is up");
        }
    }
}
