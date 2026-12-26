//! The light tool, on small mods in a temp folder.

use std::fs;
use std::path::PathBuf;

use tpf3_formats::fileops;
use tpf3_formats::lights::{
    self, Aim, Beam, BeamKind, Face, Item, Pictures, Plan, Preset, Shape, Style, Takes, When, RED,
};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::msh::{self, RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::scene::{self, LightKind, LightShape, ModelLocation};
use tpf3_formats::workspace::Workspace;

/// A vehicle whose two headlights are one mesh, with a beam that starts 2 m behind
/// them, a beam on the body, and a flicker of its own on the headlights.
const LOCO: &str = r#"function data() return {
	version = 2,
	boundingInfo = { bbMax = { 9, 1.4, 3.8 }, bbMin = { -9, -1.4, 0 } },
	lods = {
		{ node = { name = "RootNode", children = {
			{ name = "body", mesh = "msh/lamps.msh", materials = { "mat/seats.mtl" } },
			{ name = "heads", -- both of them
				animations = { flicker = { type = "FILE_REF", params = { id = "a.ani" } },
					front_forward_parts_on = { type = "FILE_REF", params = { id = "::/vehicle/shared/ani/front_forward_parts_on.ani" } },
					front_forward_parts_off = { type = "FILE_REF", params = { id = "::/vehicle/shared/ani/front_forward_parts_off.ani" } } },
				mesh = "msh/lamps.msh", materials = { "mat/glow.mtl" },
				transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 9,0,1,1 } },
		} }, visibleFrom = 0, visibleTo = 200 },
		{ node = { name = "RootNode", children = {
			{ name = "heads", mesh = "msh/lamps.msh", materials = { "mat/glow.mtl" },
				transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 9,0,1,1 } },
		} }, visibleFrom = 200, visibleTo = 900 },
	},
	metadata = {
		lightSourceList = { lights = {
			{ meshId = "heads", type = "SPOT", mode = "LIGHT", mask = 0, invertMask = true, radius = 23,
				strength = 0.5, angleMin = 5, angleMax = 25, color = { 1, 0.9, 0.6 }, fromTime = 18, toTime = 7,
				transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -2,0,0,1 } },
			{ meshId = "body", type = "POINT", mode = "LIGHT", mask = 0, invertMask = true, radius = 4,
				strength = 1, color = { 1, 1, 1 }, transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,2,1 } },
			{ meshId = "body", type = "POINT", mode = "ABSORBER", radius = 4 },
		} },
		railVehicle = { },
		transportVehicle = { carrier = "RAIL", reversible = true },
	},
} end"#;

/// Two squares of 20 cm that face +X, at y = 0.8 and y = -0.8.
fn lamps_mesh() -> (String, Vec<u8>) {
    let (mut pos, mut uv) = (RawAttr::new("position", 3), RawAttr::new("uv0", 2));
    uv.push(&[0.5, 0.5]);
    let mut list = Vec::new();
    for y in [0.8f32, -0.8] {
        let c = [[-0.1, -0.1], [0.1, -0.1], [0.1, 0.1], [-0.1, 0.1]]
            .map(|[a, b]: [f32; 2]| pos.push(&[0.0, y + a, b]));
        list.extend([0, 1, 2, 0, 2, 3].map(|i| c[i]));
    }
    RawMesh {
        attrs: vec![pos, uv],
        submeshes: vec![RawSubMesh {
            indices: vec![
                ("uv0".into(), vec![0; list.len()]),
                ("position".into(), list),
            ],
            extra: Vec::new(),
        }],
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

fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_loco");
    let dir = root.join("content/vehicle/train/loco");
    fs::create_dir_all(dir.join("msh")).unwrap();
    fs::create_dir_all(dir.join("mat")).unwrap();
    fs::write(root.join("mod.json"), r#"{"modId":"my_loco","revision":1}"#).unwrap();
    let (src, blob) = lamps_mesh();
    fs::write(dir.join("msh/lamps.msh"), src).unwrap();
    fs::write(dir.join("msh/lamps.msh.blob"), blob).unwrap();
    fs::write(
        dir.join("mat/glow.mtl"),
        r#"function data() return { type = "EMISSIVE", params = {
		emissive_scale = { fragmentProperties = { { emissiveScale = { 2, 1.8, 1.2 }, fromTime = 18, toTime = 7 } } } } } end"#,
    )
    .unwrap();
    fs::write(
        dir.join("mat/seats.mtl"),
        r#"function data() return { type = "PHYSICAL", params = {
		light_receiver = { fragmentProperties = { { lightMask = 2, isLegacyMaterial = false } } } } } end"#,
    )
    .unwrap();
    let file = dir.join("loco.mdl");
    fs::write(&file, LOCO).unwrap();
    Setup {
        _tmp: tmp,
        at: Resolved {
            scope: Scope::Current,
            content_path: "vehicle/train/loco/loco.mdl".into(),
        },
        ws: Workspace::new(&root),
        root,
        file,
    }
}

impl Setup {
    fn mdl(&self) -> Mdl {
        Mdl::parse(fs::read_to_string(&self.file).unwrap()).unwrap()
    }

    fn items(&self) -> Vec<Item> {
        lights::survey(&self.ws, &self.file, &self.at, &self.mdl())
    }

    fn plan(&self, items: &[Item], removed: &[Item]) -> Plan {
        lights::plan(
            &self.ws,
            &self.file,
            &self.at,
            &self.mdl(),
            items,
            removed,
            &[],
        )
        .unwrap()
    }

    fn save(&self, p: Plan) -> fileops::Done {
        let before = fs::read_to_string(&self.file).unwrap();
        p.commit(&self.file, &before, &self.root.join("bak"), vec![])
            .unwrap()
    }

    fn scene(&self, lod: usize) -> scene::Scene {
        let at = ModelLocation::find(&self.ws, &self.file);
        scene::build(&self.ws, &at, &self.mdl(), lod)
    }
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 2e-3)
}

#[test]
fn reads_the_lights_a_model_has() {
    let s = setup();
    let items = s.items();
    // The absorber takes light away and isn't one of them.
    assert_eq!(items.len(), 2, "{items:#?}");
    let l = &items[0].light;
    assert_eq!(items[0].node(), Some("heads"));
    assert!(near(l.at, [9.0, 0.0, 1.0]), "{:?}", l.at);
    assert_eq!((l.aim, &l.when), (Aim::FRONT, &When::Leading));
    let f = l.face.unwrap();
    assert_eq!((f.style, f.glow), (Style::Own, 2.0));
    let b = l.beam.unwrap();
    assert_eq!((b.kind, b.strength, b.reach), (BeamKind::Cone, 0.5, 23.0));
    assert!(near(b.from, [-2.0, 0.0, 0.0]));
    let l = &items[1].light;
    assert_eq!((l.face, l.beam.unwrap().kind), (None, BeamKind::Ball));
    assert!(near(l.at, [0.0, 0.0, 2.0]));
    assert_eq!(items[1].sits_on(), Some("body"));
    // Saving without a change writes nothing.
    let p = s.plan(&items, &[]);
    assert!(p.text == LOCO && p.files.is_empty());
}

#[test]
fn a_new_light_has_a_face_a_beam_and_the_events_for_its_end() {
    let s = setup();
    let mut l = Preset::Headlight.light([-9.0, -1.4, 0.0], [9.0, 1.4, 3.8], true);
    l.at = [9.0, 1.0, 1.5];
    l.other_end = true;
    let f = l.face.as_mut().unwrap();
    (f.style, f.shape, f.size, f.leds) = (Style::Led, Shape::Square, [0.3, 0.1], 24);
    let mut items = s.items();
    items.push(Item::new(l.clone()));
    // The view shows them before they are saved.
    let shown = lights::shown(&items, &[], &mut Pictures::default());
    assert_eq!(shown.faces.len(), 8, "a face and a housing each");
    assert_eq!(shown.sources.len(), 2 + 4);

    let p = s.plan(&items, &[]);
    assert_eq!(p.what, "Added 4 lights");
    let done = s.save(p);
    for lod in 0..2 {
        let sc = s.scene(lod);
        let glow = sc
            .parts
            .iter()
            .filter(|p| p.mesh_path.contains("lamp_square_300x100"));
        assert_eq!(glow.count(), 4, "LOD {lod}");
    }
    let sc = s.scene(0);
    let known = |p: &&String| p.contains("the game folder isn't set");
    let bad: Vec<_> = sc.problems.iter().filter(|p| !known(p)).collect();
    // The flicker's file is made up, and the seats have no texture.
    assert!(
        bad.iter()
            .all(|p| p.contains("a.ani") || p.contains("seats.mtl")),
        "{bad:?}"
    );

    let back = s.items();
    let new: Vec<_> = back
        .iter()
        .filter(|i| i.light.name.starts_with("headlight"))
        .collect();
    assert_eq!(new.len(), 4);
    for (i, end) in new.iter().zip([1.0, 1.0, -1.0, -1.0]) {
        let b = &i.light;
        assert_eq!((b.face, &b.when), (l.face, &When::Leading));
        assert!((b.at[0] - 9.0 * end).abs() < 1e-3 && (b.aim.way()[0] - end).abs() < 1e-6);
        assert_eq!(b.beam.unwrap().aim.tilt, -5.0);
        assert!((b.beam.unwrap().aim.way()[0] - end * 5f64.to_radians().cos()).abs() < 1e-3);
        for k in 0..3 {
            assert!((b.color[k] - l.color[k]).abs() < 1e-3);
        }
    }
    let text = fs::read_to_string(&s.file).unwrap();
    for e in ["front_forward_parts_on", "front_backward_parts_on"] {
        assert!(text.contains(e));
    }
    assert!(text.contains("-- both of them"));
    fileops::undo(&done, &s.root.join("bak"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&s.file).unwrap(), LOCO);
}

#[test]
fn a_light_of_the_model_moves_and_gets_another_look() {
    let s = setup();
    let mut items = s.items();
    let l = &mut items[0].light;
    l.at[2] += 0.5;
    l.color = RED;
    l.when = When::Trailing;
    let f = l.face.as_mut().unwrap();
    (f.style, f.glow) = (Style::Led, 3.0);
    let b = l.beam.as_mut().unwrap();
    (b.strength, b.reach) = (2.0, 40.0);
    let p = s.plan(&items, &[]);
    assert_eq!(p.what, "Changed 1 light");
    s.save(p);

    let back = s.items();
    let l = &back[0].light;
    assert!(near(l.at, [9.0, 0.0, 1.5]), "{:?}", l.at);
    assert_eq!((l.when.clone(), l.color), (When::Trailing, RED));
    let f = l.face.unwrap();
    assert_eq!((f.style, f.glow), (Style::Led, 3.0));
    let b = l.beam.unwrap();
    assert_eq!((b.strength, b.reach), (2.0, 40.0));
    // Its beam came along and still starts behind it.
    assert!(near(b.from, [-2.0, 0.0, 0.0]), "{:?}", b.from);
    // Both lenses have the whole picture, right way up.
    let m = s.mdl();
    let mesh = m
        .placed_nodes(0)
        .into_iter()
        .find(|n| n.node_path.ends_with("heads"));
    let file = s.file.with_file_name(mesh.unwrap().mesh);
    let blob = fs::read(msh::blob_path(&file.to_string_lossy())).unwrap();
    let g = msh::load_geometry(&fs::read_to_string(&file).unwrap(), &blob).unwrap();
    let g = &g.submeshes[0];
    for (p, uv) in g.positions.iter().zip(&g.uvs) {
        let y = p[1] - 0.8 * p[1].signum();
        assert!(
            (uv[0] - (y + 0.1) / 0.2).abs() < 1e-3 && (uv[1] - (0.1 - p[2]) / 0.2).abs() < 1e-3
        );
    }
    // Its other animation stays.
    let text = fs::read_to_string(&s.file).unwrap();
    assert!(text.contains("flicker") && !text.contains("front_forward_parts"));
    // The original files are as they were.
    assert!(fs::read_to_string(s.file.with_file_name("mat/glow.mtl"))
        .unwrap()
        .contains("1.8"));

    // And out again: the part in both LODs, and its beam.
    let one = [back[0].clone()];
    s.save(s.plan(&back[1..], &one));
    let left = s.items();
    assert_eq!(left.len(), 1);
    let m = s.mdl();
    assert!((0..2).all(|l| m.nodes(l).iter().all(|n| !n.node_path.contains("heads"))));
}

#[test]
fn a_beam_can_follow_an_event_of_its_own() {
    let s = setup();
    let mut items = s.items();
    items[1].light.when = When::Forward;
    s.save(s.plan(&items, &[]));
    let back = s.items();
    // It hangs on a dot now, since the game switches a beam with its part.
    let i = back.iter().find(|i| i.light.when == When::Forward).unwrap();
    assert!(i.light.beam.is_some() && i.node().is_some());
    assert!(near(i.light.at, [0.0, 0.0, 2.0]) && near(i.light.beam.unwrap().from, [0.0; 3]));
}

#[test]
fn the_inside_gets_light_that_stays_inside() {
    let s = setup();
    let l = Preset::Saloon.light([-9.0, -1.4, 0.0], [9.0, 1.4, 3.8], true);
    let mut surfaces = lights::surfaces(&s.ws, &s.file, &s.at, &s.mdl());
    assert_eq!(surfaces.len(), 1, "{surfaces:?}");
    assert!(surfaces[0].looks_inside && surfaces[0].takes == Takes::Outside);
    surfaces[0].takes = Takes::Inside;
    let mut items = s.items();
    items.push(Item::new(l));
    let p = lights::plan(&s.ws, &s.file, &s.at, &s.mdl(), &items, &[], &surfaces).unwrap();
    // No face, so no new files.
    assert!(p.files.is_empty());
    let done = s.save(p);
    let sc = s.scene(0);
    let tube = sc
        .lights
        .iter()
        .find(|l| l.shape == LightShape::Tube)
        .unwrap();
    assert!(tube.interior_only && tube.kind == LightKind::Interior);
    assert_eq!(tube.length, 14.4);
    assert!(sc.materials.iter().any(|m| m.interior));
    let text = fs::read_to_string(&s.file).unwrap();
    assert!(text.contains("mask = 32, invertMask = false") && text.contains("\"CYLINDRICAL\""));
    let back = s.items();
    let b: Beam = back[2].light.beam.unwrap();
    // The body's mesh, not the root node and not the lamps.
    assert!(b.inside && b.length == 14.4 && back[2].sits_on() == Some("body"));
    fileops::undo(&done, &s.root.join("bak"), vec![]).unwrap();
    let mtl = fs::read_to_string(s.file.with_file_name("mat/seats.mtl")).unwrap();
    assert!(mtl.contains("lightMask = 2,"));
}

#[test]
fn every_look_has_its_own_files_and_the_same_look_shares_them() {
    let s = setup();
    let base = Preset::Marker.light([-9.0, -1.4, 0.0], [9.0, 1.4, 3.8], true);
    let mut items = Vec::new();
    for style in [Style::Halogen, Style::Led, Style::Plain, Style::Halogen] {
        let mut l = base.clone();
        l.other_side = false;
        l.at[2] += items.len() as f64;
        l.face = l.face.map(|f| Face { style, ..f });
        items.push(Item::new(l));
    }
    let p = s.plan(&items, &[]);
    let count = |e: &str| {
        p.files
            .iter()
            .filter(|(f, _)| f.to_string_lossy().ends_with(e))
            .count()
    };
    // One size: a face and a housing. Three looks: glowing and housing each.
    assert_eq!((count(".msh"), count(".mtl"), count(".dds")), (2, 6, 9));
}

#[test]
fn a_new_light_goes_with_the_node_that_holds_the_bogies() {
    let s = setup();
    let on_root = r#"{ name = "body", mesh = "msh/lamps.msh", materials = { "mat/seats.mtl" } },"#;
    let grouped = r#"{ name = "coach", children = {
		{ name = "shell", mesh = "msh/lamps.msh", materials = { "mat/seats.mtl" } },
		{ name = "bogie1", children = { { name = "axle1" } } },
		{ name = "bogie2", children = { { name = "axle2" } } },
	} },"#;
    let text = LOCO.replace(on_root, grouped).replace(
        "railVehicle = { }",
        r#"railVehicle = { config = { axles = { "axle1", "axle2" } } }"#,
    );
    fs::write(&s.file, text).unwrap();
    let ends = ([-9.0, -1.4, 0.0], [9.0, 1.4, 3.8]);
    let lamp = Item::new(Preset::Marker.light(ends.0, ends.1, true));
    let saloon = Item::new(Preset::Saloon.light(ends.0, ends.1, true));
    let mut on_bogie = lamp.clone();
    on_bogie.light.name = "low".into();
    on_bogie.hang = Some("bogie1".into());
    s.save(s.plan(&[lamp, saloon, on_bogie], &[]));
    let m = s.mdl();
    let paths: Vec<_> = m.nodes(0).into_iter().map(|n| n.node_path).collect();
    for p in [
        "RootNode/coach/position_light",
        "RootNode/coach/position_light_housing",
        "RootNode/coach/bogie1/low",
    ] {
        assert!(paths.iter().any(|q| q == p), "{p} in {paths:?}");
    }
    let tube = s
        .items()
        .into_iter()
        .find(|i| i.light.face.is_none() && i.light.beam.unwrap().inside);
    assert_eq!(tube.unwrap().sits_on(), Some("shell"));
}
