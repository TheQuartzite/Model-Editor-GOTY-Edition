//! Importing `.fbx` files that Blender 5 exported (`tests/fbx`), into mods in a temp
//! folder. The demo is a 10 m box with a door, a mirrored and stretched mirror, two
//! wheels that share a mesh, a spotlight, a seat and a collider.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use tpf3_formats::fbx::build::{self, Choice, Import, Spec, Target};
use tpf3_formats::fbx::textures::Cache;
use tpf3_formats::fbx::{self, Files};
use tpf3_formats::fileops;
use tpf3_formats::material::Catalog;
use tpf3_formats::mdl::{mat_mul, Mdl};
use tpf3_formats::msh::{self, RawMesh};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::validate::{validate, Severity};
use tpf3_formats::workspace::Workspace;

const PATH: &str = "vehicle/train/demo/demo.mdl";

struct Test {
    dir: PathBuf,
    ws: Workspace,
    cat: Catalog,
    cache: Cache,
    skip: BTreeSet<String>,
    materials: BTreeMap<String, Choice>,
    clips: BTreeMap<String, String>,
}

impl Test {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tpf3-fbx-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("me_demo_1");
        fs::create_dir_all(root.join("content")).unwrap();
        fs::write(
            root.join("mod.json"),
            r#"{ "modId": "me_demo_1", "revision": 1 }"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("_metadata")).unwrap();
        fs::write(root.join("_metadata/modinfo.json"), r#"{ "name": "Demo" }"#).unwrap();
        Test {
            ws: Workspace::new(&root),
            dir,
            cat: Catalog::default(),
            cache: Cache::default(),
            skip: BTreeSet::new(),
            materials: BTreeMap::new(),
            clips: [("open_doors_left".to_string(), "open_doors_left".to_string())].into(),
        }
    }

    fn open(&self, name: &str) -> Files {
        fbx::open(&fixture(name), &self.cat).unwrap()
    }

    fn build(&self, files: &Files, target: Target, turn: f64, scale: f64) -> Import {
        let spec = Spec {
            files,
            target,
            turn,
            scale,
            skip: &self.skip,
            materials: &self.materials,
            clips: &self.clips,
            overwrite_materials: false,
            preview: None,
        };
        build::build(&self.ws, &self.cat, &self.cache, &spec).unwrap()
    }

    fn model(&self, files: &Files, turn: f64, scale: f64) -> Import {
        let target = Target::Model {
            path: PATH,
            title: "Demo",
            ranges: &[],
        };
        self.build(files, target, turn, scale)
    }

    fn commit(&self, i: Import, before: Option<&str>) -> fileops::Done {
        i.commit(&self.ws, before, &self.dir.join("backup"), vec![])
            .unwrap()
    }

    fn mdl(&self) -> Mdl {
        Mdl::parse(fs::read_to_string(self.file(PATH)).unwrap()).unwrap()
    }

    fn file(&self, p: &str) -> PathBuf {
        self.ws.current.content_dir().join(p)
    }

    /// The box round a part in the model's space, and whether its faces point away
    /// from its middle.
    fn bounds(&self, m: &Mdl, lod: usize, name: &str) -> ([f64; 3], [f64; 3], bool) {
        let p = m
            .placed_nodes(lod)
            .into_iter()
            .find(|p| p.node_path.rsplit('/').next() == Some(name))
            .unwrap_or_else(|| panic!("no {name} in LOD {lod}"));
        let f = self.file(&format!("vehicle/train/demo/{}", p.mesh));
        let raw = RawMesh::read(
            &fs::read_to_string(&f).unwrap(),
            &fs::read(msh::blob_path(&f.to_string_lossy())).unwrap(),
        )
        .unwrap();
        world_box(&raw, &p.world)
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fbx")
        .join(name)
}

fn apply(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

fn world_box(raw: &RawMesh, world: &[f64; 16]) -> ([f64; 3], [f64; 3], bool) {
    let get = |a: &str, i: u32| {
        let v = raw.attr(a).unwrap().get(i as usize).unwrap();
        [v[0] as f64, v[1] as f64, v[2] as f64]
    };
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let pos = raw.attr("position").unwrap();
    for i in 0..pos.len() {
        let p = apply(world, get("position", i as u32));
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let mut outward = true;
    for s in &raw.submeshes {
        let (ps, ns) = (s.get("position").unwrap(), s.get("normal").unwrap());
        for (t, n) in ps.as_chunks::<3>().0.iter().zip(ns.as_chunks::<3>().0) {
            let [a, b, c] = [0, 1, 2].map(|i| apply(world, get("position", t[i])));
            let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let (u, v) = (sub(b, a), sub(c, a));
            let face = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let mut turn = *world;
            turn[12..15].fill(0.0);
            let normal = apply(&turn, get("normal", n[0]));
            outward &= dot(face, sub(a, mid)) > 0.0 && dot(normal, sub(a, mid)) > 0.0;
        }
    }
    (lo, hi, outward)
}

fn close(a: [f64; 3], b: [f64; 3]) {
    let near = (0..3).all(|k| (a[k] - b[k]).abs() < 2e-3);
    assert!(near, "{a:?} should be {b:?}");
}

/// The boxes that Blender gives for the same objects.
fn check(t: &Test, m: &Mdl) {
    for (name, lo, hi) in [
        ("body", [-5.0, -1.5, 1.0], [5.0, 1.5, 3.0]),
        ("door_left", [1.5, 1.45, 1.1], [2.5, 1.55, 2.9]),
        ("mirror", [3.8164, 1.4765, 2.7], [4.1836, 1.9235, 3.3]),
        ("wheel", [-3.5, 0.9, 0.0], [-2.5, 1.1, 1.0]),
        ("wheel_001", [2.5, 0.9, 0.0], [3.5, 1.1, 1.0]),
    ] {
        let (a, b, outward) = t.bounds(m, 0, name);
        close(a, lo);
        close(b, hi);
        assert!(outward, "{name} is inside out");
    }
}

fn no_errors(ws: &Workspace) {
    let r = validate(ws);
    let bad: Vec<_> = r
        .issues
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| f.message.clone())
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_blender_export_becomes_a_model() {
    let t = Test::new("new");
    let files = t.open("demo_lod0.fbx");
    assert_eq!(files.lods.len(), 2, "the LOD beside it comes along");
    assert_eq!(files.clips, ["open_doors_left"]);
    let i = t.model(&files, 0.0, 1.0);
    assert_eq!(i.lods, [(60, 5), (12, 1)]);
    let done = t.commit(i, None);
    let m = t.mdl();
    check(&t, &m);
    assert_eq!(m.bounding_box().unwrap().0, [-5.0, -1.5, 0.0]);
    // Both wheels are the same file.
    let placed = m.placed_nodes(0);
    let mesh = |n: &str| {
        &placed
            .iter()
            .find(|p| p.node_path.ends_with(n))
            .unwrap()
            .mesh
    };
    assert_eq!(mesh("wheel"), mesh("wheel_001"));
    no_errors(&t.ws);
    fileops::undo(&done, &t.dir.join("backup"), vec![]).unwrap();
    assert!(t.ws.current.content_files().is_empty());
}

#[test]
fn both_ways_blender_turns_the_axes_give_the_same_model() {
    let t = Test::new("baked");
    let i = t.model(&t.open("baked.fbx"), 0.0, 1.0);
    t.commit(i, None);
    check(&t, &t.mdl());
}

#[test]
fn turning_and_scaling_keep_the_parts_together() {
    let t = Test::new("turn");
    let i = t.model(&t.open("demo_lod0.fbx"), 90.0, 2.0);
    t.commit(i, None);
    let m = t.mdl();
    let (lo, hi, outward) = t.bounds(&m, 0, "door_left");
    // (x, y) goes to (-y, x), twice as large.
    close(lo, [-3.1, 3.0, 2.2]);
    close(hi, [-2.9, 5.0, 5.8]);
    assert!(outward);
}

#[test]
fn an_animation_ends_where_blender_ends_it() {
    let t = Test::new("ani");
    for (turn, scale) in [(0.0, 1.0), (90.0, 2.0)] {
        let i = t.model(&t.open("demo_lod0.fbx"), turn, scale);
        let ani = &i.files["vehicle/train/demo/ani/open_doors_left/door_left.ani"];
        let text = String::from_utf8(ani.clone()).unwrap();
        let a = tpf3_formats::anim::parse_ani(&text).unwrap();
        let m = Mdl::parse(i.text.clone()).unwrap();
        let door = m
            .placed_nodes(0)
            .into_iter()
            .find(|p| p.node_path.ends_with("door_left"))
            .unwrap();
        let end = mat_mul(&door.world, &a.last().unwrap().1);
        let want = match turn {
            0.0 => [3.0, 1.6, 2.0],
            _ => [-3.2, 6.0, 4.0],
        };
        close([end[12], end[13], end[14]], want);
        assert_eq!(a[0].0, 0.0);
        close([a[0].1[12], a[0].1[13], a[0].1[14]], [0.0; 3]);
    }
}

#[test]
fn importing_again_changes_the_shape_and_keeps_the_details() {
    let t = Test::new("again");
    let files = t.open("demo_lod0.fbx");
    t.commit(t.model(&files, 0.0, 1.0), None);
    let edited = fs::read_to_string(t.file(PATH))
        .unwrap()
        .replace("\"Demo\"", "\"Renamed by hand\"");
    fs::write(t.file(PATH), &edited).unwrap();
    let before = t.ws.current.content_files();
    t.commit(t.model(&files, 0.0, 1.1), None);
    let text = fs::read_to_string(t.file(PATH)).unwrap();
    assert!(text.contains("Renamed by hand"));
    assert_eq!(
        before,
        t.ws.current.content_files(),
        "files are replaced, not doubled"
    );
    let m = t.mdl();
    close(t.bounds(&m, 0, "body").1, [5.5, 1.65, 3.3]);
    no_errors(&t.ws);
}

#[test]
fn parts_go_into_a_model_or_replace_its_own() {
    let mut t = Test::new("parts");
    let files = t.open("demo_lod0.fbx");
    t.commit(t.model(&files, 0.0, 1.0), None);
    let m = t.mdl();
    let at = Resolved {
        scope: Scope::Current,
        content_path: PATH.into(),
    };
    let target = |replace| Target::Parts {
        at: &at,
        mdl: &m,
        parent: "body",
        position: [0.0, 0.0, 1.0],
        lods: &[0, 1],
        replace,
    };
    t.skip = ["body", "wheel", "wheel_001", "mirror"]
        .map(String::from)
        .into();
    let i = t.build(&files, target(false), 0.0, 1.0);
    let before = m.file.src.clone();
    t.commit(i, Some(&before));
    let new = t.mdl();
    let (lo, hi, outward) = t.bounds(&new, 0, "door_left_2");
    close(lo, [1.5, 1.45, 2.1]);
    close(hi, [2.5, 1.55, 3.9]);
    assert!(outward);
    check(&t, &new);
    no_errors(&t.ws);

    fs::write(t.file(PATH), &before).unwrap();
    let i = t.build(&files, target(true), 0.0, 1.5);
    assert_eq!(i.what, "Replaced door_left");
    t.commit(i, Some(&before));
    let new = t.mdl();
    // Where the part is stays the model's business.
    let (lo, hi, _) = t.bounds(&new, 0, "door_left");
    close(lo, [1.25, 1.425, 0.65]);
    close(hi, [2.75, 1.575, 3.35]);
    assert_eq!(new.placed_nodes(0).len(), m.placed_nodes(0).len());
}

#[test]
fn a_material_of_the_same_name_is_not_mistaken_for_it() {
    let t = Test::new("mat");
    let files = t.open("demo_lod0.fbx");
    let mat = t.file("vehicle/train/demo/mat/paint.mtl");
    fs::create_dir_all(mat.parent().unwrap()).unwrap();
    fs::write(&mat, "-- of another model").unwrap();
    t.commit(t.model(&files, 0.0, 1.0), None);
    let text = fs::read_to_string(t.file(PATH)).unwrap();
    assert!(text.contains("mat/paint_2.mtl") && !text.contains("mat/paint.mtl"));
    // Imported again, the model's own ones stay as they were set up.
    let own = t.file("vehicle/train/demo/mat/steel.mtl");
    let set_up = fs::read_to_string(&own).unwrap() + "-- changed by hand";
    fs::write(&own, &set_up).unwrap();
    t.commit(t.model(&files, 0.0, 1.0), None);
    assert_eq!(fs::read_to_string(&own).unwrap(), set_up);
}

/// Both LODs, and the pictures, are inside the one file.
#[test]
fn one_file_can_hold_every_lod_and_picture() {
    let t = Test::new("single");
    let files = t.open("single.fbx");
    assert_eq!(files.lods.len(), 2);
    let i = t.model(&files, 0.0, 1.0);
    assert!(i.notes.is_empty(), "{:?}", i.notes);
    t.commit(i, None);
    let m = t.mdl();
    let names = |lod| -> Vec<String> {
        let placed = m.placed_nodes(lod).into_iter();
        placed
            .map(|p| p.node_path.rsplit('/').next().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(0), ["body", "hatch"]);
    assert_eq!(names(1), ["body"]);
    let mtl = fs::read_to_string(t.file("vehicle/train/demo/mat/shell.mtl")).unwrap();
    for map in ["map_albedo", "map_metal_gloss_ao", "map_normal"] {
        assert!(mtl.contains(map), "no {map} in {mtl}");
    }
    assert!(t.file("vehicle/train/demo/mat/tex/bump.tga").is_file());
    no_errors(&t.ws);
}
