//! Making models lean, changing it and taking it out, on a small mod in a temp folder.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use tpf3_formats::anim::Track;
use tpf3_formats::fileops;
use tpf3_formats::mdl::{mat_mul, Mdl};
use tpf3_formats::parts::Change;
use tpf3_formats::scene::ModelLocation;
use tpf3_formats::tilt::{self, Now, Settings};
use tpf3_formats::workspace::Workspace;

const I: &str = "transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, }";

/// A scaled root, bogies in between the body's parts, two parts of one name,
/// comments, and seats by name and by number.
fn car() -> String {
    format!(
        r#"function data()
return {{
	lods = {{
		{{ node = {{ name = "RootNode", children = {{
--body
			{{ name = "body", mesh = "b.msh", {I} , children = {{ {{ name = "door", mesh = "d.msh", transf = {{ 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 1, 1, 1 }} }} }} }},
			{{ name = "bogie_1", transf = {{ 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 7, 0, 0, 1 }}, children = {{
				{{ mesh = "frame.msh", {I} }}, {{ name = "a1", mesh = "w.msh", {I} }}, {{ name = "a2", mesh = "w.msh", {I} }} }} }}, -- the front bogie
--details
			{{ name = "coupling", mesh = "c.msh", {I} }},{{ name = "coupling", mesh = "c.msh", transf = {{ -1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1 }} }},
			{{ name = "panto_arm", mesh = "p.msh", {I} }},
			{{ name = "roof", mesh = "r.msh", {I} }}, -- the last of the body
			{{ name = "bogie_2", transf = {{ -1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0, -7, 0, 0, 1 }}, children = {{
				{{ mesh = "frame.msh", {I} }}, {{ name = "a3", mesh = "w.msh", {I} }}, {{ name = "a4", mesh = "w.msh", {I} }} }} }}
		}}, transf = {{ 0.97, 0, 0, 0, 0, 0.97, 0, 0, 0, 0, 0.97, 0, 0, 0, 0.1, 1 }} }}, visibleFrom = 0, visibleTo = 200 }},
		{{ node = {{ name = "RootNode", {I}, children = {{ {{ name = "far", mesh = "far.msh", {I} }} }} }}, visibleFrom = 200, visibleTo = 900 }},
	}},
	metadata = {{
		transportVehicle = {{ carrier = "RAIL" }},
		landVehicle = {{ topSpeed = 50 }},
		railVehicle = {{ config = {{ axles = {{ "a1", "a2", "a3", "a4" }}, fakeBogies = {{ }} }} }},
		seatProvider = {{ seats = {{ {{ group = "RootNode" }}, {{ group = 0 }}, {{ group = "bogie_1" }}, {{ group = 3 }}, {{ group = 7 }} }} }},
		labelList = {{ labels = {{ {{ childId = "" }}, {{ childId = "body" }} }} }},
		transformatorConfig = {{ skipFromLod = 1, transformator = {{ name = "::/vehicle/train/shared/default_train.trf" }} }},
	}},
	version = 2,
}}
end
"#
    )
}

struct Mod {
    dir: PathBuf,
    ws: Workspace,
    file: PathBuf,
}

impl Mod {
    fn new(name: &str, with_game: bool) -> Mod {
        let dir = std::env::temp_dir().join(format!("tilt-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let m = dir.join("mods/me_car_1");
        fs::create_dir_all(m.join("content/vehicle/train/car")).unwrap();
        fs::write(m.join("mod.json"), r#"{ "id": "me_car_1" }"#).unwrap();
        let file = m.join("content/vehicle/train/car/car.mdl");
        fs::write(&file, car()).unwrap();
        let mut ws = Workspace::new(&m);
        if with_game {
            // Loose files stand in for the game's archives.
            let ani = dir.join("game/base/content/vehicle/shared/ani/tilt.ani");
            fs::create_dir_all(ani.parent().unwrap()).unwrap();
            let row = |d: f64| {
                let (s, c) = d.to_radians().sin_cos();
                format!("{{ 1,0,0,0, 0,{c},{s},0, 0,{},{c},0, 0,0,0,1 }}", -s)
            };
            let mut f = fs::File::create(&ani).unwrap();
            write!(
                f,
                "function data() return {{ times = {{ 0, 2500, 5000 }}, transfs = {{ {}, {}, {} }} }} end",
                row(9.0),
                row(0.0),
                row(-9.0)
            )
            .unwrap();
            assert!(ws.set_game_dir(&dir.join("game")));
        }
        Mod { dir, ws, file }
    }

    fn mdl(&self) -> Mdl {
        Mdl::parse(fs::read_to_string(&self.file).unwrap()).unwrap()
    }

    fn plan(&self, s: &Settings) -> Result<Change, String> {
        tilt::plan(
            &self.ws,
            &ModelLocation::find(&self.ws, &self.file),
            &self.mdl(),
            s,
        )
    }

    fn remove(&self, mdl: &Mdl) -> Result<Change, String> {
        tilt::remove(&self.ws, &ModelLocation::find(&self.ws, &self.file), mdl)
    }

    fn save(&self, c: Change) -> fileops::Done {
        let before = self.mdl().file.src;
        c.commit(&self.file, &before, &self.dir.join("backup"), Vec::new())
            .unwrap()
    }
}

impl Drop for Mod {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn settings(angle: Option<f64>) -> Settings {
    Settings {
        choices: BTreeMap::new(),
        angle,
        height: 1.2,
        level_pantographs: true,
        curve_speed: None,
    }
}

type Drawn = Vec<(String, String, [f64; 16])>;

/// Every mesh with its node's name and place, at rest or `t` ms into the tilt.
fn drawn(mdl: &Mdl, lod: usize, lean: Option<(&Track, f64)>) -> Drawn {
    let nodes = mdl.nodes(lod);
    let mut world: Vec<[f64; 16]> = Vec::new();
    for n in &nodes {
        let mut m = n.local;
        if let Some((track, t)) = lean {
            if n.animations.iter().any(|(e, _)| e == tilt::ANIMATION) {
                m = mat_mul(&m, &track.sample(t));
            }
        }
        world.push(match n.parent {
            Some(p) => mat_mul(&world[p], &m),
            None => m,
        });
    }
    let mut out: Drawn = mdl
        .placed_nodes(lod)
        .into_iter()
        .map(|p| {
            let name = p.node_path.rsplit('/').next().unwrap().to_string();
            (name, p.mesh, world[p.node])
        })
        .collect();
    out.sort_by(|a, b| (&a.0, &a.1, a.2[0] as i64).cmp(&(&b.0, &b.1, b.2[0] as i64)));
    out
}

fn same(a: &Drawn, b: &Drawn) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        // Unnamed nodes are called by their number, which may change.
        assert_eq!(x.1, y.1);
        near(&x.2, &y.2, &x.0);
    }
}

fn near(a: &[f64; 16], b: &[f64; 16], what: &str) {
    for k in 0..16 {
        assert!((a[k] - b[k]).abs() < 1e-4, "{what}: {a:?} {b:?}");
    }
}

fn track(m: &Mod, written: &str) -> Track {
    let loc = ModelLocation::find(&m.ws, &m.file);
    let keys = tilt::read_ani(&m.ws, &loc, written).expect("the .ani is there");
    let src = tpf3_formats::anim::AnimSource::File {
        forward: true,
        id: written.into(),
    };
    Track::new(&src, Some(keys)).unwrap()
}

/// The name of the node each seat is on, however it is written.
fn seats(mdl: &Mdl) -> Vec<String> {
    let nodes = mdl.nodes(0);
    let meta = mdl.table().get_table("metadata").unwrap();
    let list = meta.get_table("seatProvider").unwrap();
    list.get_table("seats")
        .unwrap()
        .array()
        .map(|s| {
            let t = s.as_table().unwrap();
            t.get_str("group").map(str::to_string).unwrap_or_else(|| {
                let i = t.get_number("group").unwrap() as usize;
                nodes[i].node_path.rsplit('/').next().unwrap().to_string()
            })
        })
        .collect()
}

#[test]
fn the_body_leans_and_the_bogies_stay() {
    let m = Mod::new("leans", true);
    let before = m.mdl();
    let c = m.plan(&settings(None)).unwrap();
    assert!(c.files.is_empty(), "the game's own animation needs no file");
    let after = Mdl::parse(c.text.clone()).unwrap();
    // Nothing moves at rest, in any LOD.
    for lod in 0..2 {
        same(&drawn(&before, lod, None), &drawn(&after, lod, None));
    }
    let t = track(&m, tilt::GAME_ANI);
    let rest = drawn(&after, 0, None);
    let full = drawn(&after, 0, Some((&t, 0.0)));
    let lean = tilt::lean_matrix(1.2, 9.0);
    for (r, f) in rest.iter().zip(&full) {
        let stays = ["frame.msh", "w.msh", "p.msh"].contains(&r.1.as_str());
        let want = if stays { r.2 } else { mat_mul(&lean, &r.2) };
        near(&f.2, &want, &r.0);
    }
    same(&drawn(&after, 0, Some((&t, 2500.0))), &rest);
    let text = &c.text;
    assert!(text.contains(tilt::TILTING_SCRIPT) && !text.contains("default_train.trf"));
    assert!(
        text.contains("--body") && text.contains("--details"),
        "{text}"
    );
    assert!(text.contains("skipFromLod = 1"));
    assert!(matches!(tilt::now(&after), Now::Ours { height, .. } if (height - 1.2).abs() < 1e-4));
}

#[test]
fn seats_and_labels_follow_the_body() {
    let m = Mod::new("seats", true);
    let before = seats(&m.mdl());
    // Written by number: 0 is the root, 3 a bogie, 7 a coupling.
    assert_eq!(
        before,
        ["RootNode", "RootNode", "bogie_1", "bogie_1", "coupling"]
    );
    let c = m.plan(&settings(None)).unwrap();
    let after = Mdl::parse(c.text).unwrap();
    assert_eq!(
        seats(&after),
        ["tilt_body", "tilt_body", "bogie_1", "bogie_1", "coupling"]
    );
    assert!(after.file.src.contains(r#"childId = "tilt_body""#));
    assert!(after.file.src.contains(r#"childId = "body""#));
    let back = Mdl::parse(m.remove(&after).unwrap().text).unwrap();
    assert_eq!(seats(&back), before);
}

#[test]
fn another_angle_is_scaled_from_the_games_and_can_be_changed_undone_and_removed() {
    let m = Mod::new("angle", true);
    let before = m.mdl();
    let mut s = settings(Some(6.0));
    s.curve_speed = Some(tilt::FAST_CURVES);
    let done = m.save(m.plan(&s).unwrap());
    let ani = m.file.with_file_name("ani").join("tilt_6.ani");
    assert!(ani.is_file());
    let t = track(&m, "ani/tilt_6.ani");
    near(&t.sample(0.0), &tilt::lean_matrix(0.0, 6.0), "6 degrees");
    near(
        &t.sample(5000.0),
        &tilt::lean_matrix(0.0, -6.0),
        "the other way",
    );
    let one = m.mdl();
    assert_eq!(tilt::curve_speed(&one), Some(1.25));

    // Changing it doesn't stack a second pair of nodes, and leaves the rest as ticked.
    let mut s = settings(Some(12.0));
    s.height = 0.5;
    s.choices.insert("coupling".into(), false);
    let done2 = m.save(m.plan(&s).unwrap());
    let two = m.mdl();
    assert_eq!(
        two.file.src.matches("\"tilt_pivot\"").count(),
        2,
        "one a LOD"
    );
    assert_eq!(tilt::curve_speed(&two), None);
    let up = tilt::upright(&two).unwrap();
    assert!(up.leaned.contains("roof") && !up.leaned.contains("coupling"));
    for (lod, was) in up.was.iter().enumerate() {
        let (new, old) = (up.mdl.nodes(lod), two.nodes(lod));
        for (i, k) in was.iter().enumerate() {
            let name = |p: &str| p.rsplit('/').next().unwrap().to_string();
            let (a, b) = (name(&new[i].node_path), name(&old[*k].node_path));
            assert!(a == b || a.starts_with('#'), "{a} {b}");
        }
    }

    let gone = Mdl::parse(m.remove(&two).unwrap().text).unwrap();
    assert_eq!(tilt::now(&gone), Now::Upright);
    for lod in 0..2 {
        same(&drawn(&before, lod, None), &drawn(&gone, lod, None));
    }
    assert!(gone.file.src.contains("default_train.trf"));

    fileops::undo(&done2, &m.dir.join("backup"), Vec::new()).unwrap();
    assert_eq!(m.mdl().file.src, one.file.src);
    fileops::undo(&done, &m.dir.join("backup"), Vec::new()).unwrap();
    assert_eq!(m.mdl().file.src, before.file.src);
    assert!(!ani.exists());
}

#[test]
fn articulated_sections_lean_each_on_their_own() {
    let m = Mod::new("sections", true);
    let part = |n: &str, x: i32| {
        format!(
            "{{ name = \"{n}_grp\", transf = {{ 1,0,0,0, 0,1,0,0, 0,0,1,0, {x},0,0,1 }}, children = {{ {{ name = \"{n}_body\", mesh = \"{n}.msh\", {I} }}, {{ name = \"{n}_bogie\", {I}, children = {{ {{ name = \"{n}_a\", mesh = \"w.msh\", {I} }} }} }} }} }}"
        )
    };
    let src = format!(
        "function data() return {{ lods = {{ {{ node = {{ name = \"RootNode\", {I}, children = {{ {}, {}, {{ name = \"mid_grp\", {I}, children = {{ {{ name = \"mid_body\", mesh = \"m.msh\", {I} }} }} }} }} }} }} }}, version = 2, metadata = {{ railVehicle = {{ config = {{ axles = {{ \"front_a\", \"back_a\" }}, fakeBogies = {{ {{ {{ group = \"mid_grp\", position = 1, offset = 0 }} }} }} }} }} }} }} end",
        part("front", 5),
        part("back", -5)
    );
    fs::write(&m.file, src).unwrap();
    let c = m.plan(&settings(None)).unwrap();
    let after = Mdl::parse(c.text).unwrap();
    let t = track(&m, tilt::GAME_ANI);
    let lean = tilt::lean_matrix(1.2, 9.0);
    let rest = drawn(&after, 0, None);
    for (r, f) in rest.iter().zip(&drawn(&after, 0, Some((&t, 0.0)))) {
        let want = if r.1 == "w.msh" {
            r.2
        } else {
            mat_mul(&lean, &r.2)
        };
        near(&f.2, &want, &r.0);
    }
    // The nodes the game places on the track stay where they were in the tree.
    let paths: Vec<String> = after.nodes(0).into_iter().map(|n| n.node_path).collect();
    for p in [
        "RootNode/front_grp",
        "RootNode/mid_grp",
        "RootNode/back_grp",
    ] {
        assert!(paths.iter().any(|x| x == p), "{paths:?}");
    }
    assert!(
        after.file.src.contains("transformatorConfig"),
        "it had none"
    );
}

#[test]
fn without_the_game_only_its_own_angle_works() {
    let m = Mod::new("nogame", false);
    assert!(m.plan(&settings(None)).is_ok());
    assert!(m
        .plan(&settings(Some(5.0)))
        .unwrap_err()
        .contains("game folder"));
}

#[test]
fn says_what_it_cant_do_and_keeps_a_custom_script_to_put_back() {
    let m = Mod::new("limits", true);
    let base = car();
    fs::write(&m.file, base.replace("\"RAIL\"", "\"TRAM\"")).unwrap();
    assert!(m.plan(&settings(None)).unwrap_err().contains("TRAM"));

    fs::write(
        &m.file,
        base.replace("::/vehicle/train/shared/default_train.trf", "steam.trf"),
    )
    .unwrap();
    let c = m.plan(&settings(None)).unwrap();
    assert!(
        c.notes.iter().any(|n| n.contains("steam.trf")),
        "{:?}",
        c.notes
    );
    let gone = m.remove(&Mdl::parse(c.text).unwrap()).unwrap().text;
    assert!(gone.contains("name = \"steam.trf\"") && !gone.contains("scriptBeforeTilt"));

    // The pantograph tool's own script runs another: one that tilts can stay.
    let panto = base.replace(
        "::/vehicle/train/shared/default_train.trf",
        "pantograph_over_car.trf",
    );
    fs::write(&m.file, panto).unwrap();
    let c = m.plan(&settings(None)).unwrap();
    assert!(c.notes[0].contains("pantographs"), "{:?}", c.notes);
    let script = m.file.with_file_name("pantograph_over_car.trf.lua");
    fs::write(script, "-- runs ::/vehicle/train/shared/tilting_train.trf").unwrap();
    let c = m.plan(&settings(None)).unwrap();
    assert!(c.notes.is_empty() && c.text.contains("pantograph_over_car.trf"));

    // One whose author made it lean already.
    let own = r#"mesh = "r.msh", animations = { drive = { type = "FILE_REF", params = { id = "x.ani" } }, tilt = { type = "FILE_REF", params = { id = "ani/mine.ani" } } }"#;
    fs::write(
        &m.file,
        base.replace("mesh = \"r.msh\"", own)
            .replace("default_train", "tilting_train"),
    )
    .unwrap();
    assert_eq!(tilt::now(&m.mdl()), Now::Authored(vec!["roof".into()]));
    assert!(m.plan(&settings(None)).is_err());
    let gone = Mdl::parse(m.remove(&m.mdl()).unwrap().text).unwrap();
    assert_eq!(tilt::now(&gone), Now::Upright);
    assert!(gone.file.src.contains("x.ani") && gone.file.src.contains("default_train"));

    let none = BTreeMap::from(["body", "coupling", "roof"].map(|n| (n.to_string(), false)));
    fs::write(&m.file, base).unwrap();
    let s = Settings {
        choices: none,
        ..settings(None)
    };
    assert!(m.plan(&s).unwrap_err().contains("ticked"));
}

/// The car with a pantograph that hangs on the body and one of its own, both rigged.
fn electric() -> String {
    let arm = |n: u32| {
        format!(
            r#"{{ name = "pantograph{n}_head", mesh = "h.msh", {I}, animations = {{ raise_pantograph_{n} = {{ type = "FILE_REF", params = {{ id = "ani/h{n}.ani" }} }} }} }}"#
        )
    };
    car()
        .replace(
            r#"{ name = "door","#,
            &format!(
                r#"{{ name = "current_collector", mesh = "base.msh", transf = {{ -1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0, 3, 0, 3.8, 1 }}, children = {{ {} }} }}, {{ name = "door","#,
                arm(1)
            ),
        )
        .replace(
            r#"{ name = "far","#,
            &format!(r#"{{ name = "far_body", mesh = "fb.msh", transf = {{ 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0.5, 1 }}, children = {{ {{ name = "current_collector", mesh = "far_p.msh", {I} }} }} }}, {{ name = "far","#),
        )
        .replace(
            "skipFromLod = 1,",
            r#"skipFromLod = 1, params = { pantograph1Event = "raise_pantograph_1", pantograph1Node = "current_collector" },"#,
        )
        .replace("{ group = 7 }", "{ group = 7 }, { group = 4 }")
}

/// Nodes keep their places at rest; only `level` meshes keep them in a full lean too.
fn check_lean(m: &Mod, before: &Mdl, after: &Mdl, level: &[&str]) {
    let t = track(m, tilt::GAME_ANI);
    let lean = tilt::lean_matrix(1.2, 9.0);
    for lod in 0..2 {
        let rest = drawn(after, lod, None);
        same(&drawn(before, lod, None), &rest);
        for (r, f) in rest.iter().zip(&drawn(after, lod, Some((&t, 0.0)))) {
            let stays = level.contains(&r.1.as_str());
            let want = if stays { r.2 } else { mat_mul(&lean, &r.2) };
            near(&f.2, &want, &r.0);
        }
    }
}

#[test]
fn pantographs_on_the_body_stay_under_the_wire() {
    let m = Mod::new("panto", true);
    // The rig's own script is there and tilts.
    fs::write(
        &m.file,
        electric().replace(
            "::/vehicle/train/shared/default_train.trf",
            "pantograph_over_tilting_train.trf",
        ),
    )
    .unwrap();
    let before = m.mdl();
    let names = ["current_collector", "panto_arm"];
    assert_eq!(tilt::pantographs(&before), names);
    let parts = tilt::candidates(&before);
    assert!(parts.iter().all(|p| !names.contains(&p.name.as_str())));

    // As 0.5.44 left it: with the body.
    let mut s = settings(None);
    s.level_pantographs = false;
    let old = Mdl::parse(m.plan(&s).unwrap().text).unwrap();
    assert!(tilt::pantographs_lean(&old));
    check_lean(&m, &before, &old, &["frame.msh", "w.msh"]);

    let level = [
        "frame.msh",
        "w.msh",
        "p.msh",
        "base.msh",
        "h.msh",
        "far_p.msh",
    ];
    let new = Mdl::parse(m.plan(&settings(None)).unwrap().text).unwrap();
    assert!(!tilt::pantographs_lean(&new));
    check_lean(&m, &before, &new, &level);
    assert_eq!(seats(&new)[4..], seats(&before)[4..], "by number");
    // What the preview shows is what the model does.
    for lod in 0..2 {
        let on = tilt::leaning(&before, lod, &settings(None), &Default::default());
        for n in before.placed_nodes(lod) {
            assert_eq!(
                on[n.node],
                !level.contains(&n.mesh.as_str()),
                "{}",
                n.node_path
            );
        }
    }

    // A pantograph put on a model that leans already, and changing one that does.
    let keep = |mdl: &Mdl| {
        let loc = ModelLocation::find(&m.ws, &m.file);
        tilt::keep_on_wire(&m.ws, &loc, mdl, None, &mut Change::default()).unwrap()
    };
    let kept = Mdl::parse(keep(&old).unwrap()).unwrap();
    check_lean(&m, &before, &kept, &level);
    assert_eq!(seats(&kept), seats(&new));
    assert!(keep(&kept).is_none());
    fs::write(&m.file, &old.file.src).unwrap();
    let again = Mdl::parse(m.plan(&settings(None)).unwrap().text).unwrap();
    check_lean(&m, &before, &again, &level);

    let gone = Mdl::parse(m.remove(&new).unwrap().text).unwrap();
    assert_eq!(tilt::now(&gone), Now::Upright);
    for lod in 0..2 {
        same(&drawn(&before, lod, None), &drawn(&gone, lod, None));
    }
}

#[test]
fn a_body_that_holds_a_pantographs_arms_still_leans() {
    // As the Pantographs tool of 0.5.44 left one that was part of the body's mesh.
    let m = Mod::new("oldrig", true);
    let arm = format!(r#"{{ name = "pantograph1_head", mesh = "h.msh", {I} }}, "#);
    let src = car().replace(r#"{ name = "door","#, &(arm + r#"{ name = "door","#));
    fs::write(&m.file, src).unwrap();
    let before = m.mdl();
    assert!(tilt::pantograph_in_body(&before));
    assert_eq!(tilt::pantographs(&before), ["panto_arm"]);
    let after = Mdl::parse(m.plan(&settings(None)).unwrap().text).unwrap();
    check_lean(&m, &before, &after, &["frame.msh", "w.msh", "p.msh"]);
}
