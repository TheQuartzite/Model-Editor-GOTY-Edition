//! Lights set up on a part while it is added, on small mods in a temp folder.

use std::fs;
use std::path::{Path, PathBuf};

use tpf3_formats::asset_lights;
use tpf3_formats::fileops;
use tpf3_formats::lamps::{self, Face, Lamp, LampKind, Look};
use tpf3_formats::mdl::{Mdl, IDENTITY};
use tpf3_formats::msh::{RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::parts::{self, AddSpec, Copy, SourceModel};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::scene::{self, LightKind, ModelLocation};
use tpf3_formats::workspace::Workspace;

const CLUSTER: &str = r#"function data() return {
	version = 2,
	lods = { { node = { name = "RootNode", children = {
		{ name = "bmac", mesh = "msh/bmac.msh", materials = { "mat/grey.mtl", "mat/red.mtl" },
			transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0.7,1.2,1 } },
	} }, visibleFrom = 0, visibleTo = 500 } },
	metadata = { },
} end"#;

fn loco(reversible: bool) -> String {
    format!(
        r#"function data() return {{
	version = 2,
	boundingInfo = {{ bbMax = {{ 9, 1.4, 3.8 }}, bbMin = {{ -9, -1.4, 0 }} }},
	lods = {{
		{{ node = {{ name = "RootNode", children = {{ {{ name = "body" }} }} }}, visibleFrom = 0, visibleTo = 200 }},
		{{ node = {{ name = "RootNode" }}, visibleFrom = 200, visibleTo = 900 }},
	}},
	metadata = {{
		railVehicle = {{ }},
		transportVehicle = {{ carrier = "RAIL", reversible = {reversible} }},
	}},
}} end"#
    )
}

/// A 40 x 20 cm plate facing +X. On it a round lens 10 cm across at y = 0.1 (material
/// 1), another at y = -0.1 (material 2), each 1 cm proud, and a square one between.
fn cluster_mesh() -> (String, Vec<u8>) {
    let mut pos = RawAttr::new("position", 3);
    let mut uv = RawAttr::new("uv0", 2);
    let mut lists = [Vec::new(), Vec::new()];
    let quad = |pos: &mut RawAttr, y: f32, w: f32, h: f32, x: f32, list: &mut Vec<u32>| {
        let c = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
            .map(|[a, b]: [f32; 2]| pos.push(&[x, y + a * w / 2.0, b * h / 2.0]));
        for i in [0, 1, 2, 0, 2, 3] {
            list.push(c[i]);
        }
    };
    quad(&mut pos, 0.0, 0.4, 0.2, 0.0, &mut lists[0]);
    quad(&mut pos, 0.0, 0.05, 0.05, 0.01, &mut lists[0]);
    for (k, y) in [(0, 0.1f32), (1, -0.1)] {
        let mid = pos.push(&[0.01, y, 0.0]);
        let ring: Vec<u32> = (0..16)
            .map(|i| {
                let (s, c) = (i as f32 / 16.0 * std::f32::consts::TAU).sin_cos();
                pos.push(&[0.01, y + 0.05 * c, 0.05 * s])
            })
            .collect();
        for i in 0..16 {
            lists[k].extend([mid, ring[i], ring[(i + 1) % 16]]);
        }
    }
    uv.push(&[0.5, 0.5]);
    RawMesh {
        attrs: vec![pos, uv],
        submeshes: lists
            .into_iter()
            .map(|l| RawSubMesh {
                indices: vec![("uv0".into(), vec![0; l.len()]), ("position".into(), l)],
                extra: Vec::new(),
            })
            .collect(),
        extra: Vec::new(),
    }
    .write()
}

struct Setup {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    ws: Workspace,
    file: PathBuf,
    at: Resolved,
}

fn setup(reversible: bool) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_loco");
    let dir = root.join("content/vehicle/train/loco");
    fs::create_dir_all(dir.join("msh")).unwrap();
    fs::create_dir_all(dir.join("mat")).unwrap();
    fs::write(root.join("mod.json"), r#"{"modId":"my_loco","revision":1}"#).unwrap();
    let (src, blob) = cluster_mesh();
    fs::write(dir.join("msh/bmac.msh"), src).unwrap();
    fs::write(dir.join("msh/bmac.msh.blob"), blob).unwrap();
    for (n, c) in [("grey", [120, 120, 120]), ("red", [170, 20, 20])] {
        let img = tpf3_formats::texture::Rgba {
            width: 1,
            height: 1,
            pixels: vec![c[0], c[1], c[2], 255],
        };
        fs::write(
            dir.join(format!("mat/{n}.tga")),
            tpf3_formats::texture::encode_tga(&img),
        )
        .unwrap();
        fs::write(
            dir.join(format!("mat/{n}.mtl")),
            format!(
                r#"function data() return {{ type = "PHYSICAL", params = {{ map_albedo = {{
                fragmentSamplers = {{ albedoTex = {{ fileName = "{n}.tga", type = "TWOD" }} }} }} }} }} end"#
            ),
        )
        .unwrap();
    }
    fs::write(dir.join("cluster.mdl"), CLUSTER).unwrap();
    fs::write(dir.join("loco.mdl"), loco(reversible)).unwrap();
    let file = dir.join("loco.mdl");
    let ws = workspace(&root);
    Setup {
        _tmp: tmp,
        at: Resolved {
            scope: Scope::Current,
            content_path: "vehicle/train/loco/loco.mdl".into(),
        },
        root,
        ws,
        file,
    }
}

fn workspace(root: &Path) -> Workspace {
    Workspace::new(root)
}

fn index(m: &Mdl, name: &str) -> usize {
    m.nodes(0)
        .iter()
        .position(|n| n.node_path.ends_with(name))
        .unwrap()
}

/// The cluster drawn head on, and the lamps found on it.
fn look_at(s: &Setup) -> (PathBuf, Resolved, Mdl, lamps::Picture, Vec<Lamp>) {
    let file = s.file.with_file_name("cluster.mdl");
    let at = Resolved {
        content_path: "vehicle/train/loco/cluster.mdl".into(),
        ..s.at.clone()
    };
    let mdl = Mdl::parse(CLUSTER).unwrap();
    let from = SourceModel {
        file: &file,
        at: &at,
        mdl: &mdl,
    };
    let (p, l) =
        lamps::picture(&s.ws, &from, &[index(&mdl, "bmac")], true, Face::Front, 400).unwrap();
    (file, at, mdl, p, l)
}

#[test]
fn finds_the_round_lenses_and_tells_red_from_white() {
    let s = setup(true);
    let (_, _, _, pic, found) = look_at(&s);
    assert_eq!(found.len(), 2, "{found:?}");
    // Looking at the front, +Y is on the right; the part sits at y 0.7, z 1.2.
    let near = |l: &Lamp, y: f32| {
        (l.at[0] - y).abs() < 1e-3 && (l.at[1] - 1.2).abs() < 1e-3 && (l.radius - 0.05).abs() < 1e-3
    };
    assert!(near(&found[0], 0.6) && near(&found[1], 0.8), "{found:?}");
    assert_eq!(found[0].kind, LampKind::Taillight);
    assert_eq!(found[1].kind, LampKind::Headlight);
    // Its disc lies just before the lens and faces out.
    let d = lamps::shape(&pic, &found[1]);
    assert!(d.iter().all(|p| (p[0] - 0.014).abs() < 1e-4), "{d:?}");
    let [a, b, c] = [d[0], d[1], d[2]];
    let out = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
    assert!(out > 0.0);
}

#[test]
fn lights_come_along_and_follow_the_driving_direction() {
    let s = setup(true);
    let (file, at, mdl, pic, found) = look_at(&s);
    let from = SourceModel {
        file: &file,
        at: &at,
        mdl: &mdl,
    };
    let node = index(&mdl, "bmac");
    let g = parts::geometry(&s.ws, &from, 0, &[node], true);
    let place = parts::placement(g.center(), [9.0, 0.9, 1.5], [0.0; 3], 1.0);
    let copy = |end: bool| Copy {
        place: if end {
            parts::other_place(&place, g.center(), true, false, false)
        } else {
            place
        },
        parent: String::new(),
        other_end: end,
        other_side: false,
        always_shown: false,
    };
    let copies = vec![copy(false), copy(true)];
    let src = fs::read_to_string(&s.file).unwrap();
    let m = Mdl::parse(src.clone()).unwrap();
    let spec = AddSpec {
        from,
        nodes: vec![node],
        with_children: true,
        lods: vec![0],
        copies: copies.clone(),
        lights: true,
    };
    let c = parts::add_parts(&s.ws, &s.at, &m, &spec).unwrap();
    assert_eq!(c.tops, ["bmac", "bmac_2"]);
    let c = lamps::add(&s.file, &pic, &found, &Look::default(), &copies, c).unwrap();
    assert!(
        c.what.ends_with("with 2 headlights and 2 taillights"),
        "{}",
        c.what
    );
    let m2 = Mdl::parse(c.text.clone()).unwrap();
    // Each lamp hangs on its cluster and has the events for the end it faces.
    for (name, on, event, x, y) in [
        ("headlight", "bmac", "front_forward_parts", 9.0, 1.0),
        ("headlight_2", "bmac_2", "front_backward_parts", -9.0, 0.8),
        ("taillight", "bmac", "back_backward_parts", 9.0, 0.8),
        ("taillight_2", "bmac_2", "back_forward_parts", -9.0, 1.0),
    ] {
        let i = index(&m2, &format!("/{name}"));
        let n = &m2.nodes(0)[i];
        assert_eq!(n.node_path, format!("RootNode/{on}/{name}"));
        let events: Vec<_> = n.animations.iter().map(|(e, _)| e.clone()).collect();
        assert_eq!(events, [format!("{event}_off"), format!("{event}_on")]);
        let w = tpf3_formats::mdl_edit::world_of(&m2, 0, i);
        assert!(
            (w[12] - x).abs() < 0.02 && (w[13] - y).abs() < 1e-3 && (w[14] - 1.5).abs() < 1e-3,
            "{name} {w:?}"
        );
        // Shines out of the vehicle.
        assert!((w[0] - x.signum()).abs() < 1e-6, "{name}");
        // The far LOD has no cluster, but still its lights.
        assert!(m2
            .nodes(1)
            .iter()
            .any(|n| n.node_path == format!("RootNode/{name}")));
    }
    // The asset menus know these lamps, and can leave only the rear tail light lit.
    let known = asset_lights::lights(&m2);
    let kinds: Vec<_> = known.iter().map(|l| (l.name.as_str(), l.kind)).collect();
    assert_eq!(
        kinds,
        [
            ("headlight", asset_lights::Kind::HeadFront),
            ("headlight_2", asset_lights::Kind::HeadRear),
            ("taillight", asset_lights::Kind::TailFront),
            ("taillight_2", asset_lights::Kind::TailRear),
        ]
    );
    let lit = asset_lights::of_kinds(&known, &[asset_lights::Kind::TailRear]);
    let (dead, _) = asset_lights::lit_copy(&s.ws, &s.at, &c.text, &lit).unwrap();
    let dead = Mdl::parse(dead).unwrap();
    for lod in 0..2 {
        let left: Vec<_> = dead
            .nodes(lod)
            .iter()
            .filter(|n| n.node_path.contains("light"))
            .map(|n| n.node_path.rsplit('/').next().unwrap().to_string())
            .collect();
        assert_eq!(left, ["taillight_2"], "LOD {lod}");
    }
    // It writes, the preview reads it, and it can be undone.
    let done = c
        .commit(&s.file, &src, &s.root.join("bak"), vec![])
        .unwrap();
    let sc = scene::build(&s.ws, &ModelLocation::find(&s.ws, &s.file), &m2, 0);
    // The shared animations are the game's, which isn't here.
    let known = |p: &&String| p.contains("the game folder isn't set");
    assert!(sc.problems.iter().all(|p| known(&p)), "{:?}", sc.problems);
    assert_eq!(sc.lights.len(), 2, "beams only for headlights");
    assert!(sc.lights.iter().all(|l| l.kind == LightKind::Head));
    let glow = |k: LightKind| sc.parts.iter().filter(|p| p.light == Some(k)).count();
    assert_eq!((glow(LightKind::Head), glow(LightKind::Tail)), (2, 2));
    fileops::undo(&done, &s.root.join("bak"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&s.file).unwrap(), src);
    assert!(!s.file.with_file_name("mat").join("lamp_red.mtl").exists());
}

#[test]
fn a_lamp_off_the_part_is_refused_and_one_way_vehicles_are_told() {
    let s = setup(false);
    let (_, _, _, pic, mut found) = look_at(&s);
    let text = fs::read_to_string(&s.file).unwrap();
    let change = || parts::Change {
        text: text.clone(),
        tops: vec!["body".into()],
        ..Default::default()
    };
    let copies = [Copy {
        place: IDENTITY,
        parent: String::new(),
        other_end: false,
        other_side: false,
        always_shown: false,
    }];
    let look = Look::default();
    let c = lamps::add(&s.file, &pic, &found, &look, &copies, change()).unwrap();
    assert!(
        c.notes.iter().any(|n| n.contains("reversible")),
        "{:?}",
        c.notes
    );
    found[0].at = [5.0, 5.0];
    let e = lamps::add(&s.file, &pic, &found, &look, &copies, change()).unwrap_err();
    assert!(e.contains("taillight isn't on the part"), "{e}");
}
