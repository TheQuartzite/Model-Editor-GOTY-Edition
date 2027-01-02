//! Making a stiff pantograph fold and follow the wire, on a small mod and a stand-in
//! for the game's folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use tpf3_formats::anim::{parse_ani, AnimSource, Track};
use tpf3_formats::fileops;
use tpf3_formats::mdl::{mat_mul, Mdl, IDENTITY};
use tpf3_formats::msh::{RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::parts::{apply, leaf};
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
        assert!((head(1500.0) - 6.0).abs() < 0.002, "{}", head(1500.0));
        // For a track with a higher wire it goes on past that.
        let p = settings_of(&m);
        let (low, reach) = (spec.low, p.get_number("pantograph1Reach").unwrap());
        assert!(reach > 0.05, "{reach}");
        let over = 1500.0 * (6.0 + reach - low) / (6.0 - low);
        assert!((head(over) - 6.0 - reach).abs() < 0.002, "{}", head(over));
        // Halfway in time is halfway up, which the script counts on.
        assert!((head(750.0) - (spec.low + 6.0) / 2.0).abs() < 0.004);
        // At rest, with no script to move it, it stands at the wire too.
        assert!((top(&s, &m, lod, None, "head") - 6.0).abs() < 0.002);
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
    assert_eq!((keys.len(), keys[0].0, keys[32].0), (39, 0.0, 1500.0));

    // The script goes on doing what the trains' own does.
    let config = m
        .table()
        .get_table("metadata")
        .and_then(|t| t.get_table("transformatorConfig"))
        .unwrap();
    assert_eq!(config.get_number("skipFromLod"), Some(2.0));
    assert_eq!(
        config.get_table("transformator").unwrap().get_str("name"),
        Some("pantograph_over_default_train_6.trf")
    );
    let p = config.get_table("params").unwrap();
    assert_eq!(p.get_str("pantograph1Event"), Some(event));
    assert_eq!(p.get_number("pantograph1Wire"), Some(6.0));
    let trf = fs::read_to_string(dir.join("pantograph_over_default_train_6.trf.lua")).unwrap();
    assert!(trf.contains("params = { speed = 3 }"), "{trf}");
    assert!(trf.contains("@pantograph.updateParticleSystemFn"));
    let teal = fs::read_to_string(dir.join("pantograph_over_default_train_6.script.tl")).unwrap();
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
    assert_eq!(again.found[0].state, State::Rigged);
    fileops::undo(&done, &s._tmp.path().join("backup"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&s.file).unwrap(), LOCO);
    assert!(!dir.join("pantograph_over_default_train_6.trf.lua").exists());
}

fn settings_of(m: &Mdl) -> &tpf3_formats::lua::Table {
    m.table()
        .get_table("metadata")
        .and_then(|t| t.get_table("transformatorConfig")?.get_table("params"))
        .unwrap()
}

#[test]
fn sparks_sit_where_the_head_touches_the_wire() {
    use tpf3_formats::particles;
    // With smoke of its own, which stays.
    let smoke = "particleSystem = { emitters = { { particleId = \"diesel\", child = \"body\", frequency = { value = 3, }, lifeTime = { value = 1, }, }, }, },";
    let own = LOCO.replacen("metadata = {", &format!("metadata = {{ {smoke}"), 1);
    for (text, others) in [(LOCO.to_string(), 0), (own, 1)] {
        let s = setup(&text, &pantograph(false), true);
        let sv = s.survey();
        let spec = sv.suggest(0).unwrap();
        let (mut m, _) = s.commit(s.plan(&sv, &spec).unwrap());
        // Saving it again doesn't add them twice, and without sparks they go.
        for (seconds, sparks, want) in [(1.5, 1.0, 2), (3.0, 3.0, 2), (3.0, 0.0, 0)] {
            let sv = Survey::new(&s.ws, &s.file, &s.at, &m);
            let mut again = sv.suggest(0).unwrap();
            (again.seconds, again.sparks) = (seconds, sparks);
            let c = rise::plan(&s.ws, &s.file, &s.at, &m, &sv.model, &again, sv.wire).unwrap();
            let bak = s._tmp.path().join("backup");
            c.commit(&s.file, &m.file.src, &bak, vec![]).unwrap();
            m = Mdl::parse(fs::read_to_string(&s.file).unwrap()).unwrap();
            let p = settings_of(&m);
            assert_eq!(p.get_number("pantograph1Time"), Some(seconds * 1000.0));
            assert_eq!(p.get_number("pantograph1Sparks"), Some(sparks));
            let all = particles::emitters(&m).unwrap();
            assert_eq!(all.len(), want + others, "{}", m.file.src);
            let ours = all
                .iter()
                .filter(|e| e.get_str("particleId").unwrap().starts_with("pantograph1_"));
            for e in ours {
                assert_eq!(e.get_str("child"), Some("pantograph1_head"));
                let (at, _) = particles::place(&m, e);
                let x = spec.linkage.moved_to(spec.high).unwrap().head[0] as f32;
                assert!((at[0] - x).abs() < 0.002 && at[1].abs() < 0.002, "{at:?}");
                assert!((at[2] - 6.0).abs() < 0.002, "{at:?}");
                for k in particles::KEYS {
                    let Some(n) = e.get(k.key) else { continue };
                    match k.shape {
                        particles::Shape::Curve(..) => assert!(particles::read_curve(n).is_some()),
                        particles::Shape::Amounts(_) => {
                            assert!(particles::read_amounts(n).is_some(), "{}", k.key);
                        }
                        _ => {}
                    }
                }
            }
            let pic = s.file.with_file_name("mat/tex/pantograph_spark_alb.dds");
            assert!(pic.is_file());
        }
        let sv = Survey::new(&s.ws, &s.file, &s.at, &m);
        assert!(!sv.found[0].rig.unwrap().is_old());
        // With an earlier script it is worth saving again.
        let was = m.file.src.replace("_6.trf", "_4.trf");
        let sv = Survey::new(&s.ws, &s.file, &s.at, &Mdl::parse(was).unwrap());
        assert!(sv.found[0].rig.unwrap().is_old());
    }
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
    // It can be made to move after all, once there is a game folder to take the
    // script from.
    let again = Survey::new(&s.ws, &s.file, &s.at, &m);
    assert_eq!(again.found[0].state, State::Rigged);
    assert!(!again.suggest(0).unwrap().moves);
}

#[test]
fn a_moving_one_can_be_set_up_again() {
    let s = setup(LOCO, &pantograph(false), true);
    let sv = s.survey();
    let mut spec = sv.suggest(0).unwrap();
    spec.when = When::Forward;
    let (m, _) = s.commit(s.plan(&sv, &spec).unwrap());
    let event = "raise_pantograph_1";
    // One saved by 0.5.44 has no joints among its settings.
    let old = m
        .file
        .src
        .replace("pantograph1Joints", "pantograph1Forgotten");
    for text in [m.file.src.clone(), old] {
        fs::write(&s.file, &text).unwrap();
        let mdl = Mdl::parse(text).unwrap();
        let sv = Survey::new(&s.ws, &s.file, &s.at, &mdl);
        assert_eq!((sv.found.len(), rise::rigs(&mdl, 0).len()), (1, 1));
        let mut again = sv.suggest(0).unwrap();
        assert_eq!((again.when, again.moves), (When::Forward, true));
        assert!((again.low - spec.low).abs() < 0.03 && (again.high - 6.0).abs() < 0.002);
        again.high = 5.8;
        again.when = When::Always;
        let c = rise::plan(&s.ws, &s.file, &s.at, &mdl, &sv.model, &again, sv.wire).unwrap();
        let new = Mdl::parse(c.text.clone()).unwrap();
        c.commit(
            &s.file,
            &mdl.file.src,
            &s._tmp.path().join("backup"),
            vec![],
        )
        .unwrap();
        assert_eq!(new.nodes(0).len(), m.nodes(0).len(), "{}", new.file.src);
        assert_eq!(new.file.src.matches("pantograph1High").count(), 1);
        assert!(!new.file.src.contains("pantograph2"));
        for lod in 0..3 {
            assert!((top(&s, &new, lod, None, "head") - 5.8).abs() < 0.003);
        }
        assert!((top(&s, &new, 0, Some((event, 0.0)), "head") - again.low).abs() < 0.003);
        // And set to one height for good: its settings go.
        fs::write(&s.file, &new.file.src).unwrap();
        let sv = Survey::new(&s.ws, &s.file, &s.at, &new);
        let mut still = sv.suggest(0).unwrap();
        still.moves = false;
        let c = rise::plan(&s.ws, &s.file, &s.at, &new, &sv.model, &still, sv.wire).unwrap();
        assert!(!c.text.contains("pantograph1Event") && !c.text.contains(event));
        assert!(Mdl::parse(c.text).is_ok());
    }
}

/// With knuckle plates, a rod under the lower arm and springs, each a piece of its own.
#[test]
fn small_pieces_stay_whole() {
    let mut m = pantograph(false);
    for y in [-0.12, 0.12] {
        let _ = y;
        beam(&mut m, 0, [1.05, 4.75], [1.45, 5.05], 0.3, 0.2);
    }
    beam(&mut m, 0, [0.2, 4.2], [1.2, 4.75], 0.02, 0.02);
    let s = setup(LOCO, &m, false);
    let sv = s.survey();
    let mut spec = sv.suggest(0).unwrap();
    let sorted = rise::sorted(&sv.model, &s.mdl, &spec, 0);
    let mesh = sv.model.lods[0]
        .iter()
        .find(|m| m.node_path.ends_with("panto"))
        .unwrap();
    // A box is 12 triangles; none may be on two parts.
    let bones = sorted.values().next().unwrap();
    for b in bones[0].chunks(12) {
        assert!(b.iter().all(|x| *x == b[0]), "{b:?}");
    }
    // The knuckle, put on the lower arm by hand, in every LOD.
    let knuckle = [2.0 + 1.25, 0.15, 4.9];
    let area = sv.piece_at(mesh.node, knuckle).unwrap();
    for bone in [Bone::Lower, Bone::Upper] {
        spec.fixed.push((area, bone));
        for lod in 0..3 {
            let sorted = rise::sorted(&sv.model, &s.mdl, &spec, lod);
            let knuckles: Vec<Bone> = sorted.values().next().unwrap()[0]
                .iter()
                .skip(36)
                .take(24)
                .copied()
                .collect();
            assert!(knuckles.iter().all(|b| *b == bone), "{lod}: {knuckles:?}");
        }
    }
}

/// A base, arms and head that are parts beside each other end up under one of them.
#[test]
fn several_parts_become_one() {
    let one = "{ name = \"panto\", mesh = \"msh/panto.msh\", materials = { \"mat/a.mtl\", \"mat/b.mtl\" },\n\t\t\t\ttransf = { 2,0,0,0, 0,2,0,0, 0,0,2,0, 4,0,0,1 } },";
    assert!(LOCO.contains(one));
    let two = LOCO.replace(
        one,
        &format!(
            "{one}\n{}",
            one.replace("\"panto\"", "\"panto_b\"")
                .replace("4,0,0,1", "4.02,0,0,1")
        ),
    );
    let s = setup(&two, &pantograph(false), true);
    let sv = s.survey();
    assert_eq!((sv.found.len(), sv.found[0].nodes.len()), (1, 2));
    let spec = sv.suggest(0).unwrap();
    let (m, _) = s.commit(s.plan(&sv, &spec).unwrap());
    assert_eq!(rise::rigs(&m, 0).len(), 1);
    assert!(!m
        .placed_nodes(0)
        .iter()
        .any(|n| n.node_path.ends_with("panto_b")));
    assert!((top(&s, &m, 0, Some(("raise_pantograph_1", 1500.0)), "head") - 6.0).abs() < 0.002);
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
    assert_eq!(
        c.files.len(),
        3,
        "only the script and the sparks' picture are new"
    );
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
    let ani = s._tmp.path().join("game/base/content/vehicle/shared/ani");
    fs::create_dir_all(&ani).unwrap();
    let upright = "function data() return { times = { 0 }, transfs = { { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } } } end";
    fs::write(ani.join("tilt.ani"), upright).unwrap();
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

    assert!(!tilt::pantographs_lean(&both));

    // One that leans with the body comes off it when it's set up again.
    let with = tilt::Settings {
        level_pantographs: false,
        ..how.clone()
    };
    let leans = write(tilt::plan(&s.ws, &loc, &both, &with).unwrap(), &both);
    assert!(tilt::pantographs_lean(&leans));
    let sv = Survey::new(&s.ws, &s.file, &s.at, &leans);
    let spec = sv.suggest(0).unwrap();
    let c = rise::plan(&s.ws, &s.file, &s.at, &leans, &sv.model, &spec, sv.wire).unwrap();
    let both = write(c, &leans);
    assert!(!tilt::pantographs_lean(&both) && tilt::now(&both) != tilt::Now::Upright);
    assert_eq!(rise::rigs(&both, 0).len(), 1);
    assert!((top(&s, &both, 0, None, "head") - spec.high).abs() < 0.003);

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

/// Where every drawn node of a LOD is, with several animations at once.
fn playing(s: &Setup, m: &Mdl, lod: usize, at: &[(&str, f64)]) -> Vec<(String, [f64; 16])> {
    let dir = s.file.parent().unwrap();
    let game = s._tmp.path().join("game/base/content");
    let mut world: Vec<[f64; 16]> = Vec::new();
    let mut out = Vec::new();
    for n in m.nodes(lod) {
        let mut local = n.local;
        for (event, a) in &n.animations {
            let AnimSource::File { id, .. } = a else {
                panic!("{event} isn't a file")
            };
            let Some((_, t)) = at.iter().find(|(e, _)| e == event) else {
                continue;
            };
            let file = match id.strip_prefix("::/") {
                Some(p) => game.join(p),
                None => dir.join(id),
            };
            let keys = parse_ani(&fs::read_to_string(&file).unwrap()).unwrap();
            let track = Track::new(a, Some(keys)).unwrap();
            local = mat_mul(&local, &track.sample(*t));
        }
        let w = n.parent.map_or(local, |p| mat_mul(&world[p], &local));
        world.push(w);
        out.push((leaf(&n.node_path).to_string(), w));
    }
    out
}

/// How far `b` is from `a`, as a move in the model's space.
fn change(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    mat_mul(b, &scene::invert(a).unwrap())
}

fn alike(a: &[f64; 16], b: &[f64; 16], by: f64, what: &str) {
    let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    assert!(off.fold(0.0, f64::max) < by, "{what}: {a:?} isn't {b:?}");
}

/// The game's folder with a lean of 8 degrees each way, 5 seconds long.
fn tilting_game(s: &Setup) {
    let shared = s._tmp.path().join("game/base/content/vehicle/train/shared");
    let default = fs::read_to_string(shared.join("default_train.trf.lua")).unwrap();
    fs::write(shared.join("tilting_train.trf.lua"), default).unwrap();
    let dir = s._tmp.path().join("game/base/content/vehicle/shared/ani");
    fs::create_dir_all(&dir).unwrap();
    let (mut times, mut rows) = (String::new(), String::new());
    for i in 0..=50 {
        let (sin, cos) = (8.0 * (f64::from(i) / 25.0 - 1.0)).to_radians().sin_cos();
        times += &format!("{}, ", i * 100);
        rows += &format!(
            "{{ 1,0,0,0, 0,{cos},{sin},0, 0,{},{cos},0, 0,0,0,1 }},\n",
            -sin
        );
    }
    let text =
        format!("function data() return {{ times = {{ {times} }}, transfs = {{ {rows} }} }} end");
    fs::write(dir.join("tilt.ani"), text).unwrap();
}

#[test]
fn only_the_head_stays_level_when_the_body_leans() {
    for moves in [true, false] {
        let s = setup(LOCO, &pantograph(false), true);
        tilting_game(&s);
        let sv = s.survey();
        let mut spec = sv.suggest(0).unwrap();
        spec.moves = moves;
        let (rigged, _) = s.commit(s.plan(&sv, &spec).unwrap());
        let loc = ModelLocation::find(&s.ws, &s.file);
        let write = |c: tpf3_formats::parts::Change, m: &Mdl| {
            assert!(
                c.notes.is_empty() || !c.what.contains("tilt"),
                "{:?}",
                c.notes
            );
            let bak = s._tmp.path().join("backup");
            c.commit(&s.file, &m.file.src, &bak, vec![]).unwrap();
            Mdl::parse(fs::read_to_string(&s.file).unwrap()).unwrap()
        };
        let mut how = tilt::Settings {
            level_pantographs: true,
            choices: BTreeMap::from([("body".to_string(), true)]),
            angle: None,
            height: 1.3,
            curve_speed: None,
        };
        let found = rise::level::find(&s.ws, &loc, &rigged);
        assert_eq!((found.len(), found[0].moves), (1, moves));

        let check = |m: &Mdl, how: &tilt::Settings, most: f64| {
            assert!(!tilt::pantographs_lean(m));
            assert!(matches!(tilt::now(m), tilt::Now::Ours { .. }));
            let f = found[0].follow(how.height, most);
            assert!(f.lift > 0.03 && f.lift < 0.12, "{f:?}");
            let up = tilt::upright(m).unwrap();
            for lod in 0..3 {
                let rest = playing(&s, m, lod, &[]);
                for (a, b) in playing(&s, &rigged, lod, &[])
                    .iter()
                    .zip(rest.iter().filter(|n| {
                        !n.0.starts_with("tilt")
                            && !n.0.ends_with("_level")
                            && !n.0.ends_with("_swing")
                    }))
                {
                    assert_eq!(a.0, b.0);
                    alike(&a.1, &b.1, 1e-5, &a.0);
                }
                for t in [0.0, 700.0, 1900.0, 2500.0, 3300.0, 5000.0] {
                    let lean = t / 2500.0 - 1.0;
                    let part = lean * most;
                    let body = tilt::lean_matrix(how.height, part);
                    let raised = 1500.0 * (1.0 + f.lift * lean * lean / (spec.high - spec.low));
                    let all = [
                        ("tilt", t),
                        ("level_pantograph_1", t),
                        ("raise_pantograph_1", raised),
                    ];
                    let shown = tilt::Preview {
                        upright: &up,
                        shown: m,
                        settings: how,
                        pantographs: &found,
                        furthest: most,
                        degrees: part,
                    }
                    .nodes(lod);
                    // Past skipFromLod nothing plays, so the arms don't reach further.
                    let scripted = !moves || lod < 2;
                    for (i, (now, was)) in playing(&s, m, lod, &all).iter().zip(&rest).enumerate() {
                        let moved = change(&was.1, &now.1);
                        let what = format!("{} at {t} in LOD {lod}, moves: {moves}", now.0);
                        if now.0.ends_with("_level") && scripted {
                            // It doesn't move at all, however the body leans.
                            alike(&moved, &IDENTITY, 2e-3, &what);
                        } else if now.0.ends_with("_upper") && scripted {
                            // The arms still meet the head over the middle of the track.
                            let l = spec.linkage.moved_to(spec.high).unwrap();
                            let end = [l.head[0], 0.0, l.head[1]];
                            let at = apply(&moved, end);
                            let off = (0..3).map(|k| (at[k] - end[k]).abs());
                            assert!(
                                off.fold(0.0, f64::max) < 0.01,
                                "{what}: {at:?} isn't {end:?}"
                            );
                        } else if now.0.ends_with("_lower") && scripted {
                            // And they stay on the foot they stand on.
                            let foot = [spec.linkage.hinge[0], 0.0, spec.linkage.hinge[1]];
                            let (at, want) = (apply(&moved, foot), apply(&body, foot));
                            let off = (0..3).map(|k| (at[k] - want[k]).abs());
                            assert!(
                                off.fold(0.0, f64::max) < 5e-3,
                                "{what}: {at:?} isn't {want:?}"
                            );
                        } else if now.0 == "body"
                            || now.0.starts_with("panto") && !now.0.contains('_')
                        {
                            alike(&moved, &body, 1e-4, &what);
                        }
                        if now.0.starts_with("panto")
                            && !now.0.ends_with("_head")
                            && !now.0.ends_with("_swing")
                            && scripted
                        {
                            alike(&moved, &shown[i], 2e-3, &format!("{what} in the preview"));
                        }
                    }
                }
            }
        };
        let level = write(tilt::plan(&s.ws, &loc, &rigged, &how).unwrap(), &rigged);
        check(&level, &how, 8.0);
        assert_eq!(moves, level.file.src.contains("pantograph1Lift"));
        assert!(!moves || script::is_newest(&script::current(&level)));

        // One saved with the script of 7.1.6 gets the new one when it is saved again.
        let level = if moves {
            let dir = s.file.parent().unwrap();
            let now = script::current(&level);
            let was = now.replace("_6.trf", "_3.trf");
            for end in [".trf.lua", ".script.tl"] {
                let named = |n: &str| dir.join(n.replace(".trf", end));
                let old = fs::read_to_string(named(&now)).unwrap();
                fs::write(named(&was), old + "-- old\n").unwrap();
            }
            let old = Mdl::parse(level.file.src.replace(&now, &was)).unwrap();
            fs::write(&s.file, &old.file.src).unwrap();
            assert!(!script::is_newest(&script::current(&old)));
            let again = write(tilt::plan(&s.ws, &loc, &old, &how).unwrap(), &old);
            assert_eq!(script::current(&again), now);
            check(&again, &how, 8.0);
            again
        } else {
            level
        };

        // Another angle, then the pantograph set up again, then without the tilt.
        (how.angle, how.height) = (Some(6.5), 1.0);
        let other = write(tilt::plan(&s.ws, &loc, &level, &how).unwrap(), &level);
        check(&other, &how, 6.5);
        let sv = Survey::new(&s.ws, &s.file, &s.at, &other);
        let mut spec = sv.suggest(0).unwrap();
        spec.moves = moves;
        let c = rise::plan(&s.ws, &s.file, &s.at, &other, &sv.model, &spec, sv.wire).unwrap();
        let again = write(c, &other);
        check(&again, &how, 6.5);
        let gone = write(tilt::remove(&s.ws, &loc, &again).unwrap(), &again);
        assert_eq!(tilt::now(&gone), tilt::Now::Upright);
        for word in ["_level", "_swing", "Lift", "tilt"] {
            assert!(!gone.file.src.contains(word), "{word}: {}", gone.file.src);
        }
        assert!((top(&s, &gone, 0, None, "head") - spec.high).abs() < 0.003);
    }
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
    // All of it is under a node of its own, the base too.
    let rigs = rise::rigs(&m, 0);
    let name = |i: usize| leaf(&m.nodes(0)[i].node_path).to_string();
    assert_eq!(
        rigs.iter().map(|i| name(*i)).collect::<Vec<_>>(),
        ["pantograph1"]
    );
    assert!(m.file.src.contains(r#"pantograph1Node = "pantograph1""#));
    assert!(
        m.placed_nodes(0).iter().any(|n| n.node == rigs[0]),
        "the base"
    );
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

/// Many shapes: arms of other lengths, pointing either way, one tube or two, with and
/// without rods and with things standing round the base. The joints have to be found,
/// and at every height the arms have to stay together.
#[test]
fn all_kinds_of_pantographs_are_understood() {
    // Hinge, elbow and head's joint, seen from the side, on a roof at 4 m.
    let shapes: [[[f64; 2]; 3]; 6] = [
        [[-1.4, 4.2], [0.0, 5.4], [-1.7, 6.2]],
        [[0.0, 4.15], [1.25, 4.9], [0.05, 6.0]],
        [[0.4, 4.2], [-0.9, 4.75], [0.7, 5.6]],
        [[0.0, 4.1], [1.0, 4.6], [-0.1, 5.2]],
        [[0.2, 4.3], [1.9, 5.0], [0.0, 6.1]],
        [[-0.3, 4.2], [0.9, 5.5], [-0.4, 6.6]],
    ];
    let mut worst: f64 = 0.0;
    for (n, [hinge, elbow, head]) in shapes.into_iter().enumerate() {
        for diamond in [false, true] {
            for (extras, twin) in [(false, false), (true, false), (true, true)] {
                let what = format!("shape {n}, diamond {diamond}, extras {extras}, twin {twin}");
                let mut m = empty(1);
                let half = [1.0, -1.0];
                let sides = if diamond { &half[..] } else { &half[..1] };
                // A diamond's arms go outwards and back, whichever way these go.
                let far = 0.15;
                let place = |p: [f64; 2], s: f64| {
                    if diamond {
                        let x = (p[0] - head[0]) * (elbow[0] - head[0]).signum();
                        let x = if p == hinge { far } else { x };
                        [head[0] + x * s, p[1]]
                    } else {
                        p
                    }
                };
                for s in sides {
                    let [h, e, t] = [hinge, elbow, head].map(|p| place(p, *s));
                    beam(&mut m, 0, h, e, 0.12, 0.1);
                    if twin {
                        // Two thin tubes, one on each side.
                        for y in [-0.3, 0.3] {
                            let mut one = empty(1);
                            beam(&mut one, 0, e, t, 0.05, 0.05);
                            for v in one.attrs[0].data.as_chunks_mut::<3>().0 {
                                v[1] += y;
                            }
                            append(&mut m, &one);
                        }
                    } else {
                        beam(&mut m, 0, e, t, 0.08, 0.07);
                    }
                    if extras && !diamond {
                        let up = |p: [f64; 2], x: f64, z: f64| [p[0] + x, p[1] + z];
                        let way = (e[0] - h[0]).signum();
                        beam(
                            &mut m,
                            0,
                            up(h, 0.3 * way, -0.08),
                            up(e, 0.0, -0.25),
                            0.02,
                            0.02,
                        );
                    }
                }
                beam(
                    &mut m,
                    0,
                    [head[0] - 0.9, 4.05],
                    [head[0] + 0.9, 4.05],
                    1.0,
                    0.1,
                );
                if extras {
                    for x in [-2.0, -1.2, 1.4, 2.1] {
                        beam(&mut m, 0, [head[0] + x, 4.0], [head[0] + x, 4.3], 0.2, 0.15);
                    }
                }
                for x in [-0.15, 0.15] {
                    beam(
                        &mut m,
                        0,
                        [head[0] + x - 0.03, head[1] + 0.1],
                        [head[0] + x + 0.03, head[1] + 0.1],
                        1.6,
                        0.03,
                    );
                }
                let tris: Vec<[V3; 3]> = m.submeshes[0]
                    .get("position")
                    .unwrap()
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| {
                        t.map(|i| {
                            let p = m.attrs[0].get(i as usize).unwrap();
                            [p[0], p[1], p[2]].map(f64::from)
                        })
                    })
                    .collect();
                let l = rise::guess(&tris).unwrap_or_else(|| panic!("{what}: nothing found"));
                assert_eq!(l.kind == Kind::Diamond, diamond, "{what}: {l:?}");
                let s = if diamond && l.hinge[0] + l.elbow[0] < 2.0 * head[0] {
                    -1.0
                } else {
                    1.0
                };
                for (found, real) in [(l.hinge, hinge), (l.elbow, elbow), (l.head, head)] {
                    let real = place(real, s);
                    let d = (found[0] - real[0]).hypot(found[1] - real[1]);
                    worst = worst.max(d);
                    assert!(d < 0.15, "{what}: {found:?} is not at {real:?} in {l:?}");
                }
                let (lo, hi) = l.reach().unwrap_or_else(|| panic!("{what}: no reach"));
                assert!(
                    lo < l.contact - 0.3 && hi >= l.contact - 0.01,
                    "{what}: {lo} to {hi}"
                );
            }
        }
    }
    println!("furthest off: {worst:.3} m");
}

/// Add the triangles of a mesh of one sub-mesh to another.
fn append(to: &mut RawMesh, from: &RawMesh) {
    for (a, b) in to.attrs.iter_mut().zip(&from.attrs) {
        let start = a.len() as u32;
        a.data.extend_from_slice(&b.data);
        let list = to.submeshes[0].get_mut(&a.name).unwrap();
        list.extend(
            from.submeshes[0]
                .get(&b.name)
                .unwrap()
                .iter()
                .map(|i| i + start),
        );
    }
}

/// Checks a real pantograph that can't be in this repository: its raised mesh in
/// `RISE_MESH` (a .msh with its blob beside it).
#[test]
fn a_real_one() {
    let Ok(file) = std::env::var("RISE_MESH") else {
        return;
    };
    let text = fs::read_to_string(&file).unwrap();
    let blob = fs::read(format!("{file}.blob")).unwrap();
    let raw = RawMesh::read(&text, &blob).unwrap();
    let mdl = LOCO
        .replace(
            "2,0,0,0, 0,2,0,0, 0,0,2,0, 4,0,0,1",
            "2,0,0,0, 0,2,0,0, 0,0,2,0, 0,0,9.44,1",
        )
        .replace(", \"mat/b.mtl\"", "");
    let s = setup(&mdl, &raw, true);
    let sv = s.survey();
    println!("{:?}", sv.found[0].linkage);
    let spec = sv.suggest(0).unwrap();
    println!("{} to {}, {:?}", spec.low, spec.high, spec.trouble());
    for i in 0..=6 {
        let z = spec.low + (spec.high - spec.low) * f64::from(i) / 6.0;
        println!(
            "{z:.3} {:?}",
            spec.linkage.moved_to(z).map(|l| (l.elbow, l.head))
        );
    }
    s.commit(s.plan(&sv, &spec).unwrap());
}

/// The game runs Lua 5.1, so a function of a later one stops the script there.
#[test]
fn the_script_calls_only_what_the_games_lua_has() {
    let text = include_str!("../src/rise/pantograph.script.tl");
    let code: String = (text.lines())
        .map(|l| l.split("--").next().unwrap().to_string() + "\n")
        .collect();
    let has = ["abs", "floor", "max", "min", "sin"];
    for call in code.split("math.").skip(1) {
        let name: String = call.chars().take_while(|c| c.is_alphanumeric()).collect();
        assert!(has.contains(&name.as_str()), "math.{name}");
    }
    for later in ["utf8.", "table.", "string.", "goto ", "<const>", "<close>"] {
        assert!(!code.contains(later), "{later}");
    }
}

#[test]
fn a_script_of_the_test_build_is_mended() {
    use tpf3_formats::{repair::Repair, validate::validate, write::CommitOptions};
    let s = setup(LOCO, &pantograph(false), true);
    let sv = s.survey();
    s.commit(s.plan(&sv, &sv.suggest(0).unwrap()).unwrap());
    let dir = s.file.parent().unwrap();
    let good = fs::read_to_string(dir.join("pantograph_over_default_train_6.script.tl")).unwrap();
    let now = r#"tonumber(id:match("^pantograph(%d)_")) as integer"#;
    let was = r#"math.tointeger(tonumber(id:match("^pantograph(%d)_")))"#;
    let bad = good.replace(now, was);
    assert_ne!(bad, good);
    let file = dir.join("pantograph_over_default_train_5.script.tl");
    fs::write(&file, bad).unwrap();
    let count = || {
        let r = validate(&s.ws);
        (r.issues.iter())
            .filter(|i| i.repair == Some(Repair::Pantographs))
            .count()
    };
    assert_eq!(count(), 1);
    let opts = CommitOptions {
        allow_overwrite: true,
        ..Default::default()
    };
    Repair::Pantographs
        .plan(&s.ws)
        .unwrap()
        .commit(&opts)
        .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), good);
    assert_eq!(count(), 0);
}
