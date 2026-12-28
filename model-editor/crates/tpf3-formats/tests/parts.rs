//! Taking parts out of models and bringing parts in, on small mods in a temp folder.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use tpf3_formats::fileops;
use tpf3_formats::mdl::{Mdl, IDENTITY};
use tpf3_formats::mdl_edit::world_of;
use tpf3_formats::msh;
use tpf3_formats::panto;
use tpf3_formats::parts::{self, AddSpec, Copy, RemoveOptions, SourceModel, Target};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::workspace::Workspace;

/// Two separate squares (two triangles each) in sub-mesh 0, one triangle in
/// sub-mesh 1. Positions and UVs have their own index lists.
fn mesh() -> (String, Vec<u8>) {
    let mut blob: Vec<u8> = Vec::new();
    let mut pos: Vec<f32> = Vec::new();
    for x in [0.0f32, 5.0] {
        for (a, b) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            pos.extend([x + a, b, 0.0]);
        }
    }
    let uv: Vec<f32> = vec![0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];
    pos.iter()
        .chain(&uv)
        .for_each(|v| blob.extend(v.to_le_bytes()));
    let lists: [&[u32]; 4] = [
        &[0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
        &[0, 1, 2, 0, 2, 3, 0, 1, 2, 0, 2, 3],
        &[0, 1, 4],
        &[0, 1, 2],
    ];
    let mut at = Vec::new();
    for l in lists {
        at.push(format!(
            "{{ count = {}, offset = {} }}",
            l.len() * 4,
            blob.len()
        ));
        l.iter().for_each(|v| blob.extend(v.to_le_bytes()));
    }
    let src = format!(
        "function data() return {{ -- made by hand
  subMeshes = {{
    {{ indices = {{ position = {}, uv0 = {} }} }},
    {{ indices = {{ position = {}, uv0 = {} }} }},
  }},
  vertexAttr = {{ position = {{ count = 96, numComp = 3, offset = 0 }}, uv0 = {{ count = 32, numComp = 2, offset = 96 }} }},
}} end",
        at[0], at[1], at[2], at[3]
    );
    (src, blob)
}

const CAR: &str = r#"function data()
return {
	version = 2,
	boundingInfo = { bbMax = { 10, 1.5, 4 }, bbMin = { -10, -1.5, 0 } },
	lods = {
		{
			node = {
				name = "RootNode",
				children = {
					{ name = "body", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } },
					-- the lamp, a comment, with commas
					{
						name = "lamp", -- its name
						mesh = "msh/a.msh",
						materials = { "mat/a.mtl", "mat/a.mtl" }, -- last
					},
					{ name = "bogie_1", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 7,0,0.5,1 }, children = {
						{ name = "axle_1", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } },
						{ name = "shoe", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } }
					} },
					{ name = "bogie_2", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -7,0,0.5,1 } } -- the back one
				},
			},
			visibleFrom = 0, visibleTo = 100,
		},
		{ node = { name = "RootNode", children = {
			{ name = "body", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } },
			{ name = "lamp_lod1", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } },
		} }, visibleFrom = 100, visibleTo = 500 },
	},
	metadata = {
		railVehicle = { config = { axles = { "axle_1" } } },
		lightSourceList = { lights = {
			{ meshId = "body", type = "POINT" },
			{ meshId = "lamp", type = "SPOT", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 1,0,0,1 } },
		} },
	},
}
end
"#;

const DONOR: &str = r#"function data() return {
	version = 2,
	lods = { { node = { name = "RootNode", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 100,0,0,1 }, children = {
		{ name = "lamp", mesh = "msh/a.msh", materials = { "mat/a.mtl", "::/vehicle/train/lights.mtl" },
			transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 2,0,0,1 },
			animations = {
				front_forward_parts_on = { type = "FILE_REF", params = { id = "::/vehicle/shared/ani/on.ani" } },
				["blink_lights_left_on"] = { type = "FILE_REF", params = { id = "ani/x.ani" } },
			},
			children = { { name = "glass", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } } } },
	} }, visibleFrom = 0, visibleTo = 500 } },
	metadata = { lightSourceList = { lights = { { meshId = "lamp", type = "SPOT", strength = 3 } } } },
} end"#;

struct Setup {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    ws: Workspace,
    file: PathBuf,
    at: Resolved,
    donor: PathBuf,
    donor_at: Resolved,
}

fn write_mod(root: &Path, id: &str, rel: &str, mdl: &str) -> PathBuf {
    let dir = root.join("content/vehicle/train").join(id);
    for d in ["msh", "mat", "ani"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(
        root.join("mod.json"),
        format!(r#"{{"modId":"{id}","revision":1}}"#),
    )
    .unwrap();
    let (src, blob) = mesh();
    fs::write(dir.join("msh/a.msh"), src).unwrap();
    fs::write(dir.join("msh/a.msh.blob"), blob).unwrap();
    fs::write(dir.join("ani/x.ani"), "").unwrap();
    fs::write(
        dir.join("mat/a.mtl"),
        r#"function data() return { type = "PHYSICAL", params = { } } end"#,
    )
    .unwrap();
    fs::write(dir.join(rel), mdl).unwrap();
    dir.join(rel)
}

fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my_car");
    let file = write_mod(&root, "my_car", "car.mdl", CAR);
    let other = tmp.path().join("donor");
    let donor = write_mod(&other, "donor", "loco.mdl", DONOR);
    let mut ws = Workspace::new(&root);
    ws.add_mod_root(&other).unwrap();
    ws.modio_ids.insert("donor".into(), "555".into());
    fs::create_dir_all(root.join("_metadata")).unwrap();
    fs::write(root.join("_metadata/modinfo.json"), r#"{ "name": "Mine" }"#).unwrap();
    let at = |id: &str, f: &str| Resolved {
        scope: Scope::Mod(id.into()),
        content_path: format!("vehicle/train/{id}/{f}"),
    };
    Setup {
        root,
        ws,
        file,
        at: at("my_car", "car.mdl"),
        donor,
        donor_at: at("donor", "loco.mdl"),
        _tmp: tmp,
    }
}

fn index(m: &Mdl, lod: usize, name: &str) -> usize {
    m.nodes(lod)
        .iter()
        .position(|n| parts::leaf(&n.node_path) == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

fn names(m: &Mdl, lod: usize) -> Vec<String> {
    m.nodes(lod)
        .iter()
        .map(|n| parts::leaf(&n.node_path).to_string())
        .collect()
}

const ALL: RemoveOptions = RemoveOptions {
    with_children: true,
    lights_and_labels: true,
};

#[test]
fn removes_a_part_with_its_light_in_every_lod() {
    let m = Mdl::parse(CAR).unwrap();
    let lamp = index(&m, 0, "lamp");
    let far = parts::twin(&m, 0, lamp, 1).unwrap();
    assert_eq!(names(&m, 1)[far], "lamp_lod1");
    let c = parts::remove_parts(
        &m,
        &[Target { lod: 0, node: lamp }, Target { lod: 1, node: far }],
        ALL,
    )
    .unwrap();
    let m2 = Mdl::parse(c.text.clone()).unwrap();
    assert_eq!(
        names(&m2, 0),
        ["RootNode", "body", "bogie_1", "axle_1", "shoe", "bogie_2"]
    );
    assert_eq!(names(&m2, 1), ["RootNode", "body"]);
    assert!(!c.text.contains("SPOT") && c.text.contains("POINT"));
    assert!(c.text.contains("-- the back one"));
}

#[test]
fn a_part_named_by_metadata_is_emptied_not_removed() {
    let m = Mdl::parse(CAR).unwrap();
    let node = index(&m, 0, "bogie_1");
    let c = parts::remove_parts(&m, &[Target { lod: 0, node }], ALL).unwrap();
    let m2 = Mdl::parse(c.text).unwrap();
    assert_eq!(names(&m2, 0), names(&m, 0));
    let left: Vec<String> = m2
        .placed_nodes(0)
        .iter()
        .map(|n| parts::leaf(&n.node_path).into())
        .collect();
    assert_eq!(left, ["body", "lamp"]);
    assert!(
        c.notes.iter().any(|n| n.contains("railVehicle")),
        "{:?}",
        c.notes
    );
}

#[test]
fn removes_neighbours_and_last_entries_cleanly() {
    let m = Mdl::parse(CAR).unwrap();
    let t = |n: &str| Target {
        lod: 0,
        node: index(&m, 0, n),
    };
    let c = parts::remove_parts(&m, &[t("body"), t("lamp"), t("shoe"), t("bogie_2")], ALL).unwrap();
    let m2 = Mdl::parse(c.text).unwrap();
    assert_eq!(names(&m2, 0), ["RootNode", "bogie_1", "axle_1"]);
}

#[test]
fn cuts_one_loose_piece_and_leaves_the_rest_byte_for_byte() {
    let s = setup();
    let (src, blob) = mesh();
    let g = msh::load_geometry(&src, &blob).unwrap();
    let ids = parts::loose_pieces(&g.submeshes[0].positions);
    assert_eq!(ids.len(), 4);
    assert!(ids[0] == ids[1] && ids[2] == ids[3] && ids[0] != ids[2]);

    let m = Mdl::parse(CAR).unwrap();
    let cut = BTreeMap::from([(0usize, HashSet::from([0usize, 1]))]);
    let lamp = index(&m, 0, "lamp");
    let c = parts::cut_pieces(&s.ws, &s.file, &s.at, &m, 0, &[(lamp, cut)]).unwrap();
    let done = c.commit(&s.file, CAR, &s.root.join("bak"), vec![]).unwrap();
    let dir = s.file.parent().unwrap().join("msh");
    let new = fs::read_to_string(dir.join("a_cut.msh")).unwrap();
    let new_blob = fs::read(dir.join("a_cut.msh.blob")).unwrap();
    assert_eq!(new_blob.len(), blob.len());
    assert_eq!(new_blob[..128], blob[..128], "vertices untouched");
    assert!(new.contains("-- made by hand"));
    let g2 = msh::load_geometry(&new, &new_blob).unwrap();
    assert_eq!(g2.submeshes[0].positions, g.submeshes[0].positions[6..]);
    assert_eq!(g2.submeshes[0].uvs, g.submeshes[0].uvs[6..]);
    assert_eq!(g2.submeshes[1].positions, g.submeshes[1].positions);
    // Only the lamp uses it, and Undo puts everything back.
    let now = Mdl::parse(fs::read_to_string(&s.file).unwrap()).unwrap();
    let uses: Vec<String> = now
        .placed_nodes(0)
        .into_iter()
        .filter(|n| n.mesh == "msh/a_cut.msh")
        .map(|n| n.node_path)
        .collect();
    assert_eq!(uses, ["RootNode/lamp"]);
    fileops::undo(&done, &s.root.join("bak"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&s.file).unwrap(), CAR);
    assert!(!dir.join("a_cut.msh").exists() && !dir.join("a_cut.msh.blob").exists());

    // Everything cut from a sub-mesh leaves one triangle with no area.
    let all = BTreeMap::from([(1usize, HashSet::from([0usize]))]);
    let (t, b) = parts::cut_mesh(&src, &blob, &all).unwrap();
    let g = msh::load_geometry(&t, &b).unwrap();
    assert_eq!(g.submeshes[1].positions, vec![[0.0; 3]; 3]);
}

#[test]
fn refuses_to_cut_shared_triangle_lists() {
    let (src, blob) = mesh();
    // Sub-mesh 1 reads sub-mesh 0's list.
    let shared = src.replace(
        "{ count = 12, offset = 224 }",
        "{ count = 12, offset = 128 }",
    );
    assert_ne!(shared, src);
    let cut = BTreeMap::from([(0usize, HashSet::from([0usize]))]);
    assert!(parts::cut_mesh(&shared, &blob, &cut)
        .unwrap_err()
        .contains("share"));
}

#[test]
fn brings_a_part_in_from_another_mod() {
    let s = setup();
    let m = Mdl::parse(CAR).unwrap();
    let d = Mdl::parse(DONOR).unwrap();
    let lamp = index(&d, 0, "lamp");
    let from = SourceModel {
        file: &s.donor,
        at: &s.donor_at,
        mdl: &d,
    };
    let g = parts::geometry(&s.ws, &from, 0, &[lamp], true);
    assert_eq!((g.lo[0], g.hi[0]), (102.0, 108.0));
    let place = parts::placement(g.center(), [9.0, 0.5, 2.0], [0.0; 3], 1.0);
    let back = parts::other_place(&place, g.center(), true, false, false);
    let spec = AddSpec {
        from,
        nodes: vec![lamp],
        with_children: true,
        lods: vec![0, 1],
        copies: vec![
            Copy {
                place,
                parent: "bogie_1".into(),
                other_end: false,
                other_side: false,
                always_shown: false,
            },
            Copy {
                place: back,
                parent: "bogie_2".into(),
                other_end: true,
                other_side: false,
                always_shown: false,
            },
        ],
        lights: true,
    };
    let c = parts::add_parts(&s.ws, &s.at, &m, &spec).unwrap();
    let m2 = Mdl::parse(c.text.clone()).unwrap();
    // Names don't clash with the lamp that was there, and are the same in both LODs.
    for lod in [0, 1] {
        for n in ["lamp_2", "glass", "lamp_3", "glass_2"] {
            assert!(
                names(&m2, lod).iter().any(|x| x == n),
                "{n} in {:?}",
                names(&m2, lod)
            );
        }
    }
    let i = index(&m2, 0, "lamp_2");
    assert_eq!(m2.nodes(0)[i].node_path, "RootNode/bogie_1/lamp_2");
    // The centre (105 in its own model, 3 from the node) lands where it was asked to.
    let w = world_of(&m2, 0, i);
    let p = parts::apply(&w, [3.0, 0.5, 0.0]);
    assert!((p[0] - 9.0).abs() < 1e-5 && (p[1] - 0.5).abs() < 1e-5 && (p[2] - 2.0).abs() < 1e-5);
    let w = world_of(&m2, 0, index(&m2, 0, "lamp_3"));
    let p = parts::apply(&w, [3.0, 0.5, 0.0]);
    assert!(
        (p[0] + 9.0).abs() < 1e-5 && (p[1] - 0.5).abs() < 1e-5,
        "{p:?}"
    );
    assert!((w[0] + 1.0).abs() < 1e-6, "turned round");
    // Far LOD without the bogie: on the root, same place.
    let w = world_of(&m2, 1, index(&m2, 1, "lamp_2"));
    assert!((parts::apply(&w, [3.0, 0.5, 0.0])[0] - 9.0).abs() < 1e-5);
    // Paths, events, light, box, dependency.
    assert!(c.text.contains("\"donor::/vehicle/train/donor/msh/a.msh\""));
    assert!(c.text.contains("\"::/vehicle/train/lights.mtl\""));
    assert!(c.text.contains("\"donor::/vehicle/train/donor/ani/x.ani\""));
    // `front` is the end that leads, so the lamp at the other end shines there when
    // the train runs backwards.
    assert!(c.text.contains("front_backward_parts_on"));
    assert_eq!(c.text.matches("strength = 3").count(), 2);
    assert!(c.text.contains("meshId = \"lamp_3\""));
    assert_eq!(m2.bounding_box().unwrap().1[0], 12.0);
    let (lo, hi) = m2.bounding_box().unwrap();
    for p in tpf3_formats::model_checks::light_positions(&m2)
        .iter()
        .rev()
        .take(2)
    {
        assert!(
            (0..3).all(|k| p[k] >= lo[k] && p[k] <= hi[k]),
            "light {p:?} outside"
        );
    }
    let (_, _, mj) = c.mod_files[0].clone();
    assert!(c.mod_files[1].2.contains("\"555\""), "its Mod.io number");
    assert!(mj.contains("\"donor\""));
    // It writes, loads in the preview and undoes.
    let done = c.commit(&s.file, CAR, &s.root.join("bak"), vec![]).unwrap();
    let loc = ModelLocation::find(&s.ws, &s.file);
    let sc = scene::build(&s.ws, &loc, &m2, 0);
    assert!(
        !sc.problems.iter().any(|p| p.contains(".msh")),
        "{:?}",
        sc.problems
    );
    fileops::undo(&done, &s.root.join("bak"), vec![]).unwrap();
    assert_eq!(fs::read_to_string(&s.file).unwrap(), CAR);
}

#[test]
fn duplicates_a_part_of_the_same_model_without_a_dependency() {
    let s = setup();
    let m = Mdl::parse(CAR).unwrap();
    let shoe = index(&m, 0, "shoe");
    let spec = AddSpec {
        from: SourceModel {
            file: &s.file,
            at: &s.at,
            mdl: &m,
        },
        nodes: vec![shoe],
        with_children: false,
        lods: vec![0],
        copies: vec![Copy {
            place: IDENTITY,
            parent: String::new(),
            other_end: false,
            other_side: true,
            always_shown: false,
        }],
        lights: false,
    };
    let c = parts::add_parts(&s.ws, &s.at, &m, &spec).unwrap();
    assert!(c.mod_files.is_empty());
    let m2 = Mdl::parse(c.text).unwrap();
    let n = m2
        .placed_nodes(0)
        .into_iter()
        .find(|n| n.node_path.ends_with("shoe_2"))
        .unwrap();
    assert_eq!(n.mesh, "msh/a.msh");
    assert_eq!(&n.world[12..15], &[7.0, 0.0, 0.5]);
}

#[test]
fn finds_the_other_bogie_and_places_the_other_side() {
    let m = Mdl::parse(CAR).unwrap();
    let other = |end, side| {
        parts::counterpart(&m, "bogie_1", move |p| parts::across(p, end, side)).unwrap()
    };
    assert_eq!(other(true, false), "bogie_2");
    assert_eq!(other(false, true), "bogie_1");
    let pivot = [1.0, 0.0, 0.0];
    let place = parts::placement(pivot, [5.0, 1.2, 0.3], [0.0; 3], 1.0);
    for (end, side, sideways, turned) in [
        (false, true, true, true),
        (true, true, true, true),
        (true, false, true, false),
        (true, true, false, true),
        (false, true, false, false),
    ] {
        let o = parts::other_place(&place, pivot, end, side, sideways);
        let p = parts::apply(&o, pivot);
        assert!((p[0] - if end { -5.0 } else { 5.0 }).abs() < 1e-9);
        assert!((p[1] - if side { -1.2 } else { 1.2 }).abs() < 1e-9);
        assert_eq!(o[0] < 0.0, turned);
    }
}

/// A loco with a two-part pantograph and what raises it, and one at the back.
const ELECTRIC: &str = r#"function data() return {
	version = 2,
	lods = { { node = { name = "RootNode", children = {
		{ name = "body", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" } },
		{ name = "arm_low", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" },
			transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 3,0,4,1 },
			animations = { pantograph = { type = "FILE_REF", params = { id = "ani/x.ani" } } },
			children = { { name = "arm_high", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" },
				animations = { pantograph = { type = "FILE_REF", params = { id = "ani/x.ani" } } } } } },
		{ name = "panto_base", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" },
			transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 3,0,3.9,1 } },
		{ name = "Pantograph_2", mesh = "msh/a.msh", materials = { "mat/a.mtl", "mat/a.mtl" },
			transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, -9,0,3.9,1 } },
	} }, visibleFrom = 0, visibleTo = 500 } },
	metadata = { transformatorConfig = {
		transformator = { name = "/vehicle/train/donor/raise.trf" },
		params = { pantographMin = 4.5, pantographMax = 6.0, pantographOffsetFromCenter = 5 },
	} },
} end"#;

#[test]
fn a_pantograph_brings_what_raises_it() {
    let s = setup();
    fs::write(&s.donor, ELECTRIC).unwrap();
    let from = Mdl::parse(ELECTRIC).unwrap();
    let source = SourceModel {
        file: &s.donor,
        at: &s.donor_at,
        mdl: &from,
    };
    assert!(panto::has_one(&s.ws, &s.donor_at));
    assert!(!panto::has_one(&s.ws, &s.at));
    let mut each = panto::each(&s.ws, &source);
    assert_eq!(each.len(), 2, "one at each end");
    let first = each.swap_remove(0);
    let got: Vec<_> = first
        .iter()
        .map(|i| parts::leaf(&from.nodes(0)[*i].node_path).to_string())
        .collect();
    assert_eq!(got, ["arm_low", "panto_base"]);

    let car = Mdl::parse(CAR).unwrap();
    // 2 m further back and 0.4 m lower than on its own loco.
    let mut place = IDENTITY;
    (place[12], place[14]) = (-2.0, -0.4);
    let spec = AddSpec {
        from: source,
        nodes: first,
        with_children: true,
        lods: vec![0],
        copies: vec![Copy {
            place,
            parent: "body".into(),
            other_end: false,
            other_side: false,
            always_shown: false,
        }],
        lights: false,
    };
    let c = parts::add_parts(&s.ws, &s.at, &car, &spec).unwrap();
    let m = Mdl::parse(c.text.clone()).unwrap();
    let conf = m
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("transformatorConfig"))
        .unwrap();
    let p = conf.get_table("params").unwrap();
    let n = |k: &str| p.get(k).unwrap().as_number().unwrap();
    assert_eq!(
        [
            n("pantographMin"),
            n("pantographMax"),
            n("pantographOffsetFromCenter")
        ],
        [4.1, 5.6, 3.0]
    );
    assert_eq!(
        conf.get_table("transformator").unwrap().get_str("name"),
        Some("donor::/vehicle/train/donor/raise.trf")
    );
    let ids: Vec<_> = m.nodes(0);
    assert_eq!(ids.iter().filter(|n| !n.animations.is_empty()).count(), 2);

    // Settings the model already has are kept.
    let again = parts::add_parts(&s.ws, &s.at, &m, &spec).unwrap();
    assert_eq!(again.text.matches("pantographMin").count(), 1);
    assert!(again.notes.iter().any(|n| n.contains("were kept")));
}

/// The Class 395's: one fixed shape up and one down, shown by the direction of travel.
#[test]
fn a_pantograph_that_swaps_by_direction_can_stay_up() {
    let s = setup();
    let part = |name: &str, on: &str, z: f64| {
        format!(
            r#"{{ name = "{name}", mesh = "msh/a.msh", materials = {{ "mat/a.mtl", "mat/a.mtl" }},
                animations = {{
                    {on}_parts_off = {{ params = {{ id = "::/vehicle/shared/ani/{on}_parts_off.ani" }}, type = "FILE_REF" }},
                    {on}_parts_on = {{ params = {{ id = "::/vehicle/shared/ani/{on}_parts_on.ani" }}, type = "FILE_REF" }},
                    drive = {{ params = {{ id = "ani/drive.ani" }}, type = "FILE_REF" }},
                }},
                transf = {{ 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 3, 0, {z}, 1 }} }},"#
        )
    };
    let text = format!(
        "function data() return {{ version = 2, lods = {{ {{ node = {{ name = \"RootNode\", children = {{ {}{}{} }} }} }} }} }} end",
        part("panto_down", "front_forward", 4.0),
        part("panto_up", "back_backward", 5.0),
        part("panto_up_2", "inner_backward", 5.0),
    );
    fs::write(&s.donor, &text).unwrap();
    let from = Mdl::parse(text).unwrap();
    let source = || SourceModel {
        file: &s.donor,
        at: &s.donor_at,
        mdl: &from,
    };
    let each = panto::each(&s.ws, &source());
    assert_eq!(each.len(), 1);
    assert_eq!(each[0].len(), 3);
    let up = panto::always_up(&s.ws, &source(), &each[0]).unwrap();
    assert_eq!(up.len(), 1);
    assert_eq!(parts::leaf(&from.nodes(0)[up[0]].node_path), "panto_up");
    let spec = AddSpec {
        from: source(),
        nodes: up,
        with_children: true,
        lods: vec![0],
        copies: vec![Copy {
            place: IDENTITY,
            parent: "body".into(),
            other_end: false,
            other_side: false,
            always_shown: true,
        }],
        lights: false,
    };
    let c = parts::add_parts(&s.ws, &s.at, &Mdl::parse(CAR).unwrap(), &spec).unwrap();
    let m = Mdl::parse(c.text).unwrap();
    let new = m
        .nodes(0)
        .into_iter()
        .find(|n| n.node_path.ends_with("panto_up"))
        .unwrap();
    let events: Vec<_> = new.animations.iter().map(|(e, _)| e.as_str()).collect();
    assert_eq!(events, ["drive"], "other animations stay");
}
