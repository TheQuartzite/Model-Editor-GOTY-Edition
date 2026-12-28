//! A wall across the inside of a body, to close it behind a cab that was cut off
//! another vehicle: without one the saloon shows through the windscreen.
//!
//! The wall takes its outline from the body where it stands: [`section`] looks at
//! which parts are there, [`outline`] how far out they reach at each height, and
//! [`add`] puts a two-sided wall there, a little inside that.

use super::*;
use crate::mtl::Mtl;
use crate::panwell::{encode, own_material, plain, texture_file};

/// How far apart the body is measured, in height.
const STEP: f64 = 0.02;
/// The wall is this thick.
const THICK: f64 = 0.02;

/// Where the wall goes and what it looks like.
#[derive(Debug, Clone, PartialEq)]
pub struct Wall {
    /// Along the vehicle, in metres.
    pub x: f64,
    pub bottom: f64,
    pub top: f64,
    /// How far inside the body's outside it ends.
    pub inset: f64,
    pub colour: [u8; 3],
}

/// What the wall's outline is taken from.
#[derive(Debug, Clone, Default)]
pub struct Section {
    /// The parts there. Small ones and wheels start out unticked.
    pub parts: Vec<Reached>,
    /// Where the ticked ones cross it: pairs of (across, height).
    lines: Vec<[[f64; 2]; 2]>,
    /// The part that makes up most of it.
    host: Option<(usize, usize)>,
}

impl Section {
    /// Lowest and highest point of the ticked parts.
    pub fn height(&self) -> Option<(f64, f64)> {
        let z = || self.lines.iter().flatten().map(|p| p[1]);
        let (lo, hi) = (
            z().fold(f64::INFINITY, f64::min),
            z().fold(f64::NEG_INFINITY, f64::max),
        );
        (lo < hi).then_some((lo, hi))
    }

    /// From the floor, at about 1.1 m in most trains, to the roof.
    pub fn usual_height(&self) -> Option<(f64, f64)> {
        let (lo, hi) = self.height()?;
        Some((lo.max(1.1_f64.min(lo + (hi - lo) * 0.3)), hi))
    }
}

/// The lines in which these triangles cross the plane at `x`.
fn crossing(corners: &[[f64; 3]], x: f64) -> Vec<[[f64; 2]; 2]> {
    let mut out = Vec::new();
    for t in corners.as_chunks::<3>().0 {
        let mut ends = Vec::new();
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            // A corner on the plane counts as in front of it, so nothing is missed
            // or found twice.
            if (a[0] >= x) != (b[0] >= x) {
                let f = (x - a[0]) / (b[0] - a[0]);
                ends.push([1, 2].map(|k| a[k] + (b[k] - a[k]) * f));
            }
        }
        if let [a, b] = ends[..] {
            out.push([a, b]);
        }
    }
    out
}

/// Look at what stands at `x` in one LOD.
pub fn section(mdl: &Mdl, lod: usize, list: &[NodeMesh], x: f64, choices: &Choices) -> Section {
    const OUTSIDE: &[&str] = &[
        "panto", "insulat", "antenna", "horn", "mirror", "wiper", "handle",
    ];
    let gear = running_gear(mdl, lod, list);
    let mut found = Vec::new();
    for (mi, m) in list.iter().enumerate() {
        for (si, c) in m.corners().iter().enumerate() {
            let lines = crossing(c, x);
            let all = || lines.iter().flatten();
            let size = [0, 1].map(|k| {
                let lo = all().map(|p| p[k]).fold(f64::INFINITY, f64::min);
                let hi = all().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
                (hi - lo).max(0.0)
            });
            if !lines.is_empty() {
                found.push((mi, si, lines, size));
            }
        }
    }
    let apart = |mi: usize| {
        let m = &list[mi];
        let name = leaf(&m.node_path).to_lowercase();
        gear[m.node] || OUTSIDE.iter().any(|w| name.contains(w))
    };
    let most = |k: usize| {
        found
            .iter()
            .filter(|f| !apart(f.0))
            .map(|f| f.3[k])
            .fold(0.0, f64::max)
    };
    let (wide, tall) = (most(0), most(1));
    let mut out = Section::default();
    let mut largest = 0.0;
    for (mi, si, lines, size) in found {
        let key = list[mi].key(si);
        let large = !apart(mi) && (size[0] >= wide * 0.6 || size[1] >= tall * 0.35);
        let on = choices.get(&key).copied().unwrap_or(large);
        if on {
            if size[0] * size[1] >= largest {
                largest = size[0] * size[1];
                out.host = Some((mi, si));
            }
            out.lines.extend(lines);
        }
        if !out.parts.iter().any(|p| p.key == key) {
            out.parts.push(Reached {
                key,
                whole: false,
                ticked: on,
            });
        }
    }
    out
}

/// The wall's edge from the bottom up: height, left and right end.
pub fn outline(s: &Section, wall: &Wall) -> Result<Vec<[f64; 3]>, String> {
    let (lo, hi) = s
        .height()
        .ok_or("there is no body at that place to put a wall in")?;
    // What stands out over less than this much height isn't the body's shape.
    const NARROW: f64 = 0.1;
    let n = ((hi - lo) / STEP).ceil().max(1.0) as usize;
    let at = |i: usize| lo + (hi - lo) * i as f64 / n as f64;
    // Furthest left and right at each height; none where the body is open.
    let mut ends: Vec<Option<[f64; 2]>> = vec![None; n + 1];
    for [a, b] in &s.lines {
        let (a, b) = if a[1] <= b[1] { (a, b) } else { (b, a) };
        let first = ((a[1] - lo) / (hi - lo) * n as f64 - 1e-9).ceil().max(0.0) as usize;
        for (i, e) in ends.iter_mut().enumerate().skip(first) {
            let z = at(i);
            if z > b[1] + 1e-9 {
                break;
            }
            let ys = if b[1] - a[1] < 1e-9 {
                [a[0].min(b[0]), a[0].max(b[0])]
            } else {
                [a[0] + (b[0] - a[0]) * (z - a[1]) / (b[1] - a[1]); 2]
            };
            let e = e.get_or_insert(ys);
            *e = [e[0].min(ys[0]), e[1].max(ys[1])];
        }
    }
    let known: Vec<(usize, [f64; 2])> = ends
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.map(|e| (i, e)))
        .collect();
    let (Some(first), Some(last)) = (known.first(), known.last()) else {
        return Err("the body is too small there for a wall".into());
    };
    // Straight across windows and other openings.
    let filled: Vec<[f64; 2]> = (0..=n)
        .map(|i| {
            let up = known.partition_point(|k| k.0 < i);
            match (up.checked_sub(1).map(|k| known[k]), known.get(up)) {
                (_, Some(k)) if k.0 == i => k.1,
                (Some(a), Some(b)) => {
                    let f = (i - a.0) as f64 / (b.0 - a.0) as f64;
                    [0, 1].map(|k| a.1[k] + (b.1[k] - a.1[k]) * f)
                }
                (None, _) => first.1,
                (_, None) => last.1,
            }
        })
        .collect();
    // Each side without its narrow bumps: in by the most, then out again.
    let reach = (NARROW / 2.0 / ((hi - lo) / n as f64)).ceil() as usize;
    let smooth = |side: usize| -> Vec<f64> {
        let out = if side == 0 { -1.0 } else { 1.0 };
        let near = |v: &[f64], i: usize, pick: fn(f64, f64) -> f64| {
            let from = &v[i.saturating_sub(reach)..(i + reach + 1).min(v.len())];
            from.iter().copied().reduce(pick).unwrap_or(v[i])
        };
        let v: Vec<f64> = filled.iter().map(|e| e[side] * out).collect();
        let inner: Vec<f64> = (0..v.len()).map(|i| near(&v, i, f64::min)).collect();
        (0..v.len())
            .map(|i| near(&inner, i, f64::max) * out)
            .collect()
    };
    let (left, right) = (smooth(0), smooth(1));
    let width = |z: f64| {
        let f = ((z - lo) / (hi - lo) * n as f64).clamp(0.0, n as f64);
        let i = (f as usize).min(n - 1);
        let mix = |v: &[f64]| v[i] + (v[i + 1] - v[i]) * (f - i as f64);
        [mix(&left) + wall.inset, mix(&right) - wall.inset]
    };
    // Under a curved roof the wall also has to stay below it by that much.
    let (from, to) = (wall.bottom.max(lo), wall.top.min(hi - wall.inset));
    let steps = ((to - from) / STEP).ceil();
    if steps < 1.0 {
        return Err("its top is not above its bottom inside the body".into());
    }
    let rows: Vec<[f64; 3]> = (0..=steps as usize)
        .map(|i| {
            let z = from + (to - from) * i as f64 / steps;
            // The narrower of here and a little higher up.
            let (a, b) = (width(z), width((z + wall.inset).min(hi)));
            [z, a[0].max(b[0]), a[1].min(b[1])]
        })
        .take_while(|r| r[2] - r[1] > 0.01)
        .collect();
    if rows.len() < 2 {
        return Err("the body is too narrow there for a wall".into());
    }
    Ok(simpler(&rows))
}

/// Only the rows that the shape needs, to 4 mm.
fn simpler(rows: &[[f64; 3]]) -> Vec<[f64; 3]> {
    fn keep(rows: &[[f64; 3]], from: usize, to: usize, out: &mut Vec<usize>) {
        let (a, b) = (rows[from], rows[to]);
        let off = |i: usize| {
            let f = (rows[i][0] - a[0]) / (b[0] - a[0]);
            [1, 2]
                .map(|k| (rows[i][k] - a[k] - (b[k] - a[k]) * f).abs())
                .into_iter()
                .fold(0.0, f64::max)
        };
        if let Some(i) = (from + 1..to).max_by(|i, j| off(*i).total_cmp(&off(*j))) {
            if off(i) > 0.004 {
                keep(rows, from, i, out);
                out.push(i);
                keep(rows, i, to, out);
            }
        }
    }
    let mut at = vec![0];
    keep(rows, 0, rows.len() - 1, &mut at);
    at.push(rows.len() - 1);
    at.into_iter().map(|i| rows[i]).collect()
}

/// The wall's corners with their place on the texture, three for each triangle: the
/// face towards the front of the vehicle first, then the other.
fn faces(rows: &[[f64; 3]], x: f64) -> Vec<(f64, [f64; 3], [f64; 2])> {
    let fold = |k: usize, f: fn(f64, f64) -> f64| rows.iter().map(|r| r[k]).reduce(f);
    let (y0, y1) = (
        fold(1, f64::min).unwrap_or(0.0),
        fold(2, f64::max).unwrap_or(1.0),
    );
    let (z0, z1) = (rows[0][0], rows[rows.len() - 1][0]);
    let mut out = Vec::new();
    for way in [1.0, -1.0] {
        for r in rows.windows(2) {
            let p = |i: usize, side: usize| [x + way * THICK / 2.0, r[i][side], r[i][0]];
            // Anticlockwise, seen from the front of the vehicle.
            let mut q = [p(0, 1), p(0, 2), p(1, 2), p(1, 1)];
            if way < 0.0 {
                q.reverse();
            }
            for i in [0, 1, 2, 0, 2, 3] {
                let c = q[i];
                // Each face shows the whole picture, neither of them mirrored.
                let u = (c[1] - y0) / (y1 - y0);
                let u = if way > 0.0 { u } else { 1.0 - u };
                out.push((way, c, [u, (z1 - c[2]) / (z1 - z0)]));
            }
        }
    }
    out
}

/// The wall's surface, for the 3D view.
pub fn surface(s: &Section, wall: &Wall) -> Result<Vec<[f32; 3]>, String> {
    let rows = outline(s, wall)?;
    let f = faces(&rows, wall.x);
    Ok(f.into_iter().map(|c| c.1.map(|v| v as f32)).collect())
}

fn mesh(rows: &[[f64; 3]], x: f64) -> RawMesh {
    const ATTRS: [(&str, usize); 4] = [("position", 3), ("uv0", 2), ("normal", 3), ("tangent", 4)];
    let mut m = RawMesh {
        attrs: ATTRS.map(|(n, c)| RawAttr::new(n, c)).to_vec(),
        submeshes: vec![RawSubMesh {
            indices: ATTRS.map(|(n, _)| (n.to_string(), vec![])).to_vec(),
            extra: vec![],
        }],
        extra: vec![],
    };
    let mut known: HashMap<(usize, Vec<u32>), u32> = HashMap::new();
    for (way, p, uv) in faces(rows, x) {
        let values: [&[f64]; 4] = [&p, &uv, &[way, 0.0, 0.0], &[0.0, way, 0.0, 1.0]];
        for (k, v) in values.iter().enumerate() {
            let v: Vec<f32> = v.iter().map(|v| *v as f32).collect();
            let key = (k, v.iter().map(|v| v.to_bits()).collect());
            let id = *known.entry(key).or_insert_with(|| m.attrs[k].push(&v));
            m.submeshes[0].indices[k].1.push(id);
        }
    }
    m
}

/// Where pieces were joined on: just inside the end of each pasted piece that lies
/// well inside the vehicle. The most recent paste comes last.
pub fn joins(list: &[NodeMesh]) -> Vec<f64> {
    /// A cab's end is this far or more from the end of the vehicle.
    const INSIDE: f64 = 0.5;
    /// The wall stands this far into the piece.
    const INTO: f64 = 0.03;
    /// A horn or a door pasted on has no cab behind it.
    const TALL: f64 = 1.2;
    // Each piece's reach along the vehicle and in height.
    let mut groups: Vec<(String, [f64; 4])> = Vec::new();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for m in list {
        let pasted = |n: &str| {
            let n = n.trim_end_matches(|c: char| c.is_ascii_digit());
            n.trim_end_matches('_').ends_with("_piece")
        };
        let above = m.node_path.rsplit_once('/').map_or("", |(d, _)| d);
        let of_piece = pasted(leaf(above)) && pasted(&without_lod(leaf(&m.node_path)));
        for p in m.corners().iter().flatten() {
            (lo, hi) = (lo.min(p[0]), hi.max(p[0]));
            if of_piece {
                let i = groups.iter().position(|g| g.0 == above);
                let i = i.unwrap_or_else(|| {
                    let none = [f64::INFINITY, f64::NEG_INFINITY];
                    groups.push((above.to_string(), [none[0], none[1], none[0], none[1]]));
                    groups.len() - 1
                });
                let g = &mut groups[i].1;
                *g = [
                    g[0].min(p[0]),
                    g[1].max(p[0]),
                    g[2].min(p[2]),
                    g[3].max(p[2]),
                ];
            }
        }
    }
    let mut out: Vec<f64> = Vec::new();
    for (_, [a, b, _, _]) in groups.iter().filter(|(_, g)| g[3] - g[2] > TALL) {
        if *a > lo + INSIDE && b - a > 2.0 * INTO {
            out.push(a + INTO);
        }
        if *b < hi - INSIDE && b - a > 2.0 * INTO {
            out.push(b - INTO);
        }
    }
    out
}

/// Add the wall to these LODs. Its outline comes from `lod`.
#[allow(clippy::too_many_arguments)]
pub fn add(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    model: &CutModel,
    lod: usize,
    lods: &[usize],
    wall: &Wall,
    choices: &Choices,
) -> Result<Change, String> {
    let mut w = Work::new(ws, file, at, mdl)?;
    let list = model.lods.get(lod).ok_or("that LOD has no meshes")?;
    let s = section(mdl, lod, list, wall.x, choices);
    let rows = outline(&s, wall)?;
    let (hm, hs) = s.host.ok_or("there is no body at that place")?;
    let host = &list[hm];
    let raw = mesh(&rows, wall.x);
    raw.check()
        .map_err(|e| format!("the wall came out wrong ({e}), so nothing was written"))?;

    let stem = |n: usize| format!("{}_w{n}", w.stem);
    let n = free_name(w.dir, |n| {
        let s = stem(n);
        vec![format!("msh/{s}.msh"), format!("mat/{s}.mtl")]
    });
    let name = stem(n);
    let content = |rel: &str| Resolved {
        scope: Scope::Current,
        content_path: format!("{}{rel}", w.folder),
    };
    let mtl_at = content(&format!("mat/{name}.mtl"));
    let msh_at = content(&format!("msh/{name}.msh"));
    let loc = ModelLocation::find(ws, file);
    let (mtl, plain_one) = own_material(ws, &loc, host, hs, &mtl_at, &format!("tex/{name}"));
    Mtl::parse(mtl.clone()).map_err(|e| format!("its material came out wrong ({e})"))?;
    if plain_one.is_some() {
        w.notes.insert(
            "The body's material couldn't be used as a pattern, so the wall has a plain PHYSICAL material.".into(),
        );
    }
    let [r, g, b] = wall.colour;
    for (kind, px) in [
        ("alb", [r, g, b, 255]),
        ("nrm", [128, 128, 255, 255]),
        ("mga", [0, 60, 255, 255]),
        ("cblend", [0, 0, 0, 255]),
    ] {
        let rel = format!("tex/{name}_{}", texture_file(kind));
        if mtl.contains(&rel) {
            // The colour is made to be painted on; the rest stays plain.
            let side = if kind == "alb" { 512 } else { 64 };
            let img = plain([side, side], px);
            w.files
                .push((w.dir.join("mat").join(rel), encode(kind, &img)));
        }
    }
    w.files
        .push((w.dir.join(format!("mat/{name}.mtl")), mtl.into_bytes()));
    let (text, blob) = raw.write();
    let f = w.dir.join(format!("msh/{name}.msh"));
    w.files
        .push((PathBuf::from(msh::blob_path(&f.to_string_lossy())), blob));
    w.files.push((f, text.into_bytes()));

    let taken: BTreeSet<String> = (0..mdl.lods().len())
        .flat_map(|l| mdl.nodes(l))
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let node = (1..)
        .map(|i| {
            if i == 1 {
                "wall".into()
            } else {
                format!("wall_{i}")
            }
        })
        .find(|n| !taken.contains(n))
        .expect("there is always a free number");
    // It hangs where the body does, so that it leans and moves with it.
    let hung = mdl.nodes(lod)[host.node].parent.unwrap_or(0);
    let beside = without_lod(leaf(&mdl.nodes(lod)[hung].node_path));
    let mut new: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for &l in lods {
        let there = mdl.nodes(l);
        if there.is_empty() {
            continue;
        }
        let parent = if l == lod {
            hung
        } else if hung == 0 {
            0
        } else {
            there
                .iter()
                .position(|n| without_lod(leaf(&n.node_path)) == beside)
                .unwrap_or(0)
        };
        let inv = invert(&world_of(mdl, l, parent)).ok_or("the body is scaled to nothing")?;
        new.entry((l, parent)).or_default().push(format!(
            "{{ name = {}, mesh = {}, materials = {{ {} }}, transf = {} }}",
            quote(&node),
            quote(&reference_to(at, &msh_at)),
            quote(&reference_to(at, &mtl_at)),
            mat_lua(&inv)
        ));
    }
    let mut e = Edits::new();
    insert_children(&mut e, mdl, new)?;
    let text = e.apply(&mdl.file.src).map_err(|e| e.to_string())?;
    w.take(text)?;
    let what = format!("Added a wall to {}", leaf(&file.to_string_lossy()));
    let mut change = w.done(what)?;
    change.tops = vec![node];
    Ok(change)
}
