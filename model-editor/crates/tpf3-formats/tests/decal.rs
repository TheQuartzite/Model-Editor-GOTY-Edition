//! Decals written into a small mod, read back through the same code as the preview.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use tpf3_formats::decal::{art::Art, files, plate, test_sheet, Decal, Fit};
use tpf3_formats::fileops;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::msh::{RawAttr, RawMesh, RawSubMesh};
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::workspace::Workspace;

/// A flat panel on the side at y = -1.5, facing -y.
fn panel(dir: &Path, name: &str, x0: f32, x1: f32) {
    let mut position = RawAttr::new("position", 3);
    for p in [
        [x0, -1.5, 0.0],
        [x1, -1.5, 0.0],
        [x1, -1.5, 3.0],
        [x0, -1.5, 3.0],
    ] {
        position.push(&p);
    }
    let mut normal = RawAttr::new("normal", 3);
    normal.push(&[0.0, -1.0, 0.0]);
    let m = RawMesh {
        attrs: vec![position, normal],
        submeshes: vec![RawSubMesh {
            indices: vec![
                ("position".into(), vec![0, 1, 2, 0, 2, 3]),
                ("normal".into(), vec![0; 6]),
            ],
            extra: vec![],
        }],
        extra: vec![],
    };
    let (src, blob) = m.write();
    fs::write(dir.join(format!("{name}.msh")), src).unwrap();
    fs::write(dir.join(format!("{name}.msh.blob")), blob).unwrap();
}

const MDL: &str = r#"function data()
return {
	version = 2,
	lods = {
		{
			node = {
				name = "root",
				transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0.5, 1, },
				children = {
					{ name = "body", mesh = "msh/body.msh", materials = { "mat/body.mtl", }, transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 0, 0, 1, }, },
					{ name = "door", mesh = "msh/door.msh", materials = { "mat/body.mtl", }, animations = { open = { type = "KEYFRAME", params = { keyframes = { } } } } },
				},
			},
			visibleFrom = 0, visibleTo = 100,
		},
		{
			node = { name = "body", mesh = "msh/body.msh", materials = { "mat/body.mtl" } },
			visibleFrom = 100, visibleTo = 1000,
		},
	},
	metadata = { },
}
end
"#;

struct Mod {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    file: PathBuf,
}

impl Mod {
    fn new() -> Mod {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("my_bus");
        let v = root.join("content/vehicle/bus/my_bus");
        for d in ["msh", "mat"] {
            fs::create_dir_all(v.join(d)).unwrap();
        }
        fs::write(root.join("mod.json"), r#"{"modId":"my_bus","revision":1}"#).unwrap();
        fs::write(
            v.join("mat/body.mtl"),
            r#"function data() return { type = "PHYSICAL", params = { } } end"#,
        )
        .unwrap();
        panel(&v.join("msh"), "body", -4.0, 0.0);
        panel(&v.join("msh"), "door", 2.0, 3.0);
        let file = v.join("my_bus.mdl");
        fs::write(&file, MDL).unwrap();
        Mod {
            _tmp: tmp,
            root,
            file,
        }
    }

    fn ws(&self) -> Workspace {
        Workspace::new(&self.root)
    }

    fn mdl(&self) -> Mdl {
        Mdl::parse(fs::read_to_string(&self.file).unwrap()).unwrap()
    }

    fn list(&self) -> Vec<files::Saved> {
        let ws = self.ws();
        files::list(&ws, &ModelLocation::find(&ws, &self.file), &self.mdl())
    }

    fn save(&self, d: &Decal, old: Option<&files::Saved>) -> (files::Plan, fileops::Done) {
        let ws = self.ws();
        let loc = ModelLocation::find(&ws, &self.file);
        let art = Art::new(image::RgbaImage::from_pixel(
            200,
            100,
            image::Rgba([250, 200, 0, 255]),
        ))
        .unwrap();
        let p = files::save(&ws, &loc, &self.mdl(), d, &art, old, &HashSet::new()).unwrap();
        let backups = self.root.parent().unwrap().join("backups");
        let done =
            fileops::write_files("saved".into(), p.changes.clone(), &backups, vec![]).unwrap();
        (p, done)
    }

    /// Every file of the mod with its contents.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(d: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for e in fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() {
                    walk(&e.path(), out);
                } else {
                    out.push((e.path(), fs::read(e.path()).unwrap()));
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.root, &mut v);
        v.sort();
        v
    }
}

/// Over the seam between the body (which ends at x = 2) and the door.
fn decal() -> Decal {
    Decal {
        name: "Yellow logo!".into(),
        center: [2.0, -1.5, 2.0],
        width: 2.0,
        height: 1.0,
        fit: Fit::Surface,
        // Kept with the other settings.
        area: Some([10, 20, 200, 100]),
        ..Default::default()
    }
}

#[test]
fn saves_onto_every_lod_and_follows_the_door() {
    let m = Mod::new();
    let (plan, _) = m.save(&decal(), None);
    // LOD 1 has only the body, 2 m further back there: nothing is behind the decal.
    assert!(
        plan.notes.len() == 1 && plan.notes[0].contains("LOD 1"),
        "{:?}",
        plan.notes
    );
    let mdl = m.mdl();

    // LOD 0: beside the still body with its placement, but on the moving door.
    let paths: Vec<String> = mdl.nodes(0).iter().map(|n| n.node_path.clone()).collect();
    assert_eq!(
        paths,
        [
            "root",
            "root/body",
            "root/door",
            "root/door/decal_yellow_logo_p2",
            "root/decal_yellow_logo"
        ]
    );
    assert_eq!(mdl.nodes(1).len(), 1);

    // The preview puts it together: 5 mm off the panel, image the right way up.
    let ws = m.ws();
    let loc = ModelLocation::find(&ws, &m.file);
    let sc = scene::build(&ws, &loc, &mdl, 0);
    assert!(
        sc.problems.iter().all(|p| p.contains("body.mtl")),
        "{:?}",
        sc.problems
    );
    let parts: Vec<_> = sc
        .parts
        .iter()
        .filter(|p| p.mesh_path.contains("decal"))
        .collect();
    assert_eq!(parts.len(), 2);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in &parts {
        for (v, uv) in p.positions.iter().zip(&p.uvs) {
            assert!((v[1] + 1.505).abs() < 1e-4, "{v:?}");
            assert!((uv[0] - (v[0] - 1.0) / 2.0).abs() < 1e-4, "{v:?} {uv:?}");
            assert!((uv[1] - (2.5 - v[2])).abs() < 1e-4, "{v:?} {uv:?}");
            (lo, hi) = (lo.min(v[0]), hi.max(v[0]));
        }
        assert_eq!(p.normals[0], [0.0, -1.0, 0.0]);
        let mat = &sc.materials[p.material.unwrap()];
        assert!(mat.transparent && mat.albedo.is_some());
    }
    assert!((lo - 1.0).abs() < 1e-4 && (hi - 3.0).abs() < 1e-4);
    // Its settings come back.
    let l = m.list();
    assert_eq!((l.len(), &l[0].decal), (1, &decal()));

    // And the mod still passes Validate as far as the decal is concerned.
    let r = tpf3_formats::validate::validate(&ws);
    let about: Vec<_> = r
        .issues
        .iter()
        .filter(|i| format!("{i:?}").contains("decal"))
        .collect();
    assert!(about.is_empty(), "{about:?}");
}

#[test]
fn says_when_a_lod_has_no_surface_there() {
    let m = Mod::new();
    let mut d = decal();
    d.center = [1.0, -1.5, 2.0];
    d.width = 0.5;
    let (plan, _) = m.save(&d, None);
    assert!(plan.notes[0].contains("LOD 1"), "{:?}", plan.notes);
    d.center = [1.0, -9.0, 2.0];
    let ws = m.ws();
    let loc = ModelLocation::find(&ws, &m.file);
    let art = Art::new(image::RgbaImage::from_pixel(
        8,
        8,
        image::Rgba([1; 4].map(|_| 255)),
    ))
    .unwrap();
    let e = files::save(&ws, &loc, &m.mdl(), &d, &art, None, &HashSet::new()).unwrap_err();
    assert!(e.contains("no surface"), "{e}");
}

#[test]
fn undo_edit_and_remove_leave_nothing_behind() {
    let m = Mod::new();
    let before = m.snapshot();
    let backups = m.root.parent().unwrap().join("backups");
    let (_, done) = m.save(&decal(), None);
    let saved = m.snapshot();
    fileops::undo(&done, &backups, vec![]).unwrap();
    assert_eq!(m.snapshot(), before);

    // Move it off the door: the door's mesh goes, the names stay.
    m.save(&decal(), None);
    assert_eq!(m.snapshot(), saved);
    let old = m.list().remove(0);
    let mut d = decal();
    d.center[0] = 0.0;
    d.both_sides = true;
    let (_, done) = m.save(&d, Some(&old));
    let l = m.list();
    assert_eq!((l.len(), &l[0].decal), (1, &d));
    assert!(!m
        .snapshot()
        .iter()
        .any(|(p, _)| p.to_string_lossy().contains("_p2")));
    assert_eq!(m.mdl().nodes(0).len(), 4);
    fileops::undo(&done, &backups, vec![]).unwrap();
    assert_eq!(m.snapshot(), saved);

    // Removing it gives back the model as it was.
    let ws = m.ws();
    let loc = ModelLocation::find(&ws, &m.file);
    let ch = files::remove(&ws, &loc, &m.mdl(), &m.list()[0]).unwrap();
    fileops::write_files("removed".into(), ch, &backups, vec![]).unwrap();
    let names = |s: &[(PathBuf, Vec<u8>)]| s.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
    assert_eq!(names(&m.snapshot()), names(&before));
    assert_eq!(m.mdl().nodes(0), Mdl::parse(MDL).unwrap().nodes(0));
}

#[test]
fn a_decal_another_model_uses_is_left_for_it() {
    let m = Mod::new();
    m.save(&decal(), None);
    let copy = m.file.with_file_name("copy.mdl");
    fs::copy(&m.file, &copy).unwrap();
    let ws = m.ws();
    let loc = ModelLocation::find(&ws, &m.file);
    let ch = files::remove(&ws, &loc, &m.mdl(), &m.list()[0]).unwrap();
    assert_eq!(ch.len(), 1, "only the model changes");
    // Changing it makes new files instead of changing the other model's.
    let old = m.list().remove(0);
    let mut d = decal();
    d.gloss = 0.9;
    let (p, _) = m.save(&d, Some(&old));
    assert!(p.changes.iter().all(|(_, c)| c.is_some()));
    assert!(old.mtl_file.is_file());
    assert!(m.list()[0].material.contains("decal_yellow_logo_2"));
}

#[test]
fn decals_saved_by_older_versions_are_still_found() {
    let m = Mod::new();
    m.save(&decal(), None);
    let mtl = m.list()[0].mtl_file.clone();
    let text = fs::read_to_string(&mtl).unwrap();
    // The game sees nothing before the function, as in shipped materials.
    assert!(text.starts_with("function data()"), "{text}");
    let (code, settings) = text.split_once("-- Made by").unwrap();
    let settings = settings.lines().nth(1).unwrap();
    fs::write(&mtl, format!("{settings}\n{code}")).unwrap();
    assert_eq!(m.list()[0].decal, decal());
}

#[test]
fn the_test_sheet_goes_on_and_comes_off_again() {
    let m = Mod::new();
    let before = m.snapshot();
    let backups = m.root.parent().unwrap().join("backups");
    let ws = m.ws();
    let loc = ModelLocation::find(&ws, &m.file);
    let mut d = decal();
    (d.center[0], d.width) = (0.0, 3.0);
    // Twice: the second replaces the first.
    for _ in 0..2 {
        let p = test_sheet::save(&ws, &loc, &m.mdl(), &d, &HashSet::new()).unwrap();
        fileops::write_files("test".into(), p.changes, &backups, vec![]).unwrap();
    }
    let mdl = m.mdl();
    let placed = mdl.placed_nodes(0);
    let test: Vec<_> = placed
        .iter()
        .filter(|n| n.node_path.contains("decaltest_"))
        .collect();
    assert_eq!(test.len(), 9);
    let copy = test.iter().find(|n| n.node_path.ends_with("copy")).unwrap();
    // The body, 3 m high, floats half a metre over itself.
    assert_eq!(copy.mesh, "msh/body.msh");
    assert!((copy.world[14] - 4.0).abs() < 1e-4 && (copy.world[12] - 2.0).abs() < 1e-4);
    assert_eq!(
        test_sheet::meshes(&mdl).len(),
        8 + mdl
            .placed_nodes(1)
            .iter()
            .filter(|n| n.mesh.contains("decaltest"))
            .count()
    );
    // They aren't listed as decals, and everything they need is there.
    assert!(m.list().is_empty());
    let r = tpf3_formats::validate::validate(&ws);
    let about: Vec<_> = r
        .issues
        .iter()
        .filter(|i| format!("{i:?}").contains("decaltest"))
        .collect();
    assert!(about.is_empty(), "{about:?}");

    let ch = test_sheet::remove(&loc, &mdl).unwrap();
    fileops::write_files("removed".into(), ch, &backups, vec![]).unwrap();
    let names = |s: &[(PathBuf, Vec<u8>)]| s.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
    assert_eq!(names(&m.snapshot()), names(&before));
    assert_eq!(m.mdl().nodes(0), Mdl::parse(MDL).unwrap().nodes(0));
    assert_eq!(m.mdl().nodes(1), Mdl::parse(MDL).unwrap().nodes(1));
}

#[test]
fn a_nameplate_is_solid_in_one_piece_and_can_be_changed() {
    let m = Mod::new();
    let before = m.snapshot();
    // Mostly on the body, a little over the door.
    let d = Decal {
        name: "Nameplate".into(),
        center: [1.0, -1.5, 2.0],
        width: 1.8,
        height: 0.3,
        plate: Some(plate::Plate {
            raised: plate::Raised::Nothing,
            ..Default::default()
        }),
        lettering: Some(Default::default()),
        ..Default::default()
    };
    m.save(&d, None);
    let mdl = m.mdl();
    let made: Vec<String> = (0..2)
        .flat_map(|l| mdl.nodes(l))
        .map(|n| n.node_path)
        .filter(|p| p.contains("decal"))
        .collect();
    assert_eq!(made[0], "root/decal_nameplate");
    assert!(made.iter().all(|p| !p.contains("door")), "{made:?}");

    let saved = m.list();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].decal, d);
    let mtl = fs::read_to_string(&saved[0].mtl_file).unwrap();
    assert!(mtl.contains("type = \"PHYSICAL\"") && mtl.contains("map_albedo ="));

    // The preview shows it standing 10 mm off the panel.
    let ws = m.ws();
    let sc = scene::build(&ws, &ModelLocation::find(&ws, &m.file), &mdl, 0);
    let part = sc
        .parts
        .iter()
        .find(|p| p.mesh_path.contains("decal"))
        .unwrap();
    let front = part.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    assert!((front + 1.51).abs() < 1e-3, "{front}");

    // Flat again, then gone: nothing is left behind.
    let flat = Decal { plate: None, ..d };
    m.save(&flat, Some(&saved[0]));
    let saved = m.list();
    assert_eq!(saved[0].decal, flat);
    assert!(fs::read_to_string(&saved[0].mtl_file)
        .unwrap()
        .contains("PHYS_TRANSPARENT"));
    let ws = m.ws();
    let gone = files::remove(&ws, &ModelLocation::find(&ws, &m.file), &m.mdl(), &saved[0]).unwrap();
    fileops::write_files("removed".into(), gone, &m.root.with_file_name("b2"), vec![]).unwrap();
    assert_eq!(m.snapshot().len(), before.len());
}

/// Drawn before a bodyside of a see-through type, soft edges show the scenery.
#[test]
fn a_flat_decal_is_drawn_after_the_body_and_hides_nothing() {
    let m = Mod::new();
    m.save(&decal(), None);
    let files = m.snapshot();
    let is_decals = |p: &Path| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with("decal_") && name.ends_with(".mtl")
    };
    let (_, text) = files.iter().find(|(p, _)| is_decals(p)).unwrap();
    let mtl = String::from_utf8_lossy(text);
    for part in [
        "order = 100,",
        "sorted = true,",
        "disableDepthAndNormalWrite = true,",
    ] {
        assert!(mtl.contains(part), "{part}\n{mtl}");
    }
}
