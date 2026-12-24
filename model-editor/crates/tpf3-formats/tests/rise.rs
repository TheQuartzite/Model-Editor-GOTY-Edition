//! Making a stiff pantograph fold and follow the wire, on a small mod and a stand-in
//! for the game's folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use tpf3_formats::anim::parse_ani;
use tpf3_formats::fileops;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::msh::{RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::parts::leaf;
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::rise::{self, script, Bone, Kind, Spec, State, Survey, When};
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::tilt;
use tpf3_formats::workspace::Workspace;

type V3 = [f64; 3];

fn quad(m: &mut RawMesh, part: usize, p: [V3; 4]) {
    let ids = p.map(|v| m.attrs[0].push(&v.map(|c| c as f32)));
    let n = m.attrs[1].push(&[0.0, 0.0, 1.0]);
    let uv = m.attrs[2].push(&[0.5, 0.5]);
    for k in [0, 1, 2, 0, 2, 3] {
        for (name, l) in &mut m.submeshes[part].indices {
            l.push(match name.as_str() {
                "position" => ids[k],
                "normal" => n,
                _ => uv,
            });
        }
    }
}

/// A beam from `a` to `b` (along, up), `w` wide across the vehicle and `t` thick.
fn beam(m: &mut RawMesh, part: usize, a: [f64; 2], b: [f64; 2], w: f64, t: f64) {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l = dx.hypot(dz);
    let n = [-dz / l * t / 2.0, dx / l * t / 2.0];
    let ring = |p: [f64; 2]| {
        [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)]
            .map(|(s, y): (f64, f64)| [p[0] + n[0] * s, y * w / 2.0, p[1] + n[1] * s])
    };
    let (p, q) = (ring(a), ring(b));
    for i in 0..4 {
        let j = (i + 1) % 4;
        quad(m, part, [p[i], q[i], q[j], p[j]]);
    }
    quad(m, part, p);
    quad(m, part, q);
}

fn empty(parts: usize) -> RawMesh {
    RawMesh {
        attrs: [("position", 3), ("normal", 3), ("uv0", 2)]
            .map(|(n, c)| RawAttr::new(n, c))
            .into(),
        submeshes: (0..parts)
            .map(|_| RawSubMesh {
                indices: ["position", "normal", "uv0"]
                    .map(|n| (n.to_string(), Vec::new()))
                    .into(),
                extra: Vec::new(),
            })
            .collect(),
        extra: Vec::new(),
    }
}

const HINGE: [f64; 2] = [0.0, 4.15];
const ELBOW: [f64; 2] = [1.25, 4.9];
const HEAD: [f64; 2] = [0.05, 6.0];

/// Standing 0.2 m too high for the wire, like the one in Quarter's picture.
fn pantograph(diamond: bool) -> RawMesh {
    let mut m = empty(2);
    beam(&mut m, 0, [-0.7, 4.05], [0.7, 4.05], 1.0, 0.1);
    let mut arms = |s: f64, o: f64| {
        let x = |p: [f64; 2]| [HEAD[0] + (p[0] - HEAD[0] + o) * s, p[1]];
        beam(&mut m, 0, x(HINGE), x(ELBOW), 0.1, 0.08);
        beam(&mut m, 0, x(ELBOW), HEAD, 0.08, 0.05);
    };
    if diamond {
        arms(1.0, 0.3);
        arms(-1.0, 0.3);
    } else {
        arms(1.0, 0.0);
    }
    for x in [-0.15, 0.25] {
        beam(&mut m, 1, [x - 0.03, 6.07], [x + 0.03, 6.07], 1.6, 0.06);
    }
    beam(&mut m, 1, [-0.15, 6.02], [0.25, 6.02], 1.2, 0.04);
    m
}

const LOCO: &str = r#"function data()
return {
	version = 2,
	boundingInfo = { bbMax = { 9, 1.5, 4.3 }, bbMin = { -9, -1.5, 0 } },
	lods = {
		{ node = { name = "RootNode", transf = { 0.5,0,0,0, 0,0.5,0,0, 0,0,0.5,0, 0,0,0,1 }, children = {
			{ name = "body", mesh = "msh/body.msh", materials = { "mat/a.mtl" } },
			-- the pantograph
			{ name = "panto", mesh = "msh/panto.msh", materials = { "mat/a.mtl", "mat/b.mtl" },
				transf = { 2,0,0,0, 0,2,0,0, 0,0,2,0, 4,0,0,1 } },
		} }, visibleFrom = 0, visibleTo = 100 },
		{ node = { name = "RootNode", children = {
			{ name = "body", mesh = "msh/body.msh", materials = { "mat/a.mtl" } },
			{ name = "panto_lod1", mesh = "msh/panto.msh", materials = { "mat/a.mtl", "mat/b.mtl" },
				transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 2,0,0,1 } },
		} }, visibleFrom = 100, visibleTo = 500 },
		{ node = { name = "RootNode", children = {
			{ name = "body", mesh = "msh/body.msh", materials = { "mat/a.mtl" } },
			{ name = "panto_lod2", mesh = "msh/panto.msh", materials = { "mat/a.mtl", "mat/b.mtl" },
				transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 2,0,0,1 } },
		} }, visibleFrom = 500, visibleTo = 900 },
	},
	metadata = {
		transportVehicle = { carrier = "RAIL" },
		transformatorConfig = { skipFromLod = 1, transformator = { name = "::/vehicle/train/shared/default_train.trf", }, },
	},
}
end
"#;

struct Setup {
    _tmp: tempfile::TempDir,
    ws: Workspace,
    file: PathBuf,
    at: Resolved,
    mdl: Mdl,
}

fn setup(mdl: &str, mesh: &RawMesh, game: bool) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_loco");
    let dir = root.join("content/vehicle/train/my_loco");
    for d in ["msh", "mat"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(root.join("mod.json"), r#"{"modId":"my_loco"}"#).unwrap();
    let mut body = empty(1);
    beam(&mut body, 0, [-8.0, 2.0], [8.0, 2.0], 2.8, 3.8);
    for (n, m) in [("body", &body), ("panto", mesh)] {
        let (text, blob) = m.write();
        fs::write(dir.join(format!("msh/{n}.msh")), text).unwrap();
        fs::write(dir.join(format!("msh/{n}.msh.blob")), blob).unwrap();
    }
    let file = dir.join("loco.mdl");
    fs::write(&file, mdl).unwrap();
    let mut ws = Workspace::new(&root);
    if game {
        let g = tmp.path().join("game");
        let shared = g.join("base/content/vehicle/train/shared");
        fs::create_dir_all(&shared).unwrap();
        fs::write(
            shared.join("default_train.trf.lua"),
            r#"function data() return {
	updateScript = { fileName = "transformator_train.script@train.updateFn", params = { speed = 3 } },
	updateParticleSystemScript = { fileName = "transformator_train.script@train.updateParticleSystemFn", params = {} },
} end"#,
        )
        .unwrap();
        fs::write(shared.join("transformator_train.script.tl"), "return {}").unwrap();
        let track = g.join("base/content/infrastructure/track/standard");
        fs::create_dir_all(&track).unwrap();
        fs::write(
            track.join("standard.street.lua"),
            "function data() return { railBase = 0.37, railHeight = 0.17, catenary = { catenaryBase = 6.557, } } end",
        )
        .unwrap();
        assert!(ws.set_game_dir(&g));
    }
    Setup {
        ws,
        at: Resolved {
            scope: Scope::Current,
            content_path: "vehicle/train/my_loco/loco.mdl".into(),
        },
        file,
        mdl: Mdl::parse(mdl).unwrap(),
        _tmp: tmp,
    }
}

impl Setup {
    fn survey(&self) -> Survey {
        Survey::new(&self.ws, &self.file, &self.at, &self.mdl)
    }

    fn plan(&self, s: &Survey, spec: &Spec) -> Result<tpf3_formats::parts::Change, String> {
        rise::plan(
            &self.ws, &self.file, &self.at, &self.mdl, &s.model, spec, s.wire,
        )
    }

    /// Write the change; the model as it is after, and what undoes it.
    fn commit(&self, c: tpf3_formats::parts::Change) -> (Mdl, fileops::Done) {
        let done = c
            .commit(
                &self.file,
                &self.mdl.file.src,
                &self._tmp.path().join("backup"),
                vec![],
            )
            .unwrap();
        let m = Mdl::parse(fs::read_to_string(&self.file).unwrap()).unwrap();
        (m, done)
    }
}

fn near(a: [f64; 2], b: [f64; 2], by: f64) {
    assert!(
        (a[0] - b[0]).hypot(a[1] - b[1]) < by,
        "{a:?} is not near {b:?}"
    );
}

/// Highest point of the nodes with `word` in their name, in the preview at `t`.
fn top(s: &Setup, m: &Mdl, lod: usize, event: Option<(&str, f64)>, word: &str) -> f64 {
    let sc = scene::build(&s.ws, &ModelLocation::find(&s.ws, &s.file), m, lod);
    assert!(
        sc.problems.iter().all(|p| p.contains(".mtl")),
        "{:?}",
        sc.problems
    );
    let pose = event.map(|(e, t)| sc.pose(e, t).unwrap());
    let mut hi = f64::NEG_INFINITY;
    for (i, p) in sc.parts.iter().enumerate() {
        if !p.node_path.contains(word) {
            continue;
        }
        for v in &p.positions {
            let v = v.map(f64::from);
            let z = match &pose {
                Some(m) => {
                    let m = m[i].map(f64::from);
                    m[2] * v[0] + m[6] * v[1] + m[10] * v[2] + m[14]
                }
                None => v[2],
            };
            hi = hi.max(z);
        }
    }
    hi
}

#[test]
fn the_joints_are_found() {
    let s = setup(LOCO, &pantograph(false), false);
    let sv = s.survey();
    assert_eq!(sv.found.len(), 1);
    assert_eq!(sv.found[0].state, State::Stiff);
    let l = sv.found[0].linkage.unwrap();
    assert_eq!(l.kind, Kind::OneArm);
    // It stands 2 m in front of the middle.
    let off = |p: [f64; 2]| [p[0] + 2.0, p[1]];
    near(l.hinge, off(HINGE), 0.12);
    near(l.elbow, off(ELBOW), 0.08);
    near(l.head, off(HEAD), 0.12);
    assert!((l.contact - 6.1).abs() < 0.002, "{}", l.contact);
    // Without the game's folder the usual height is taken.
    assert!((sv.wire.contact - 5.9).abs() < 1e-9 && !sv.wire.from_game);
}

#[test]
fn a_diamond_is_told_apart() {
    let s = setup(LOCO, &pantograph(true), false);
    let sv = s.survey();
    let l = sv.found[0].linkage.unwrap();
    assert_eq!(l.kind, Kind::Diamond);
    near(l.hinge, [2.3, 4.15], 0.12);
    near(l.elbow, [3.55, 4.9], 0.08);
    let spec = sv.suggest(0).unwrap();
    assert_eq!(spec.trouble(), None);
    let sorted = rise::sorted(&sv.model, &s.mdl, &spec, 0);
    let (_, bones) = rise::posed(&sv.model, &s.mdl, &spec, &sorted, 0, spec.high).unwrap();
    assert_eq!(bones.len(), 6);
}

#[test]
fn it_folds_and_rises_to_the_games_wire() {
    let s = setup(LOCO, &pantograph(false), true);
    let sv = s.survey();
    // This game's wire hangs at 6.017 m.
    assert!(sv.wire.from_game && (sv.wire.contact - 6.0).abs() < 1e-9);
    let spec = sv.suggest(0).unwrap();
    assert_eq!(spec.trouble(), None);
    assert!((spec.high - 6.0).abs() < 1e-9);
    assert!(spec.low < 4.75, "folds only to {}", spec.low);

    let c = s.plan(&sv, &spec).unwrap();
    let (m, done) = s.commit(c);
    let names: Vec<String> = m
        .nodes(0)
        .iter()
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    assert_eq!(
        names,
        [
            "RootNode",
            "body",
            "panto",
            "pantograph1_lower",
            "pantograph1_upper",
            "pantograph1_head"
        ]
    );
    let event = "raise_pantograph_1";
    // Both LODs the script runs for move alike, though one is scaled.
    for lod in [0, 1] {
        let head = |t: f64| top(&s, &m, lod, Some((event, t)), "head");
        assert!((head(0.0) - spec.low).abs() < 0.002, "{}", head(0.0));
        assert!((head(4000.0) - 6.0).abs() < 0.002, "{}", head(4000.0));
        // Halfway in time is halfway up, which the script counts on.
        assert!((head(2000.0) - (spec.low + 6.0) / 2.0).abs() < 0.004);
        // The base stays put.
        let base = top(&s, &m, lod, Some((event, 0.0)), "panto");
        assert!(base >= 4.1);
    }
    // The LOD without scripts has it standing at the wire.
    assert!((top(&s, &m, 2, None, "head") - 6.0).abs() < 0.002);
    // The head has only its own material.
    let head = m
        .placed_nodes(0)
        .into_iter()
        .find(|n| n.node_path.ends_with("_head"))
        .unwrap();
    assert_eq!(head.materials, ["mat/b.mtl"]);
    assert!(m.bounding_box().unwrap().1[2] >= 6.0);
    let dir = s.file.parent().unwrap();
    let ani = fs::read_to_string(dir.join("ani/loco_pantograph1_lower.ani")).unwrap();
    let keys = parse_ani(&ani).unwrap();
    assert_eq!((keys.len(), keys[0].0, keys[32].0), (33, 0.0, 4000.0));

    // The script goes on doing what the trains' own does.
    let config = m
        .table()
        .get_table("metadata")
        .and_then(|t| t.get_table("transformatorConfig"))
        .unwrap();
    assert_eq!(config.get_number("skipFromLod"), Some(2.0));
    assert_eq!(
        config.get_table("transformator").unwrap().get_str("name"),
        Some("pantograph_over_default_train.trf")
    );
    let p = config.get_table("params").unwrap();
    assert_eq!(p.get_str("pantograph1Event"), Some(event));
    assert_eq!(p.get_number("pantograph1Wire"), Some(6.0));
    let trf = fs::read_to_string(dir.join("pantograph_over_default_train.trf.lua")).unwrap();
    assert!(trf.contains("params = { speed = 3 }"), "{trf}");
    assert!(trf.contains("@pantograph.updateParticleSystemFn"));
    let teal = fs::read_to_string(dir.join("pantograph_over_default_train.script.tl")).unwrap();
    assert!(teal.contains(
        r#"ug_require "::/vehicle/train/shared/transformator_train.script.tl" as {string : {string : any}})["train"]["updateFn"]"#
    ));
    assert!(!teal.contains("--CALL--") && !teal.contains("--EXPORTS--"));
    if let Ok(out) = std::env::var("RISE_KEEP") {
        fs::create_dir_all(&out).unwrap();
        fs::write(format!("{out}/script.tl"), &teal).unwrap();
        fs::write(format!("{out}/trf.lua"), &trf).unwrap();
        fs::write(format!("{out}/loco.mdl"), &m.file.src).unwrap();
    }

    // A second look knows that it moves, and the whole thing can be undone.
    let again = Survey::new(&s.ws, &s.file, &s.at, &m);
    assert_eq!(again.found.len(), 1);
    assert_eq!(again.found[0].state, State::Done);
    fileops::undo(&done, &s._tmp.path().join("backup"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&s.file).unwrap(), LOCO);
    assert!(!dir.join("pantograph_over_default_train.trf.lua").exists());
}

#[test]
fn it_can_stay_stiff_at_the_height_of_the_wire() {
    // No game folder is needed for that: no script is involved.
    let s = setup(LOCO, &pantograph(false), false);
    let sv = s.survey();
    let mut spec = sv.suggest(0).unwrap();
    spec.moves = false;
    let c = s.plan(&sv, &spec).unwrap();
    assert!(!c.text.contains("raise_pantograph") && !c.text.contains("pantograph_over"));
    let (m, _) = s.commit(c);
    for lod in 0..3 {
        assert!((top(&s, &m, lod, None, "head") - 5.9).abs() < 0.002);
    }
}

#[test]
fn says_what_is_missing_without_the_game_folder() {
    let s = setup(LOCO, &pantograph(false), false);
    let sv = s.survey();
    let e = s.plan(&sv, &sv.suggest(0).unwrap()).unwrap_err();
    assert!(e.contains("game folder"), "{e}");
}

#[test]
fn copies_swapped_by_direction_make_way_for_one() {
    let ani = r#"animations = { forward_parts_on = { type = "FILE_REF", params = { id = "::/x_on.ani" } }, forward_parts_off = { type = "FILE_REF", params = { id = "::/x_off.ani" } } },"#;
    let two = LOCO.replace(
        "\t\t\t-- the pantograph\n",
        &format!("\t\t\t{{ name = \"panto_down\", mesh = \"msh/panto.msh\", materials = {{ \"mat/a.mtl\", \"mat/b.mtl\" }}, {ani} transf = {{ 2,0,0,0, 0,2,0,0, 0,0,1.8,0, 4,0,0,1 }} }},\n"),
    ).replace("{ name = \"panto\",", &format!("{{ name = \"panto\", {ani}"));
    let s = setup(&two, &pantograph(false), true);
    let sv = s.survey();
    assert_eq!(sv.found.len(), 1);
    assert_eq!(sv.found[0].spare.len(), 1);
    let mut spec = sv.suggest(0).unwrap();
    spec.when = When::Backward;
    let (m, _) = s.commit(s.plan(&sv, &spec).unwrap());
    assert!(!m.file.src.contains("forward_parts"));
    assert!(m.file.src.contains(r#"pantograph1When = "BACKWARD""#));
    assert!(!m
        .placed_nodes(0)
        .iter()
        .any(|n| n.node_path.contains("down")));
}

#[test]
fn one_piece_from_base_to_head_is_split_by_place() {
    let s = setup(LOCO, &pantograph(false), false);
    let sv = s.survey();
    let l = sv.found[0].linkage.unwrap();
    let tris: Vec<[V3; 3]> = sv.model.lods[0]
        .iter()
        .find(|m| m.node_path.ends_with("panto"))
        .unwrap()
        .corners()
        .iter()
        .flat_map(|c| c.as_chunks::<3>().0)
        .copied()
        .collect();
    let bones = l.sort(&tris, &vec![0; tris.len()]);
    let mut n: BTreeMap<Bone, usize> = BTreeMap::new();
    for b in bones {
        *n.entry(b).or_default() += 1;
    }
    for b in [Bone::Base, Bone::Lower, Bone::Upper, Bone::Head] {
        assert!(n.get(&b).is_some_and(|n| *n >= 8), "{n:?}");
    }
}

#[test]
fn an_animated_one_keeps_its_parts_and_gets_the_script() {
    let moving = LOCO.replace(
        "{ name = \"panto\",",
        r#"{ name = "panto", animations = { pantograph = { type = "KEYFRAME", params = { origin = { 0, 0, 0 }, keyframes = { { time = 0, rot = { 0,0,0 }, transl = { 0,0,-1 } }, { time = 1000, rot = { 0,0,0 }, transl = { 0,0,0 } } } } } },"#,
    );
    let s = setup(&moving, &pantograph(false), true);
    let sv = s.survey();
    let State::Animated { low, high, time } = sv.found[0].state else {
        panic!("{:?}", sv.found[0].state)
    };
    assert!((high - 6.1).abs() < 0.002 && (low - 5.1).abs() < 0.002 && time == 1000.0);
    let c = s.plan(&sv, &sv.suggest(0).unwrap()).unwrap();
    assert_eq!(c.files.len(), 2, "only the script is new");
    assert!(c.text.contains(r#"pantograph1Event = "pantograph""#));
    assert!(c.text.contains("pantograph1Time = 1000") && c.text.contains("pantograph1Wire = 6,"));
}

#[test]
fn another_tool_can_change_the_script_underneath() {
    let s = setup(LOCO, &pantograph(false), true);
    let sv = s.survey();
    let base = "::/vehicle/train/shared/default_train.trf";
    assert!(rise::keep_moving(&s.ws, &s.at, &s.mdl, base)
        .unwrap()
        .is_none());
    let (m, _) = s.commit(s.plan(&sv, &sv.suggest(0).unwrap()).unwrap());
    let sc = rise::keep_moving(&s.ws, &s.at, &m, base).unwrap().unwrap();
    assert!(script::is_ours(&sc.name));
}

#[test]
fn a_train_can_tilt_and_move_its_pantographs() {
    let s = setup(LOCO, &pantograph(false), true);
    let shared = s._tmp.path().join("game/base/content/vehicle/train/shared");
    let default = fs::read_to_string(shared.join("default_train.trf.lua")).unwrap();
    fs::write(shared.join("tilting_train.trf.lua"), default).unwrap();
    let named = |m: &Mdl| script::current(m);
    let runs = |m: &Mdl| script::runs(s.file.parent().unwrap(), &named(m)).unwrap();
    let write = |c: tpf3_formats::parts::Change, m: &Mdl| {
        let bak = s._tmp.path().join("backup");
        c.commit(&s.file, &m.file.src, &bak, vec![]).unwrap();
        Mdl::parse(fs::read_to_string(&s.file).unwrap()).unwrap()
    };
    let sv = s.survey();
    let (moving, _) = s.commit(s.plan(&sv, &sv.suggest(0).unwrap()).unwrap());
    assert!(runs(&moving).ends_with("default_train.trf"));

    let loc = ModelLocation::find(&s.ws, &s.file);
    let how = tilt::Settings {
        level_pantographs: true,
        choices: BTreeMap::from([("body".to_string(), true)]),
        angle: None,
        height: 1.2,
        curve_speed: None,
    };
    let c = tilt::plan(&s.ws, &loc, &moving, &how).unwrap();
    assert!(c.notes.is_empty(), "{:?}", c.notes);
    let both = write(c, &moving);
    assert!(script::is_ours(&named(&both)));
    assert!(runs(&both).ends_with("tilting_train.trf"));
    assert!(both.file.src.contains("pantograph1Event"));

    // Changing the tilt leaves the script alone, and taking it out keeps the pantographs.
    let again = write(tilt::plan(&s.ws, &loc, &both, &how).unwrap(), &both);
    assert_eq!(named(&again), named(&both));
    let c = tilt::remove(&s.ws, &loc, &again).unwrap();
    assert!(c.notes.is_empty(), "{:?}", c.notes);
    let gone = write(c, &again);
    assert_eq!(tilt::now(&gone), tilt::Now::Upright);
    assert_eq!(named(&gone), named(&moving));
    assert!(gone.file.src.contains("pantograph1Event"));
    assert!(!gone.file.src.contains("scriptBeforeTilt"));
}

#[test]
fn one_in_the_bodys_own_mesh_is_found_by_a_click() {
    let mut m = pantograph(false);
    beam(&mut m, 0, [-8.0, 2.05], [8.0, 2.05], 2.8, 3.9);
    let mdl = LOCO.replace("name = \"panto", "name = \"shell");
    let s = setup(&mdl, &m, true);
    let mut sv = s.survey();
    assert!(sv.found.is_empty());
    let node = s
        .mdl
        .nodes(0)
        .iter()
        .position(|n| n.node_path.ends_with("shell"))
        .unwrap();
    let e = sv.at_spot(&s.mdl, node, [-3.0, 0.5, 4.0]).unwrap_err();
    assert!(e.contains("one piece with the body"), "{e}");
    // On the upper arm.
    let i = sv.at_spot(&s.mdl, node, [2.65, 0.0, 5.45]).unwrap();
    assert_eq!(sv.at_spot(&s.mdl, node, [2.65, 0.0, 5.45]), Ok(i));
    let f = &sv.found[i];
    assert!(f.area.is_some() && f.lo[2] > 3.9 && f.hi[2] < 6.2, "{f:?}");
    let spec = sv.suggest(i).unwrap();
    let (m, _) = s.commit(s.plan(&sv, &spec).unwrap());
    let event = Some(("raise_pantograph_1", 0.0));
    assert!((top(&s, &m, 0, event, "head") - spec.low).abs() < 0.002);
    // The roof is still there, in the part it was in.
    let sc = scene::build(&s.ws, &ModelLocation::find(&s.ws, &s.file), &m, 0);
    let shell: Vec<_> = sc
        .parts
        .iter()
        .filter(|p| p.node_path.ends_with("shell"))
        .flat_map(|p| &p.positions)
        .collect();
    assert!(shell.iter().any(|p| p[0] > 9.0) && shell.iter().any(|p| p[0] < -5.0));
}

#[test]
fn a_flat_thing_on_the_roof_is_not_taken_for_a_pantograph() {
    let mut vent = empty(2);
    beam(&mut vent, 0, [-0.5, 4.05], [0.5, 4.05], 1.0, 0.1);
    beam(&mut vent, 1, [-0.5, 4.12], [0.5, 4.12], 0.8, 0.04);
    let s = setup(&LOCO.replace("panto", "vent"), &vent, false);
    // The setup names the mesh's file; only the part's name differs.
    let mdl = Mdl::parse(LOCO.replace("name = \"panto", "name = \"vent")).unwrap();
    let mut survey = Survey::new(&s.ws, &s.file, &s.at, &mdl);
    let node = mdl
        .nodes(0)
        .iter()
        .position(|n| leaf(&n.node_path) == "vent")
        .unwrap();
    assert!(survey
        .at_spot(&mdl, node, [2.0, 0.0, 4.1])
        .unwrap_err()
        .contains("too flat"));
}
