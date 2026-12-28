//! End-to-end: repaint a vehicle from another mod, write it, and validate the result.

use std::fs;
use std::path::Path;

use tpf3_formats::livery::{model_materials, plan_livery, LiverySpec, Source, TextureChoice};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::modjson::{ModInfo, ModJson};
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::validate::validate;
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{ChangeKind, CommitOptions};

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const MDL: &str = r#"function data()
-- original author's comment stays
return {
	version = 2,
	lods = {
		{
			node = {
				name = "root",
				children = {
					{ name = "body", mesh = "msh/body_lod0.msh", materials = { "mat/body.mtl", "mat/glass.mtl" } },
					{ name = "wheels", mesh = "/shared/wheel.msh", materials = { "::/shared/wheel.mtl" } },
				},
			},
			visibleFrom = 0, visibleTo = 1000,
		},
		{ node = { name = "body", mesh = "msh/body_lod1.msh", materials = { "mat/body.mtl", "mat/glass.mtl" } }, visibleFrom = 1000, visibleTo = 4000 },
	},
	metadata = {
		description = { name = _("VEHICLE_BUS_NAME"), description = _("VEHICLE_BUS_DESC") },
		availability = { yearFrom = 1995, yearTo = 0 },
		soundConfig = { soundSet = { name = "sound/bus.snd" } },
		transformatorConfig = { transformator = { name = "bus.trf" } },
	},
}
end
"#;

const BODY_MTL: &str = r#"function data()
return {
	params = {
		map_albedo_opacity = { fragmentSamplers = { albedoOpacityTex = { fileName = "tex/body_alb.dds", type = "TWOD" } } },
		map_normal = { fragmentSamplers = { normalTex = { fileName = "tex/body_nrm.dds" } } },
		map_metal_gloss_ao = { fragmentSamplers = { metalGlossAoTex = { fileName = "tex/body_mga.dds" } } },
	},
	type = "PHYSICAL_NRML_MAP",
}
end
"#;

const SND: &str = "local u = require \"::/scripts/soundsetutil.lua\"\nfunction data()\nlocal data = u.makeSoundSet()\nreturn data\nend\n";

const MSH: &str = "function data() return { subMeshes = { {}, {} } } end";

fn original_mod(root: &Path) {
    write(
        root,
        "mod.json",
        r#"{ "modId": "someone_bus", "revision": 3 }"#,
    );
    write(
        root,
        "_metadata/modinfo.json",
        r#"{ "name": "City Bus", "authors": [ { "name": "Someone", "role": "CREATOR" } ] }"#,
    );
    write(root, "content/vehicle/bus/city/city.mdl", MDL);
    for lod in ["0", "1"] {
        write(
            root,
            &format!("content/vehicle/bus/city/msh/body_lod{lod}.msh"),
            MSH,
        );
        write(
            root,
            &format!("content/vehicle/bus/city/msh/body_lod{lod}.msh.blob"),
            "\0",
        );
    }
    write(
        root,
        "content/shared/wheel.msh",
        "function data() return { subMeshes = { {} } } end",
    );
    write(root, "content/shared/wheel.msh.blob", "\0");
    write(root, "content/vehicle/bus/city/sound/bus.snd.lua", SND);
    write(
        root,
        "content/vehicle/bus/city/bus.trf.lua",
        "function data() return { } end",
    );
    write(root, "content/vehicle/bus/city/mat/body.mtl", BODY_MTL);
    write(
        root,
        "content/vehicle/bus/city/mat/glass.mtl",
        r#"function data() return { params = {}, type = "PHYS_TRANSPARENT" } end"#,
    );
    for t in ["alb", "nrm", "mga"] {
        write(
            root,
            &format!("content/vehicle/bus/city/mat/tex/body_{t}.dds"),
            "DDS orig",
        );
    }
}

fn base_game(content: &Path) {
    write(
        content,
        "shared/wheel.mtl",
        r#"function data() return { params = {}, type = "PHYSICAL" } end"#,
    );
}

#[test]
fn repaint_from_another_mod_writes_a_valid_mod() {
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join("mods");
    original_mod(&mods.join("someone_bus_1"));
    let game = dir.path().join("game");
    base_game(&game.join("base/content"));
    let art = dir.path().join("art");
    write(&art, "red_body.dds", "DDS red");

    let mut ws = Workspace::new(mods.join("quarter_bus_red_1"));
    assert!(ws.set_game_dir(&game));
    ws.add_mods_dir(&mods);

    let src = Source {
        model: Resolved {
            scope: Scope::Mod("someone_bus".into()),
            content_path: "vehicle/bus/city/city.mdl".into(),
        },
    };
    let mats = model_materials(&ws, &src).unwrap();
    assert_eq!(mats.len(), 3, "body, glass, wheel");
    let body = mats[0].0.clone();
    assert_eq!(body.content_path, "vehicle/bus/city/mat/body.mtl");

    let spec = LiverySpec {
        mod_root: mods.join("quarter_bus_red_1"),
        mod_id: "quarter_bus_red".into(),
        mod_name: "City Bus Red".into(),
        author: "Quarter".into(),
        livery_name: "City Bus (red)".into(),
        file_stem: "city_red".into(),
        year_from: Some(2001),
        year_to: None,
        textures: vec![TextureChoice {
            material: body,
            map: "map_albedo_opacity".into(),
            file: art.join("red_body.dds"),
        }],
    };
    let out = plan_livery(&ws, &src, &spec).unwrap();
    assert_eq!(out.new_model, "vehicle/bus/city/city_red.mdl");
    let preview = out.plan.preview();
    assert!(
        preview.iter().all(|c| c.kind == ChangeKind::New),
        "{preview:#?}"
    );
    assert_eq!(
        preview.len(),
        5,
        "mdl, tex, mtl, mod.json, modinfo.json: {preview:#?}"
    );
    out.plan.commit(&CommitOptions::default()).unwrap();

    let root = mods.join("quarter_bus_red_1");
    let content = root.join("content");
    let mdl_text = fs::read_to_string(content.join("vehicle/bus/city/city_red.mdl")).unwrap();
    assert!(mdl_text.contains("-- original author's comment stays"));
    let mdl = Mdl::parse(mdl_text.clone()).unwrap();
    let mats: Vec<_> = mdl.material_refs().into_iter().map(|m| m.path).collect();
    assert_eq!(
        mats,
        [
            "mat/city_red_body.mtl",
            "someone_bus::/vehicle/bus/city/mat/glass.mtl",
            "::/shared/wheel.mtl",
            "mat/city_red_body.mtl",
            "someone_bus::/vehicle/bus/city/mat/glass.mtl",
        ]
    );
    let meshes: Vec<_> = mdl.mesh_refs().into_iter().map(|m| m.path).collect();
    assert_eq!(
        meshes[0],
        "someone_bus::/vehicle/bus/city/msh/body_lod0.msh"
    );
    assert_eq!(meshes[1], "someone_bus::/shared/wheel.msh");
    assert_eq!(mdl.name(), Some("City Bus (red)"));
    assert_eq!(mdl.availability(), (Some(2001.0), Some(0.0)));
    assert!(
        mdl_text.contains("\"someone_bus::/vehicle/bus/city/sound/bus.snd\""),
        "the repaint sounds like the original"
    );
    assert!(
        mdl_text.contains("\"someone_bus::/vehicle/bus/city/bus.trf\""),
        "the repaint moves like the original"
    );
    assert!(
        mdl_text.contains("\"VEHICLE_BUS_DESC\""),
        "non-path strings untouched"
    );

    let mtl = fs::read_to_string(content.join("vehicle/bus/city/mat/city_red_body.mtl")).unwrap();
    assert!(mtl.contains("\"tex/city_red_body_alb.dds\""));
    assert!(mtl.contains("\"someone_bus::/vehicle/bus/city/mat/tex/body_nrm.dds\""));
    assert_eq!(
        fs::read_to_string(content.join("vehicle/bus/city/mat/tex/city_red_body_alb.dds")).unwrap(),
        "DDS red"
    );

    let mj: ModJson =
        serde_json::from_str(&fs::read_to_string(root.join("mod.json")).unwrap()).unwrap();
    assert_eq!(mj.mod_id, "quarter_bus_red");
    assert!(mj.depends_on("someone_bus"));
    assert_eq!(
        mj.dependencies[0]
            .mod_info
            .as_ref()
            .unwrap()
            .display_name
            .as_deref(),
        Some("City Bus")
    );
    let mi: ModInfo =
        serde_json::from_str(&fs::read_to_string(root.join("_metadata/modinfo.json")).unwrap())
            .unwrap();
    assert_eq!(mi.authors.len(), 2);
    assert_eq!(mi.authors[1].role.as_deref(), Some("BASED_ON"));

    // The validator agrees it's correct.
    let mut check = Workspace::new(&root);
    check.set_game_dir(&game);
    check.add_mods_dir(&mods);
    let report = validate(&check);
    assert!(report.issues.is_empty(), "{:#?}", report.issues);

    // A second livery in the same mod adds files and leaves mod.json and modinfo alone.
    write(&art, "blue_body.tga", "TGA blue");
    let spec2 = LiverySpec {
        file_stem: "city_blue".into(),
        livery_name: "City Bus (blue)".into(),
        textures: vec![TextureChoice {
            file: art.join("blue_body.tga"),
            ..spec.textures[0].clone()
        }],
        ..spec
    };
    let out2 = plan_livery(&ws, &src, &spec2).unwrap();
    let kinds: Vec<_> = out2
        .plan
        .preview()
        .into_iter()
        .map(|c| {
            (
                c.path.file_name().unwrap().to_string_lossy().into_owned(),
                c.kind,
            )
        })
        .collect();
    assert!(
        kinds.contains(&("mod.json".into(), ChangeKind::Unchanged)),
        "{kinds:?}"
    );
    assert!(!kinds.iter().any(|(n, _)| n == "modinfo.json"));
    assert!(out2.notes.iter().any(|n| n.contains(".tga")));
    assert_eq!(out2.textures.len(), 1);
    assert!(out2.textures[0]
        .1
        .ends_with("mat/tex/city_blue_body_alb.tga"));

    // With no texture, only the model is copied, and it uses the original's materials.
    let spec3 = LiverySpec {
        file_stem: "city_plain".into(),
        textures: vec![],
        ..spec2
    };
    let out3 = plan_livery(&ws, &src, &spec3).unwrap();
    let new: Vec<_> = (out3.plan.preview().into_iter())
        .filter(|c| c.kind == ChangeKind::New)
        .collect();
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].path.ends_with("vehicle/bus/city/city_plain.mdl"));
}

#[test]
fn wizard_mistakes_are_explained() {
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join("mods");
    original_mod(&mods.join("someone_bus_1"));
    let mut ws = Workspace::new(dir.path().join("out"));
    ws.add_mods_dir(&mods);
    let src = Source {
        model: Resolved {
            scope: Scope::Mod("someone_bus".into()),
            content_path: "vehicle/bus/city/city.mdl".into(),
        },
    };
    write(dir.path(), "x.png", "png");
    let body = Resolved {
        scope: Scope::Mod("someone_bus".into()),
        content_path: "vehicle/bus/city/mat/body.mtl".into(),
    };
    let spec = LiverySpec {
        mod_root: dir.path().join("out"),
        mod_id: "q".into(),
        mod_name: "Q".into(),
        author: "Q".into(),
        livery_name: "Q".into(),
        file_stem: "Bad Name".into(),
        year_from: None,
        year_to: None,
        textures: vec![TextureChoice {
            material: body.clone(),
            map: "map_albedo_opacity".into(),
            file: dir.path().join("x.png"),
        }],
    };
    let e = plan_livery(&ws, &src, &spec).unwrap_err().to_string();
    assert!(e.contains("a-z"), "{e}");
    let spec = LiverySpec {
        file_stem: "ok".into(),
        ..spec
    };
    let e = plan_livery(&ws, &src, &spec).unwrap_err().to_string();
    assert!(e.contains(".dds or .tga"), "{e}");
    write(dir.path(), "x.dds", "dds");
    let spec = LiverySpec {
        textures: vec![TextureChoice {
            material: body.clone(),
            map: "map_emissive".into(),
            file: dir.path().join("x.dds"),
        }],
        ..spec
    };
    let e = plan_livery(&ws, &src, &spec).unwrap_err().to_string();
    assert!(e.contains("no map_emissive"), "{e}");
    let spec = LiverySpec {
        textures: vec![TextureChoice {
            material: body,
            map: "map_albedo_opacity".into(),
            file: dir.path().join("x.dds"),
        }],
        ..spec
    };
    // A mod.json that can't be read is never replaced with a new one.
    write(&dir.path().join("out"), "mod.json", "{ \"modId\": \"q\", ");
    let e = plan_livery(&ws, &src, &spec).unwrap_err().to_string();
    assert!(e.contains("mod.json"), "{e}");
}
