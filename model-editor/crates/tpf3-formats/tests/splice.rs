//! Cutting a piece out of a small made-up train, and pasting it back, elsewhere,
//! and onto another model.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use tpf3_formats::fileops;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::msh::{RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::panwell::CutModel;
use tpf3_formats::parts::leaf;
use tpf3_formats::path::Resolved;
use tpf3_formats::repair::Repair;
use tpf3_formats::ride;
use tpf3_formats::scene::ModelLocation;
use tpf3_formats::splice::kinds::Kind;
use tpf3_formats::splice::place::{self, Grip, Held, Placing};
use tpf3_formats::splice::shorten::{self, Section};
use tpf3_formats::splice::wall::{self, Wall};
use tpf3_formats::splice::{self, Choices, Clip, PasteSpec, Region, Spot};
use tpf3_formats::workspace::Workspace;

type V3 = [f64; 3];

const ATTRS: [(&str, usize); 4] = [("position", 3), ("uv0", 2), ("normal", 3), ("tangent", 4)];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A closed box, each side of the length in `n` strips, facing outwards. `mirror`
/// writes it with y the other way, for a node that turns it back.
fn block(lo: V3, hi: V3, n: usize, mirror: bool) -> RawMesh {
    let mut m = RawMesh {
        attrs: ATTRS.map(|(n, c)| RawAttr::new(n, c)).to_vec(),
        submeshes: vec![RawSubMesh {
            indices: ATTRS.map(|(n, _)| (n.to_string(), vec![])).to_vec(),
            extra: vec![],
        }],
        extra: vec![],
    };
    let mut quad = |q: [V3; 4]| {
        for t in [[0, 1, 2], [0, 2, 3]] {
            let mut p = t.map(|i: usize| q[i]);
            if mirror {
                p = p.map(|p| [p[0], -p[1], p[2]]);
                p.swap(1, 2);
            }
            let c = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            let l = dot(c, c).sqrt();
            for p in p {
                let vals: [Vec<f64>; 4] = [
                    p.to_vec(),
                    vec![p[0] / 10.0, p[2] / 4.0],
                    c.map(|v| v / l).to_vec(),
                    vec![1.0, 0.0, 0.0, 1.0],
                ];
                for (k, v) in vals.iter().enumerate() {
                    let v: Vec<f32> = v.iter().map(|v| *v as f32).collect();
                    let id = m.attrs[k].push(&v);
                    m.submeshes[0].indices[k].1.push(id);
                }
            }
        }
    };
    let ([x0, y0, z0], [x1, y1, z1]) = (lo, hi);
    for i in 0..n {
        let x = |k: usize| x0 + (x1 - x0) * k as f64 / n as f64;
        let (a, b) = (x(i), x(i + 1));
        quad([[a, y0, z0], [b, y0, z0], [b, y0, z1], [a, y0, z1]]);
        quad([[b, y1, z0], [a, y1, z0], [a, y1, z1], [b, y1, z1]]);
        quad([[a, y0, z1], [b, y0, z1], [b, y1, z1], [a, y1, z1]]);
        quad([[a, y1, z0], [b, y1, z0], [b, y0, z0], [a, y0, z0]]);
    }
    quad([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]]);
    quad([[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]]);
    m
}

const TRAIN: &str = r#"function data() return {
	version = 2,
	boundingInfo = { bbMax = { 10, 1.4, 4 }, bbMin = { -10, -1.4, 0 } },
	lods = {
		{ node = { name = "RootNode", children = {
			{ name = "body", mesh = "msh/body.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,-1,0,0, 0,0,1,0, 0,0,1,1 } },
			{ name = "bogie_1", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 7,0,0,1 }, children = {
				{ name = "axle_1", mesh = "msh/axle.msh", materials = { "mat/body.mtl" } },
			} },
			{ name = "lamp", mesh = "msh/lamp.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 9.9,0,2,1 },
				animations = { front_forward_parts_on = { type = "FILE_REF", params = { id = "::/vehicle/shared/ani/on.ani" } } } },
			{ name = "bogie_2", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -7,0,0,1 }, children = {
				{ name = "axle_2", mesh = "msh/axle.msh", materials = { "mat/body.mtl" } },
			} },
		} }, visibleFrom = 0, visibleTo = 200 },
		{ node = { name = "RootNode", children = {
			{ name = "body_lod1", mesh = "msh/far.msh", materials = { "mat/body.mtl" } },
		} }, visibleFrom = 200, visibleTo = 900 },
	},
	metadata = {
		railVehicle = { config = { axles = { "axle_1", "axle_2" } } },
		lightSourceList = { lights = {
			{ meshId = "lamp", type = "SPOT" },
			{ meshId = "body", type = "POINT", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 9,0.5,1,1 } },
			{ meshId = "body", type = "POINT", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -9,0,1,1 } },
		} },
	},
} end"#;

struct Car {
    file: PathBuf,
    ws: Workspace,
    at: Resolved,
    mdl: Mdl,
    cm: CutModel,
}

impl Car {
    fn open(ws: Workspace, file: &Path) -> Car {
        let mdl = Mdl::parse(fs::read_to_string(file).unwrap()).unwrap();
        let loc = ModelLocation::find(&ws, file);
        let cm = CutModel::load(&ws, &loc, &mdl);
        assert_eq!(cm.problems, Vec::<String>::new());
        Car {
            file: file.into(),
            at: loc.at.unwrap(),
            ws,
            mdl,
            cm,
        }
    }

    /// Write a change and open the model again.
    fn with(&self, c: tpf3_formats::parts::Change) -> (Car, fileops::Done) {
        let done = c
            .commit(
                &self.file,
                &self.mdl.file.src,
                &self.file.parent().unwrap().join("../backup"),
                vec![],
            )
            .unwrap();
        (Car::open(self.ws.clone(), &self.file), done)
    }

    fn copy(&self, r: &Region) -> Clip {
        splice::copy(&self.file, &self.mdl, &self.cm, r, &Choices::new()).unwrap()
    }

    fn paste(&self, spec: &PasteSpec) -> tpf3_formats::parts::Change {
        splice::paste(&self.ws, &self.file, &self.at, &self.mdl, &self.cm, spec).unwrap()
    }

    fn cut(&self, r: &Region) -> tpf3_formats::parts::Change {
        splice::cut(
            &self.ws,
            &self.file,
            &self.at,
            &self.mdl,
            &self.cm,
            &[0, 1],
            r,
            &Choices::new(),
        )
        .unwrap()
    }

    /// In model space, anticlockwise from outside whether or not a node mirrors them.
    fn triangles(&self, lod: usize, of: &str) -> Vec<[V3; 3]> {
        let mut out = Vec::new();
        for m in &self.cm.lods[lod] {
            let w = &m.world;
            let up = cross([w[0], w[1], w[2]], [w[4], w[5], w[6]]);
            let mirrored = dot(up, [w[8], w[9], w[10]]) < 0.0;
            for t in m.corners().iter().flat_map(|c| c.as_chunks::<3>().0) {
                let [a, b, c] = *t;
                if m.node_path.contains(of) && (a != b || b != c) {
                    out.push(if mirrored { [a, c, b] } else { [a, b, c] });
                }
            }
        }
        out
    }
}

fn write_mod(root: &Path, id: &str, wide: f64) -> PathBuf {
    let v = root.join("content/vehicle/train").join(id);
    for d in ["msh", "mat"] {
        fs::create_dir_all(v.join(d)).unwrap();
    }
    fs::write(
        root.join("mod.json"),
        format!(r#"{{"modId":"{id}","revision":1}}"#),
    )
    .unwrap();
    let write = |name: &str, m: &RawMesh| {
        let (t, b) = m.write();
        fs::write(v.join(format!("msh/{name}.msh")), t).unwrap();
        fs::write(v.join(format!("msh/{name}.msh.blob")), b).unwrap();
    };
    write(
        "body",
        &block([-10.0, -wide, 0.0], [10.0, wide, 3.0], 7, true),
    );
    write(
        "far",
        &block([-10.0, -wide, 1.0], [10.0, wide, 4.0], 1, false),
    );
    write("axle", &block([-0.4, -0.7, 0.0], [0.4, 0.7, 0.8], 1, false));
    write("lamp", &block([0.0, -0.1, 0.0], [0.2, 0.1, 0.2], 1, false));
    fs::write(
        v.join("mat/body.mtl"),
        r#"function data() return { type = "PHYSICAL", params = { } } end"#,
    )
    .unwrap();
    let file = v.join(format!("{id}.mdl"));
    fs::write(&file, TRAIN).unwrap();
    file
}

/// Two mods: the one that is open, and a slightly wider train in another.
fn cars() -> (tempfile::TempDir, Car, Car) {
    let tmp = tempfile::tempdir().unwrap();
    let mods = tmp.path().join("mods");
    let mine = write_mod(&mods.join("mine"), "mine", 1.4);
    let other = write_mod(&mods.join("other"), "other", 1.5);
    let ws = |id: &str| {
        let mut w = Workspace::new(mods.join(id));
        w.add_mods_dir(&mods);
        w
    };
    (
        tmp,
        Car::open(ws("mine"), &mine),
        Car::open(ws("other"), &other),
    )
}

/// The front of the train, from `x` on, with room round it.
fn front(x: f64) -> Region {
    Region {
        lo: [x, -2.0, -0.5],
        hi: [11.0, 2.0, 5.0],
    }
}

fn area(t: &[[V3; 3]]) -> f64 {
    t.iter()
        .map(|t| {
            let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            dot(c, c).sqrt() / 2.0
        })
        .sum()
}

/// Edges without a triangle on their other side.
fn open_edges(t: &[[V3; 3]]) -> usize {
    let key = |p: V3| p.map(|v| (v * 2e3).round() as i64);
    let mut n: HashMap<_, i32> = HashMap::new();
    for t in t {
        for i in 0..3 {
            let (a, b) = (key(t[i]), key(t[(i + 1) % 3]));
            *n.entry((a, b)).or_default() += 1;
            *n.entry((b, a)).or_default() -= 1;
        }
    }
    n.values().filter(|v| **v > 0).count()
}

fn bounds(t: &[[V3; 3]]) -> Region {
    Region::round(t.iter().flatten()).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3 * b.abs().max(1.0)
}

/// Every triangle runs anticlockwise round its own normals.
fn faces_outwards(car: &Car, of: &str) {
    for m in car.cm.lods[0].iter().filter(|m| m.node_path.contains(of)) {
        let (p, n) = (
            m.raw.attr("position").unwrap(),
            m.raw.attr("normal").unwrap(),
        );
        for s in &m.raw.submeshes {
            let (pi, ni) = (s.get("position").unwrap(), s.get("normal").unwrap());
            for t in 0..pi.len() / 3 {
                let at = |i: usize| {
                    let v = p.get(pi[t * 3 + i] as usize).unwrap();
                    [v[0], v[1], v[2]].map(f64::from)
                };
                let v = n.get(ni[t * 3] as usize).unwrap();
                let c = cross(sub(at(1), at(0)), sub(at(2), at(0)));
                if dot(c, c) > 1e-14 {
                    let c = c.map(|v| v / dot(c, c).sqrt());
                    let along = dot(c, [v[0], v[1], v[2]].map(f64::from));
                    assert!(along > 0.99, "{} {along}", m.node_path);
                }
            }
        }
    }
}

fn spec<'a>(clip: &'a Clip, spot: Spot, cut_out: Option<f64>) -> PasteSpec<'a> {
    PasteSpec {
        clip,
        spot,
        parent: String::new(),
        lods: vec![0, 1],
        cut_out: cut_out.map(|r| (r, BTreeMap::new())),
        lights: true,
        own_gear: false,
    }
}

#[test]
fn a_piece_cut_out_and_pasted_back_closes_up_again() {
    let (_t, car, _) = cars();
    let body = car.triangles(0, "body");
    assert_eq!(open_edges(&body), 0);
    let r = front(3.3);
    let clip = car.copy(&r);
    assert_eq!(clip.cut_sides, [true, false, false, false, false, false]);
    assert!(clip.notes.is_empty(), "{:?}", clip.notes);
    // The front bogie and the lamp are whole parts, the body is a piece.
    assert_eq!(clip.whole.len(), 2);
    assert_eq!(clip.lods[0].pieces.len(), 1);
    assert_eq!(clip.lods[1].pieces.len(), 1);

    let (less, done) = car.with(car.cut(&r));
    let rest = less.triangles(0, "body");
    assert!(close(bounds(&rest).hi[0], 3.3));
    assert!(open_edges(&rest) > 0);
    // The axle is named by the metadata: its node stays, empty.
    assert!(less.triangles(0, "bogie_1").is_empty());
    assert!(less.mdl.file.src.contains("\"axle_1\""));
    assert!(!less.mdl.file.src.contains("name = \"lamp\""));
    // The lamp's light and the one at the front of the body went.
    assert_eq!(less.mdl.file.src.matches("meshId").count(), 1);
    assert!(close(bounds(&less.triangles(1, "body")).hi[0], 3.3));
    // The cut mesh leaves the values it doesn't use behind.
    let used = less.cm.lods[0][0].raw.attr("position").unwrap();
    assert!(used.data.chunks(3).all(|p| p[0] < 3.31));

    let (whole, _) = less.with(less.paste(&spec(&clip, Spot::of(&clip), None)));
    for lod in [0, 1] {
        let t = whole.triangles(lod, "body");
        assert!(close(area(&t), area(&car.triangles(lod, "body"))));
        assert_eq!(open_edges(&t), 0, "LOD {lod}");
    }
    faces_outwards(&whole, "piece");
    assert!(close(
        area(&whole.triangles(0, "")),
        area(&car.triangles(0, ""))
    ));
    // The bogie is where the metadata looks for it, with nothing left over.
    let names: Vec<String> = whole
        .mdl
        .nodes(0)
        .into_iter()
        .map(|n| n.node_path)
        .collect();
    assert!(
        names.contains(&"RootNode/bogie_1/axle_1".to_string()),
        "{names:?}"
    );
    assert_eq!(names.iter().filter(|n| n.contains("bogie_1")).count(), 2);
    // The lamp still comes on with the direction, and both lights are back.
    assert!(whole.mdl.file.src.contains("front_forward_parts_on"));
    assert_eq!(whole.mdl.file.src.matches("meshId").count(), 3);
    let lights = tpf3_formats::model_checks::light_positions(&whole.mdl);
    assert!(
        lights
            .iter()
            .any(|p| close(p[0], 9.0) && close(p[1], -0.5) && close(p[2], 2.0)),
        "{lights:?}"
    );

    // Undoing the paste, then the cut, gives the model back.
    fs::write(&car.file, &less.mdl.file.src).unwrap();
    fileops::undo(&done, &car.file.parent().unwrap().join("../backup"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&car.file).unwrap(), TRAIN);
}

#[test]
fn a_front_turned_round_makes_a_vehicle_with_two() {
    let (_t, car, _) = cars();
    let clip = car.copy(&front(5.0));
    let mut spot = Spot::of(&clip);
    spot.to[0] = -spot.to[0];
    spot.turn_deg[2] = 180.0;
    let (two, _) = car.with(car.paste(&spec(&clip, spot, Some(0.3))));
    let t = two.triangles(0, "body");
    assert_eq!(open_edges(&t), 0);
    assert!(close(area(&t), area(&car.triangles(0, "body"))));
    // The bogie that was in the way is empty, and the lamp works the other way.
    assert_eq!(two.triangles(0, "bogie_2").len(), 0);
    assert!(two.mdl.file.src.contains("front_backward_parts_on"));
    assert!(two
        .mdl
        .nodes(0)
        .iter()
        .any(|n| n.node_path == "RootNode/mine_piece/bogie_1_2"));
}

#[test]
fn the_model_can_keep_its_own_bogies() {
    let (_t, car, other) = cars();
    let clip = other.copy(&front(5.0));
    assert_eq!(clip.gear.len(), 1);
    assert!(!clip.gear_shape.is_empty());
    let through: Choices = splice::gear_parts(&car.mdl, &car.cm)
        .into_iter()
        .map(|k| (k, false))
        .collect();
    assert_eq!(through.len(), 2);
    let (new, _) = car.with(car.paste(&PasteSpec {
        cut_out: Some((0.3, through)),
        own_gear: true,
        ..spec(&clip, Spot::of(&clip), None)
    }));
    let bogies = |c: &Car| c.triangles(0, "axle").len();
    assert_eq!(bogies(&new), bogies(&car));
    assert!(!splice::gear_returns(&clip, &car.mdl));
}

#[test]
fn it_can_be_scaled_and_goes_onto_another_model() {
    let (_t, car, other) = cars();
    let clip = other.copy(&front(4.0));
    let mut spot = Spot::of(&clip);
    // From 3 m wide to 2.8.
    spot.scale = [1.0, 2.8 / 3.0, 1.0];
    let change = car.paste(&spec(&clip, spot, Some(0.3)));
    assert!(
        change.notes.iter().any(|n| n.contains("other")),
        "{:?}",
        change.notes
    );
    let (new, _) = car.with(change);
    let t = new.triangles(0, "body");
    assert_eq!(open_edges(&t), 0);
    assert!(close(area(&t), area(&car.triangles(0, "body"))));
    faces_outwards(&new, "body_piece");
    assert!(new
        .mdl
        .file
        .src
        .contains("other::/vehicle/train/other/mat/body.mtl"));
    let json = fs::read_to_string(new.ws.current.mod_json_path()).unwrap();
    assert!(json.contains("other"));

    // Twice the size sticks out of the box it was in, which grows.
    spot.scale = [2.0; 3];
    let c = new.paste(&spec(&clip, spot, None));
    let (lo, hi) = Mdl::parse(c.text).unwrap().bounding_box().unwrap();
    assert!(hi[0] > 12.9 && lo[1] < -2.9, "{lo:?} {hi:?}");
}

#[test]
fn a_wall_closes_the_cab_that_was_pasted_on() {
    let (_t, car, other) = cars();
    let clip = other.copy(&front(5.0));
    let cut = Some(0.3);
    let (car, _) = car.with(car.paste(&spec(&clip, Spot::of(&clip), cut)));
    let list = &car.cm.lods[0];
    let joins = wall::joins(list);
    assert_eq!(joins.len(), 1, "{joins:?}");
    assert!(close(joins[0], 5.03), "{joins:?}");

    let none = Choices::new();
    let s = wall::section(&car.mdl, 0, list, joins[0], &none);
    let (bottom, top) = s.usual_height().unwrap();
    let w = Wall {
        x: joins[0],
        bottom,
        top,
        inset: 0.02,
        colour: [40, 40, 45],
    };
    let change = wall::add(
        &car.ws,
        &car.file,
        &car.at,
        &car.mdl,
        &car.cm,
        0,
        &[0, 1],
        &w,
        &none,
    )
    .unwrap();
    let before = fs::read_to_string(&car.file).unwrap();
    let (new, done) = car.with(change);
    for lod in [0, 1] {
        let t = new.triangles(lod, "wall");
        // One face each way, of the body's width and height less the gap.
        let (wide, tall) = (3.0 - 0.04, top - 0.02 - bottom);
        assert!(close(area(&t), 2.0 * wide * tall), "{}", area(&t));
        let b = bounds(&t);
        assert!(close(b.lo[0], 5.02) && close(b.hi[0], 5.04), "{b:?}");
        assert!(close(b.hi[1], 1.48) && close(b.hi[2], top - 0.02), "{b:?}");
    }
    faces_outwards(&new, "wall");
    let mat = new.file.with_file_name("mat/mine_w1.mtl");
    assert!(fs::read_to_string(&mat)
        .unwrap()
        .contains("tex/mine_w1_alb.dds"));
    assert!(mat.with_file_name("tex/mine_w1_alb.dds").is_file());
    fileops::undo(&done, &new.file.parent().unwrap().join("../backup"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&new.file).unwrap(), before);
    assert!(!mat.exists());
}

#[test]
fn a_wall_follows_the_body_and_not_what_stands_out_from_it() {
    let (_t, mut car, _) = cars();
    // A body that is narrower below, open at window height, with a thin rail.
    let v = |y: f64, z: f64| [y, z];
    let side = [
        (v(1.2, 0.0), v(1.4, 1.0)),
        (v(1.4, 1.0), v(1.4, 1.5)),
        (v(1.4, 2.3), v(1.4, 3.0)),
        (v(1.4, 3.0), v(0.7, 3.8)),
        (v(0.7, 3.8), v(-0.7, 3.8)),
        (v(1.4, 1.2), v(1.6, 1.22)),
        (v(1.6, 1.22), v(1.4, 1.24)),
    ];
    let mut m = block([0.0; 3], [0.0; 3], 0, false);
    m.submeshes[0].indices.iter_mut().for_each(|i| i.1.clear());
    for way in [1.0, -1.0] {
        for (a, b) in side {
            let p = |x: f64, q: [f64; 2]| [x as f32, (q[0] * way) as f32, q[1] as f32];
            for c in [
                p(-5.0, a),
                p(5.0, a),
                p(5.0, b),
                p(-5.0, a),
                p(5.0, b),
                p(-5.0, b),
            ] {
                let ids = [
                    m.attrs[0].push(&c),
                    m.attrs[1].push(&[0.0, 0.0]),
                    m.attrs[2].push(&[0.0, 0.0, 1.0]),
                    m.attrs[3].push(&[1.0, 0.0, 0.0, 1.0]),
                ];
                for (i, id) in ids.into_iter().enumerate() {
                    m.submeshes[0].indices[i].1.push(id);
                }
            }
        }
    }
    let (t, b) = m.write();
    let f = car.file.with_file_name("msh/body.msh");
    fs::write(&f, t).unwrap();
    fs::write(f.with_extension("msh.blob"), b).unwrap();
    car = Car::open(car.ws.clone(), &car.file);
    let s = wall::section(&car.mdl, 0, &car.cm.lods[0], 0.0, &Choices::new());
    let w = Wall {
        x: 0.0,
        bottom: 1.0,
        top: 9.0,
        inset: 0.0,
        colour: [0; 3],
    };
    // The body's node is a metre up.
    let rows = wall::outline(&s, &w).unwrap();
    for [z, left, right] in &rows {
        let z = z - 1.0;
        let want = if z < 1.0 {
            1.2 + 0.2 * z
        } else if z < 3.0 {
            1.4
        } else {
            1.4 - (z - 3.0) * 0.7 / 0.8
        };
        assert!((right - want).abs() < 0.02, "{z} {right} {want}");
        assert!((left + want).abs() < 0.02, "{z} {left} {want}");
    }
    assert!(close(rows.last().unwrap()[0], 4.8), "{rows:?}");
    assert!(rows.len() < 12, "{rows:?}");
}

#[test]
fn new_files_have_short_lowercase_names() {
    let (_t, car, _) = cars();
    let named = car.file.with_file_name("BR Class-66_DBS Cargo_Copy.mdl");
    fs::rename(&car.file, &named).unwrap();
    let car = Car::open(car.ws.clone(), &named);
    let r = front(3.3);
    let clip = car.copy(&r);
    let (car, _) = car.with(car.cut(&r));
    let (_, _) = car.with(car.paste(&spec(&clip, Spot::of(&clip), None)));
    let mut names: Vec<String> = fs::read_dir(car.file.with_file_name("msh"))
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("br") && n.ends_with(".msh"))
        .collect();
    names.sort();
    let want = ["c1_0", "c1_1", "p1_0", "p1_1"].map(|n| format!("br_class_66_dbs_{n}.msh"));
    assert_eq!(names, want);
}

#[test]
fn the_cut_out_follows_a_turned_piece_and_keeps_unticked_parts() {
    let (_t, car, _) = cars();
    // A bit of the roof, from above the axles.
    let r = Region {
        lo: [-2.0, -0.5, 3.0],
        hi: [2.0, 0.5, 4.5],
    };
    let clip = car.copy(&r);
    assert_eq!(clip.cut_sides, [true, true, true, true, false, false]);
    let mut spot = Spot::of(&clip);
    spot.to[0] = 5.0;
    spot.turn_deg[2] = 30.0;
    let list = &car.cm.lods[0];
    let b = splice::cut_out_box(&clip, &spot, 0.2);
    let h = splice::hollowed(&car.mdl, 0, list, &b, &Choices::new()).unwrap();
    assert_eq!(h.meshes.len(), 1);
    let (new, _) = car.with(car.paste(&spec(&clip, spot, Some(0.2))));
    let t = new.triangles(0, "body");
    assert!(close(area(&t), area(&car.triangles(0, "body"))));

    let keep: Choices = [(list[0].key(0), false)].into();
    let h = splice::hollowed(&car.mdl, 0, list, &b, &keep).unwrap();
    assert!(h.meshes.is_empty());
}

#[test]
fn clips_are_kept_on_disk() {
    let (t, car, _) = cars();
    let clip = car.copy(&front(5.0));
    let dir = t.path().join("clips/1");
    clip.save(&dir).unwrap();
    assert_eq!(Clip::load(&dir).unwrap(), clip);
}

#[test]
fn an_empty_box_is_refused() {
    let (_t, car, _) = cars();
    let r = front(10.9);
    let e = splice::copy(&car.file, &car.mdl, &car.cm, &r, &Choices::new());
    assert!(e.is_err());
}

const FITTINGS: &str = r#"function data() return {
	version = 2,
	boundingInfo = { bbMax = { 10, 1.4, 4 }, bbMin = { -10, -1.4, 0 } },
	collider = { type = "BOX", params = { halfExtents = { 10, 1.4, 2 } }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,2,1 } },
"#;

const META: &str = r#"	metadata = {
		extent = { bbMax = { 10.5, 1.4, 4 }, bbMin = { -10.5, -1.4, 0 } },
		railVehicle = { config = { axles = { "axle_1", "axle_2" }, fakeBogies = {
			{ { group = "RootNode", position = 7, offset = 0 }, { group = "RootNode", position = -7, offset = 0.5 } }, { },
		} } },
		roadVehicle = { configs = { { fakeBogies = { { { group = "RootNode", position = 6, offset = 0 } } } } } },
		seatProvider = { seats = {
			{ group = "body", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 5,1,1,1 } },
			{ group = "RootNode", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0.5,1,1,1 } },
			{ group = "RootNode", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -5,1,1,1 } },
		} },
		particleSystem = { emitters = { { child = "body", position = { 6, 0, 3 } } } },
		cameraConfig = { positions = { { group = "lamp", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 1,0,1,1 } } } },
"#;

/// The train with more fixed places in its metadata.
fn fitted(car: &Car) -> Car {
    let text = TRAIN
        .replacen(&TRAIN[..TRAIN.find("\tlods").unwrap()], FITTINGS, 1)
        .replacen(
            &TRAIN[TRAIN.find("\tmetadata").unwrap()..TRAIN.find("\t\tlightSource").unwrap()],
            META,
            1,
        );
    fs::write(&car.file, text).unwrap();
    Car::open(car.ws.clone(), &car.file)
}

fn shortened(
    car: &Car,
    from: f64,
    to: f64,
    choices: &Choices,
) -> Result<tpf3_formats::parts::Change, String> {
    let section = Section { from, to };
    shorten::shorten(
        &car.ws, &car.file, &car.at, &car.mdl, &car.cm, &section, choices,
    )
}

/// The only edges without a neighbour are those of the two cut ends, and both run
/// along the same outline, 2.8 m wide and 3 m high. Their corners needn't match.
fn assert_ends_meet(t: &[[V3; 3]], x: f64) {
    let (mut behind, mut ahead) = (0.0, 0.0);
    for t in t {
        for i in 0..3 {
            let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
            if near(a[0], x) && near(b[0], x) && !near(c[0], x) {
                let d = sub(b, a);
                *(if c[0] < x { &mut behind } else { &mut ahead }) += dot(d, d).sqrt();
            }
        }
    }
    assert!(near(behind, 11.6) && near(ahead, 11.6), "{behind} {ahead}");
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 2e-3
}

#[test]
fn a_shortened_train_closes_up_and_its_bogies_follow() {
    let (_t, car, _) = cars();
    let car = fitted(&car);
    let c = shortened(&car, -1.0, 3.0, &Choices::new()).unwrap();
    assert!(c.what.ends_with("4.00 m shorter"), "{}", c.what);
    let (new, _) = car.with(c.clone());
    for (lod, of) in [(0, "body"), (1, "body_lod1")] {
        let body = new.triangles(lod, of);
        assert_ends_meet(&body, 1.0);
        let b = bounds(&body);
        assert!(near(b.lo[0], -8.0) && near(b.hi[0], 8.0), "{b:?}");
        // A box of 20 m that is 16 m long now: sides, roof and floor lose a fifth.
        let ends = 2.0 * 2.8 * 3.0;
        let was = area(&car.triangles(lod, of)) - ends;
        assert!(close(area(&body) - ends, was * 0.8), "LOD {lod}");
    }
    faces_outwards(&new, "body");
    // Bogies and the lamp move by their nodes and keep their meshes.
    for (name, x) in [("bogie_1", 5.0), ("bogie_2", -5.0), ("lamp", 8.0)] {
        let b = bounds(&new.triangles(0, name));
        assert!(near(b.center()[0], x), "{name} {b:?}");
    }
    let text = &new.mdl.file.src;
    assert_eq!(text.matches("msh/axle.msh").count(), 2);
    assert!(text.contains("msh/lamp.msh"));
    let sc = tpf3_formats::scene::build(
        &new.ws,
        &ModelLocation::find(&new.ws, &new.file),
        &new.mdl,
        0,
    );
    let o = &sc.overlays;
    let (lo, hi) = o.bounding_box.unwrap();
    assert_eq!((lo[0], hi[0]), (-8.0, 8.0));
    let (at, half) = o.collider.unwrap();
    assert_eq!((at[12], half[0]), (0.0, 8.0));
    let xs: Vec<f32> = o.seats.iter().map(|s| s.0[12]).collect();
    assert_eq!(xs, [3.0, -3.0]);
    let xs: Vec<f32> = o.light_sources.iter().map(|s| s[12]).collect();
    assert!(near(xs[0].into(), 7.9) && xs[1..] == [7.0, -7.0], "{xs:?}");
    assert_eq!(o.particles[0], [4.0, 0.0, 4.0]);
    let bogies: Vec<[f32; 2]> = o
        .fake_bogies
        .iter()
        .map(|(p, pivot)| [p[0], pivot[0]])
        .collect();
    assert_eq!(bogies, [[5.0, 5.0], [-5.0, -4.5]]);
    assert!(text.contains("position = 4, offset = 0"));
    // The camera sits on the lamp, which moved: its own place is as it was.
    assert!(text.contains("0,0,1,0, 1,0,1,1"));
    assert!(text.contains("bbMax = { 8.5, 1.4, 4 }"), "{text}");
    assert!(
        c.notes.iter().any(|n| n.contains("1 seat ")),
        "{:?}",
        c.notes
    );
}

#[test]
fn a_part_that_is_not_ticked_stays_whole_when_shortening() {
    let (_t, car, _) = cars();
    let keep: Choices = car.cm.lods[0]
        .iter()
        .filter(|m| m.node_path.contains("body"))
        .map(|m| (m.key(0), false))
        .collect();
    // In LOD 0 the body stays, in the other it is cut.
    let (new, _) = car.with(shortened(&car, 1.0, 3.0, &keep).unwrap());
    let b = bounds(&new.triangles(0, "body"));
    assert!(near(b.hi[0] - b.lo[0], 20.0), "{b:?}");
    let b = bounds(&new.triangles(1, "body"));
    assert!(near(b.hi[0] - b.lo[0], 18.0), "{b:?}");
}

#[test]
fn a_section_with_a_bogie_or_an_end_in_it_is_refused() {
    let (_t, car, _) = cars();
    let e = shortened(&car, 5.0, 7.0, &Choices::new()).unwrap_err();
    assert!(e.contains("axle_1"), "{e}");
    let e = shortened(&car, 8.0, 12.0, &Choices::new()).unwrap_err();
    assert!(e.contains("both ends"), "{e}");
    let e = shortened(&car, 1.0, 1.0, &Choices::new()).unwrap_err();
    assert!(e.contains("no length"), "{e}");
}

/// The train with its body and bogies in a group of their own, as many mods have it.
fn grouped(car: &Car) -> Car {
    let text = TRAIN
        .replacen(
            r#"{ name = "body", mesh"#,
            r#"{ name = "GRP_car", children = { { name = "body", mesh"#,
            1,
        )
        .replacen(
            "\t\t} }, visibleFrom = 0",
            "\t\t} } } }, visibleFrom = 0",
            1,
        );
    fs::write(&car.file, text).unwrap();
    Car::open(car.ws.clone(), &car.file)
}

#[test]
fn a_piece_hangs_on_the_body_that_goes_with_the_bogies() {
    let (_t, car, other) = cars();
    // With the bogies on the vehicle itself everything goes together.
    assert_eq!(ride::host(&car.mdl, 0, &car.cm.lods[0], 8.0, 12.0), "");
    assert!(!ride::may_be_loose(&car.mdl));

    let car = grouped(&car);
    assert_eq!(
        ride::host(&car.mdl, 0, &car.cm.lods[0], 8.0, 12.0),
        "GRP_car"
    );
    assert_eq!(ride::usual_host(&car.mdl), "GRP_car");
    assert!(ride::loose(&car.mdl, &car.cm.lods).is_empty());

    // Pasted onto the vehicle itself, it is found, and hung on the body where it is.
    let clip = other.copy(&front(8.5));
    let (new, _) = car.with(car.paste(&spec(&clip, Spot::of(&clip), Some(0.1))));
    let found = ride::loose(&new.mdl, &new.cm.lods);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].body_name, "GRP_car");
    assert_eq!(found[0].name, "other_piece");
    let was = bounds(&new.triangles(0, "other_piece"));
    let report = tpf3_formats::validate::validate(&new.ws);
    let repairs: Vec<_> = report.issues.iter().filter_map(|i| i.repair).collect();
    assert!(repairs.contains(&Repair::Loose), "{:?}", report.issues);
    let text = ride::attach(&new.mdl, &found).unwrap().unwrap().file.src;
    fs::write(&new.file, text).unwrap();
    let mended = Car::open(new.ws.clone(), &new.file);
    assert!(ride::loose(&mended.mdl, &mended.cm.lods).is_empty());
    let is = bounds(&mended.triangles(0, "GRP_car/other_piece"));
    for k in 0..3 {
        assert!(near(was.lo[k], is.lo[k]) && near(was.hi[k], is.hi[k]));
    }
}

/// The grouped train with a sliding door in an opening on its left side, two panes in
/// one mesh, and a seat that is on the bogie at the back by its number.
fn with_door(car: &Car) -> Car {
    let car = grouped(car);
    let dir = car.file.parent().unwrap();
    let write = |name: &str, m: &RawMesh| {
        let (t, b) = m.write();
        fs::write(dir.join(format!("msh/{name}.msh")), t).unwrap();
        fs::write(dir.join(format!("msh/{name}.msh.blob")), b).unwrap();
    };
    write(
        "door",
        &block([-0.4, -0.02, 0.0], [0.4, 0.02, 1.9], 1, false),
    );
    // Two of three strips, so that the panes don't touch.
    let mut panes = block([-1.5, -0.01, 0.0], [1.5, 0.01, 0.6], 3, false);
    for (_, ix) in &mut panes.submeshes[0].indices {
        ix.drain(24..48);
    }
    write("panes", &panes);
    let text = fs::read_to_string(&car.file)
        .unwrap()
        .replacen(
            r#"{ name = "bogie_1""#,
            r#"{ name = "doors", children = { { name = "door_a", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 3,1.39,1.05,1 },
				animations = { open_doors_left = { type = "FILE_REF", params = { id = "::/a.ani" } } },
				children = { { name = "door_leaf", mesh = "msh/door.msh", materials = { "mat/body.mtl" } } } } } },
			{ name = "panes", mesh = "msh/panes.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -3,1.4,2,1 } },
			{ name = "bogie_1""#,
            1,
        )
        .replacen(
            "\t\tlightSourceList",
            r#"		transportVehicle = { entrances = { { path = { 3, 5, 3, 0 } } } },
		seatProvider = { seats = { { group = 10, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,1,1 } } } },
		lightSourceList"#,
            1,
        );
    fs::write(&car.file, text).unwrap();
    let car = Car::open(car.ws.clone(), &car.file);
    let nodes = car.mdl.nodes(0);
    assert!(nodes[10].node_path.ends_with("/bogie_2"), "{nodes:#?}");
    // The opening, through the side only.
    let hole = Region {
        lo: [2.6, 1.3, 1.05],
        hi: [3.4, 1.5, 2.95],
    };
    let keep: Choices = car.cm.lods[0]
        .iter()
        .filter(|m| !m.node_path.ends_with("/body"))
        .map(|m| (m.key(0), false))
        .collect();
    let c = splice::cut(
        &car.ws,
        &car.file,
        &car.at,
        &car.mdl,
        &car.cm,
        &[0],
        &hole,
        &keep,
    );
    car.with(c.unwrap()).0
}

/// Take hold of what the middle of the first triangle of `part` near `x` is on.
fn hold(car: &Car, part: &str, x: f64) -> Held {
    let list = &car.cm.lods[0];
    let m = list.iter().find(|m| m.node_path.ends_with(part)).unwrap();
    let tris = m.corners()[0].as_chunks::<3>().0;
    let middle = |t: &[V3; 3]| [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
    let far = |t: &[V3; 3]| (middle(t)[0] - x).abs();
    let i = (0..tris.len())
        .min_by(|a, b| far(&tris[*a]).total_cmp(&far(&tris[*b])))
        .unwrap();
    place::hold(&car.mdl, list, m.node, 0, i, middle(&tris[i])).unwrap()
}

fn put(car: &Car, held: &[Held], p: &Placing) -> Result<tpf3_formats::parts::Change, String> {
    place::place(&car.ws, &car.file, &car.at, &car.mdl, &car.cm, held, p)
}

fn by(x: f64) -> Placing {
    Placing {
        by: [x, 0.0, 0.0],
        turn: 0.0,
        copy: false,
        swap: Some(0.05),
        along: Choices::new(),
    }
}

/// The side of the body between two places along it.
fn side_area(car: &Car, y: f64, from: f64, to: f64) -> f64 {
    let r = Region {
        lo: [from, y - 0.05, -1.0],
        hi: [to, y + 0.05, 5.0],
    };
    let keep: Choices = car.cm.lods[0]
        .iter()
        .map(|m| (m.key(0), m.node_path.ends_with("/body")))
        .collect();
    let s = splice::survey(&car.cm.lods[0], &r, &keep);
    let t: Vec<[V3; 3]> = s
        .triangles
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| t.map(|p| p.map(f64::from)))
        .collect();
    let flat = |t: &&[V3; 3]| t.iter().all(|p| (p[1] - y).abs() < 1e-3);
    area(&t.iter().filter(flat).copied().collect::<Vec<_>>())
}

#[test]
fn a_door_takes_its_opening_along_and_leaves_none() {
    let (_t, car, _) = cars();
    let car = with_door(&car);
    let door = hold(&car, "door_leaf", 3.0);
    assert_eq!((door.grip, door.kind), (Grip::Part, Kind::Doors));
    assert_eq!(
        leaf(&car.mdl.nodes(0)[door.node.unwrap()].node_path),
        "door_a"
    );
    let whole = 3.0 * 2.0;
    let opening = 0.8 * 1.9;
    let body = car.triangles(0, "/body");
    assert!(close(side_area(&car, 1.4, 2.0, 4.0), whole - opening));
    // Far away, and by less than its own length.
    for x in [-3.0 - 1.0, 0.3, -0.5] {
        let (new, _) = car.with(put(&car, std::slice::from_ref(&door), &by(x)).unwrap());
        let at = 3.0 + x;
        assert!(
            close(side_area(&new, 1.4, at - 1.0, at + 1.0), whole - opening),
            "{x}"
        );
        if x < -2.0 {
            assert!(close(side_area(&new, 1.4, 2.0, 4.0), whole));
        }
        let now = new.triangles(0, "/body");
        assert!(close(area(&now), area(&body)));
        faces_outwards(&new, "/body");
        let b = bounds(&new.triangles(0, "door_leaf"));
        assert!(near(b.lo[0], at - 0.4) && near(b.lo[2], 1.05), "{b:?}");
        let src = &new.mdl.file.src;
        assert!(src.contains("open_doors_left") && src.contains("group = 10"));
        let p = format!("path = {{ {at}, 5, {at}, 0 }}");
        assert!(src.contains(&p), "{p}");
        // Back to how it was, for the next one.
        fs::write(&car.file, &car.mdl.file.src).unwrap();
    }
    assert!(put(
        &car,
        &[door],
        &Placing {
            by: [0.0; 3],
            ..by(0.0)
        }
    )
    .is_err());
}

#[test]
fn a_door_goes_to_the_other_side_and_opens_there() {
    let (_t, car, _) = cars();
    let car = with_door(&car);
    let door = hold(&car, "door_leaf", 3.0);
    let y = door.region.center()[1];
    let p = Placing {
        by: [0.0, -2.0 * y, 0.0],
        turn: 180.0,
        ..by(0.0)
    };
    let (new, _) = car.with(put(&car, std::slice::from_ref(&door), &p).unwrap());
    assert!(new.mdl.file.src.contains("open_doors_right"));
    assert!(close(side_area(&new, 1.4, 2.0, 4.0), 6.0));
    assert!(close(side_area(&new, -1.4, 2.0, 4.0), 6.0 - 0.8 * 1.9));
    faces_outwards(&new, "/body");

    // A copy leaves the first one and its opening.
    fs::write(&car.file, &car.mdl.file.src).unwrap();
    let p = Placing { copy: true, ..p };
    let (new, _) = car.with(put(&car, &[door], &p).unwrap());
    let src = &new.mdl.file.src;
    assert!(src.contains("open_doors_right") && src.contains("open_doors_left"));
    for y in [1.4, -1.4] {
        assert!(close(side_area(&new, y, 2.0, 4.0), 6.0 - 0.8 * 1.9), "{y}");
    }
    assert_eq!(new.triangles(0, "door_a").len(), 24);
    // The seat is still on its bogie, which has a new number.
    let nodes = new.mdl.nodes(0);
    let at = nodes
        .iter()
        .position(|n| n.node_path.ends_with("/bogie_2"))
        .unwrap();
    assert_eq!(at, 12);
    assert!(src.contains("group = 12"));
}

#[test]
fn one_pane_of_a_mesh_moves_and_the_other_stays() {
    let (_t, car, _) = cars();
    let car = with_door(&car);
    let pane = hold(&car, "/panes", -4.0);
    assert_eq!(pane.grip, Grip::Piece);
    let b = bounds(&car.triangles(0, "/panes"));
    let p = Placing {
        swap: None,
        ..by(-3.0)
    };
    let (new, _) = car.with(put(&car, std::slice::from_ref(&pane), &p).unwrap());
    let now = new.triangles(0, "/panes");
    assert!(close(area(&now), area(&car.triangles(0, "/panes"))));
    let n = bounds(&now);
    assert!(
        near(n.lo[0], b.lo[0] - 3.0) && near(n.hi[0], b.hi[0]),
        "{n:?}"
    );
    assert!(close(
        area(&new.triangles(0, "/body")),
        area(&car.triangles(0, "/body"))
    ));

    fs::write(&car.file, &car.mdl.file.src).unwrap();
    let p = Placing { copy: true, ..p };
    let (new, _) = car.with(put(&car, &[pane], &p).unwrap());
    let (was, now) = (car.triangles(0, "/panes"), new.triangles(0, "/panes"));
    assert!(close(area(&now), area(&was) * 1.5));
}

#[test]
fn a_bogie_moves_and_a_copy_of_it_turns_its_wheels() {
    let (_t, car, _) = cars();
    let car = with_door(&car);
    let bogie = hold(&car, "axle_1", 7.0);
    assert_eq!((bogie.grip, bogie.kind), (Grip::Part, Kind::Bogies));
    let p = Placing {
        swap: None,
        ..by(-1.0)
    };
    let (new, _) = car.with(put(&car, std::slice::from_ref(&bogie), &p).unwrap());
    let b = bounds(&new.triangles(0, "axle_1"));
    assert!(near(b.lo[0], 5.6) && near(b.hi[0], 6.4), "{b:?}");

    fs::write(&car.file, &car.mdl.file.src).unwrap();
    let p = Placing {
        copy: true,
        ..by(-7.0)
    };
    let (new, _) = car.with(put(&car, &[bogie], &Placing { swap: None, ..p }).unwrap());
    assert!(new
        .mdl
        .file
        .src
        .contains(r#"axles = { "axle_1", "axle_2", "axle_1_2" }"#));
}

/// A wheel with its origin in the middle.
fn wheel() -> RawMesh {
    let mut m = block([-0.45, -0.12, -0.45], [0.45, 0.12, 0.45], 8, false);
    // Round it off: the strips' top and bottom follow the circle.
    for p in m.attrs[0].data.as_chunks_mut::<3>().0 {
        let h = (0.45f32 * 0.45 - p[0] * p[0]).max(0.0).sqrt();
        p[2] = h * p[2].signum();
    }
    m
}

const BUS: &str = r#"function data() return {
	version = 2,
	boundingInfo = { bbMax = { 10, 1.5, 4 }, bbMin = { -10, -1.5, 0 } },
	lods = {
		{ node = { name = "RootNode", children = {
			{ name = "body", mesh = "msh/far.msh", materials = { "mat/body.mtl" } },
			{ name = "w1_lft", mesh = "msh/wheel.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 7,1,0.45,1 } },
			{ name = "w1_rgt", mesh = "msh/wheel.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 7,-1,0.45,1 } },
			{ name = "w2", mesh = "msh/wheel.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -6,0,0.45,1 } },
			{ name = "door_X", mesh = "msh/lamp.msh", materials = { "mat/body.mtl" }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, X,-1.4,2,1 },
				animations = {
					OPEN = { type = "FILE_REF", params = { id = "::/open.ani" } },
					CLOSE = { type = "FILE_REF", params = { id = "::/close.ani" } },
				} },
		} }, visibleFrom = 0, visibleTo = 900 },
	},
	metadata = {
		roadVehicle = { config = { axles = { "w2" }, fakeBogies = { { { group = "RootNode", offset = 0, position = 0 } } }, steeringParts = { }, wheels = { "w1_lft", "w1_rgt" } } },
	},
} end"#;

fn bus(car: &Car, x: &str, side: &str) -> Car {
    let (t, b) = wheel().write();
    let msh = car.file.parent().unwrap().join("msh/wheel.msh");
    fs::write(&msh, t).unwrap();
    fs::write(msh.with_extension("msh.blob"), b).unwrap();
    let text = BUS
        .replace("OPEN", &format!("open_{side}"))
        .replace("CLOSE", &format!("close_{side}"))
        .replace('X', x);
    fs::write(&car.file, text).unwrap();
    Car::open(car.ws.clone(), &car.file)
}

fn names_in(car: &Car, key: &str) -> Vec<String> {
    let meta = car.mdl.table().get_table("metadata").unwrap();
    let config = meta.get_table("roadVehicle").unwrap();
    let list = config.get_table("config").unwrap().get_table(key).unwrap();
    list.array()
        .map(|n| n.as_str().unwrap().to_string())
        .collect()
}

fn events_of(car: &Car, part: &str) -> Vec<String> {
    let nodes = car.mdl.nodes(0);
    let n = nodes.iter().find(|n| leaf(&n.node_path) == part).unwrap();
    let mut all: Vec<String> = n.animations.iter().map(|a| a.0.clone()).collect();
    all.sort();
    all
}

#[test]
fn a_spliced_bus_keeps_its_wheels_turning_and_its_doors_opening() {
    let (_t, car, other) = cars();
    let car = bus(&car, "2", "all_doors");
    let other = bus(&other, "5", "doors_right");
    let clean = tpf3_formats::validate::validate(&car.ws);
    let repairs = |r: &tpf3_formats::validate::Report| -> Vec<Repair> {
        let all = r.issues.iter().filter_map(|i| i.repair);
        all.filter(|r| matches!(r, Repair::Wheels | Repair::Doors))
            .collect()
    };
    assert_eq!(repairs(&clean), []);

    // The other's front, with its own wheels and door.
    let clip = other.copy(&front(4.0));
    let mut s = spec(&clip, Spot::of(&clip), Some(0.1));
    s.lods = vec![0];
    let (new, _) = car.with(car.paste(&s));
    let paths: Vec<String> = new
        .mdl
        .nodes(0)
        .iter()
        .map(|n| n.node_path.clone())
        .collect();
    // The cut took the old front wheels, so the new ones have their names and places.
    assert_eq!(names_in(&new, "wheels"), ["w1_lft", "w1_rgt"], "{paths:?}");
    assert!(new
        .mdl
        .placed_nodes(0)
        .iter()
        .any(|n| n.node_path == "RootNode/w1_lft"));
    let both = [
        "close_doors_left",
        "close_doors_right",
        "open_doors_left",
        "open_doors_right",
    ];
    assert_eq!(events_of(&new, "door_2"), both);
    assert_eq!(
        events_of(&new, "door_5"),
        ["close_doors_right", "open_doors_right"]
    );

    // Pasted beside the old ones they get names of their own, which are listed, and
    // don't hang on the piece, or the game would take that for a bogie.
    s.cut_out = None;
    fs::write(&car.file, &car.mdl.file.src).unwrap();
    let (new, _) = car.with(car.paste(&s));
    assert_eq!(
        names_in(&new, "wheels"),
        ["w1_lft", "w1_rgt", "w1_lft_2", "w1_rgt_2"]
    );
    let there = |c: &Car, p: &str| c.mdl.placed_nodes(0).iter().any(|n| n.node_path == p);
    assert!(there(&new, "RootNode/w1_lft_2"));

    // As it came out before: not listed, on the piece, and the doors of both sorts.
    let was = bounds(&new.triangles(0, "RootNode/w1_lft_2"));
    let broken = fs::read_to_string(&new.file)
        .unwrap()
        .replace(r#", "w1_lft_2", "w1_rgt_2""#, "")
        .replacen("open_doors_left", "open_all_doors", 1)
        .replacen("close_doors_left", "close_all_doors", 1);
    let cut = |text: String, event: &str| {
        // Take out the first `event = { … } },`.
        let a = text.find(event).unwrap();
        let b = a + text[a..].find("} }").unwrap() + 3;
        format!("{}{}", &text[..a], text[b..].trim_start_matches(','))
    };
    let broken = cut(cut(broken, "open_doors_right"), "close_doors_right");
    fs::write(&new.file, broken).unwrap();
    let new = Car::open(new.ws.clone(), &new.file);
    assert_eq!(
        events_of(&new, "door_2"),
        ["close_all_doors", "open_all_doors"]
    );
    let report = tpf3_formats::validate::validate(&new.ws);
    let mut found = repairs(&report);
    found.sort_by_key(|r| *r == Repair::Doors);
    assert_eq!(
        found,
        [Repair::Wheels, Repair::Doors],
        "{:#?}",
        report.issues
    );
    for r in found {
        let opts = tpf3_formats::write::CommitOptions {
            allow_overwrite: true,
            backup_dir: None,
            protected: Vec::new(),
        };
        r.plan(&new.ws).unwrap().commit(&opts).unwrap();
    }
    let mended = Car::open(new.ws.clone(), &new.file);
    assert_eq!(repairs(&tpf3_formats::validate::validate(&new.ws)), []);
    assert_eq!(names_in(&mended, "wheels").len(), 4);
    assert_eq!(names_in(&mended, "axles"), ["w2"]);
    assert_eq!(events_of(&mended, "door_2"), both);
    let is = bounds(&mended.triangles(0, "RootNode/w1_lft_2"));
    assert!((0..3).all(|k| near(was.lo[k], is.lo[k]) && near(was.hi[k], is.hi[k])));
}

/// As a bus came back from another program: wheels renamed in one LOD, their nodes
/// emptied in the next, and a door without its animations close up.
#[test]
fn lost_wheel_names_and_door_animations_are_found_and_put_back() {
    let (_t, car, _) = cars();
    let car = bus(&car, "2", "doors_right");
    let text = car.mdl.file.src.clone();
    let a = text.find("\t\t{ node").unwrap();
    let b = a + text[a..].find("visibleTo = 900 },").unwrap() + "visibleTo = 900 },".len();
    let (near, far) = (text[a..b].to_string(), text[a..b].to_string());
    let from = near.find("animations").unwrap();
    let to = near.rfind("} },\n\t\t} }").unwrap();
    let near = format!("{}{}", &near[..from], &near[to + 2..])
        .replace("w1_lft", "w1_lft_ported")
        .replace("w1_rgt", "w1_rgt_ported");
    let mesh = r#"mesh = "msh/wheel.msh", materials = { "mat/body.mtl" },"#;
    let far = far.replacen(
        &format!(r#"name = "w1_lft", {mesh}"#),
        &format!(r#"name = "w1_lft", children = {{ {{ name = "w1_lft_2", {mesh} }} }},"#),
        1,
    );
    let broken = text.replace(&text[a..b], &format!("{near}\n{far}"));
    fs::write(&car.file, broken).unwrap();
    let broken = Car::open(car.ws.clone(), &car.file);
    assert!(events_of(&broken, "door_2").is_empty());
    let report = tpf3_formats::validate::validate(&car.ws);
    let found: Vec<Repair> = report.issues.iter().filter_map(|i| i.repair).collect();
    for r in [Repair::Wheels, Repair::Doors] {
        assert!(found.contains(&r), "{:#?}", report.issues);
        let opts = tpf3_formats::write::CommitOptions {
            allow_overwrite: true,
            backup_dir: None,
            protected: Vec::new(),
        };
        r.plan(&car.ws).unwrap().commit(&opts).unwrap();
    }
    let new = Car::open(car.ws.clone(), &car.file);
    for lod in 0..2 {
        let drawn: Vec<String> = new
            .mdl
            .placed_nodes(lod)
            .iter()
            .map(|n| n.node_path.clone())
            .collect();
        assert_eq!(
            drawn,
            ["body", "w1_lft", "w1_rgt", "w2", "door_2"].map(|n| format!("RootNode/{n}"))
        );
    }
    assert_eq!(
        events_of(&new, "door_2"),
        ["close_doors_right", "open_doors_right"]
    );
}
