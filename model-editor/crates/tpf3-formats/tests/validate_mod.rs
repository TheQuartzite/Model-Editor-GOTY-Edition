//! End-to-end: build small mods on disk and validate them.

use std::fs;
use std::path::Path;

use tpf3_formats::path::rebase_for_copy;
use tpf3_formats::path::Scope;
use tpf3_formats::repair::Repair;
use tpf3_formats::validate::{validate, Severity};
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::CommitOptions;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const MDL: &str = r#"function data()
return {
	version = 2,
	lods = {
		{
			node = { name = "body", mesh = "msh/body_lod0.msh", materials = { "mat/body.mtl", "mat/glass.mtl" } },
			visibleFrom = 0, visibleTo = 1000,
		},
	},
	metadata = { description = { name = _("VEHICLE_BUS_NAME") } },
}
end
"#;

const BODY_MTL: &str = r#"function data()
return {
	params = {
		map_albedo_opacity = { fragmentSamplers = { albedoOpacityTex = { fileName = "tex/body_alb.dds" } } },
		map_normal = { fragmentSamplers = { normalTex = { fileName = "tex/body_nrm.dds" } } },
	},
	type = "PHYSICAL_NRML_MAP",
}
end
"#;

const GLASS_MTL: &str = r#"function data() return { params = {}, type = "PHYS_TRANSPARENT" } end"#;

const MSH: &str = "function data() return { subMeshes = { {}, {} } } end";

/// A complete, valid base mod with one bus.
fn base_mod(root: &Path, id: &str) {
    write(
        root,
        "mod.json",
        &format!(r#"{{ "modId": "{id}", "revision": 1 }}"#),
    );
    write(
        root,
        "_metadata/modinfo.json",
        r#"{ "name": "Example bus", "authors": [ { "name": "someone", "role": "CREATOR" } ] }"#,
    );
    write(root, "content/vehicle/bus/bus.mdl", MDL);
    write(root, "content/vehicle/bus/msh/body_lod0.msh", MSH);
    write(root, "content/vehicle/bus/msh/body_lod0.msh.blob", "\0");
    write(root, "content/vehicle/bus/mat/body.mtl", BODY_MTL);
    write(root, "content/vehicle/bus/mat/glass.mtl", GLASS_MTL);
    write(root, "content/vehicle/bus/mat/tex/body_alb.dds", "DDS ");
    write(root, "content/vehicle/bus/mat/tex/body_nrm.dds", "DDS ");
}

#[test]
fn a_correct_mod_has_no_problems() {
    let dir = tempfile::tempdir().unwrap();
    base_mod(dir.path(), "someone_bus");
    let r = validate(&Workspace::new(dir.path()));
    assert!(r.issues.is_empty(), "{:#?}", r.issues);
    assert_eq!((r.models_checked, r.materials_checked), (1, 2));
}

#[test]
fn every_problem_is_reported_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    base_mod(root, "Bad Id");
    fs::remove_file(root.join("_metadata/modinfo.json")).unwrap();
    // Missing texture, a .tga where a .dds is expected, missing blob, wrong material count.
    fs::remove_file(root.join("content/vehicle/bus/mat/tex/body_alb.dds")).unwrap();
    fs::rename(
        root.join("content/vehicle/bus/mat/tex/body_nrm.dds"),
        root.join("content/vehicle/bus/mat/tex/body_nrm.tga"),
    )
    .unwrap();
    fs::remove_file(root.join("content/vehicle/bus/msh/body_lod0.msh.blob")).unwrap();
    write(
        root,
        "content/vehicle/bus/msh/body_lod0.msh",
        "function data() return { subMeshes = { {} } } end",
    );
    // An unused material with a bad name and a broken file.
    write(
        root,
        "content/vehicle/bus/mat/Old Paint.mtl",
        "function data() return { type = ",
    );

    let r = validate(&Workspace::new(root));
    let msgs: Vec<String> = r
        .issues
        .iter()
        .map(|i| format!("{} {:?}:{:?} {}", i.severity, i.file, i.line, i.message))
        .collect();
    let has = |needle: &str| {
        assert!(
            msgs.iter().any(|m| m.contains(needle)),
            "missing {needle:?} in {msgs:#?}"
        )
    };
    has("modId 'Bad Id'");
    has("_metadata/modinfo.json is missing");
    has("\"tex/body_alb.dds\" not found");
    has("isn't there, but body_nrm.tga is");
    has("has no .msh.blob");
    has("lists 2 material(s) but its mesh has 1 part(s)");
    has("contains a space");
    has("contains capital letters");
    has("can't read this file");
    assert!(r.count(Severity::Error) >= 6, "{msgs:#?}");
    // Errors come first and carry line numbers where it makes sense.
    assert_eq!(r.issues[0].severity, Severity::Error);
    let tex = r
        .issues
        .iter()
        .find(|i| i.message.contains("body_alb"))
        .unwrap();
    assert_eq!(tex.line, Some(4));
}

#[test]
fn a_repaint_must_declare_its_dependency_and_can_be_checked_against_it() {
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join("mods");
    base_mod(&mods.join("someone_bus_1"), "someone_bus");

    // The repaint: a copied .mdl whose body material is ours and whose other paths
    // point back into the original mod.
    let repaint = dir.path().join("mods/quarter_bus_red_1");
    let from = "vehicle/bus/bus.mdl";
    let orig = Scope::Mod("someone_bus".into());
    let mdl = tpf3_formats::mdl::Mdl::parse(MDL).unwrap();
    let new_mdl = mdl
        .rewrite_materials(|m| {
            Some(if m.path == "mat/body.mtl" {
                "mat/body_red.mtl".to_string()
            } else {
                rebase_for_copy(&m.path, from, &orig).unwrap()
            })
        })
        .unwrap()
        .replace(
            "\"msh/body_lod0.msh\"",
            "\"someone_bus::/vehicle/bus/msh/body_lod0.msh\"",
        );
    write(&repaint, "content/vehicle/bus_red/bus_red.mdl", &new_mdl);
    write(
        &repaint,
        "content/vehicle/bus_red/mat/body_red.mtl",
        &BODY_MTL
            .replace("tex/body_alb.dds", "tex/body_red_alb.dds")
            .replace(
                "\"tex/body_nrm.dds\"",
                "\"someone_bus::/vehicle/bus/mat/tex/body_nrm.dds\"",
            ),
    );
    write(
        &repaint,
        "content/vehicle/bus_red/mat/tex/body_red_alb.dds",
        "DDS ",
    );
    write(
        &repaint,
        "_metadata/modinfo.json",
        r#"{ "name": "Red bus" }"#,
    );
    write(
        &repaint,
        "mod.json",
        r#"{ "modId": "quarter_bus_red", "revision": 1 }"#,
    );

    let mut ws = Workspace::new(&repaint);
    ws.add_mods_dir(&mods);
    let r = validate(&ws);
    assert!(r.has_errors());
    assert!(
        r.issues
            .iter()
            .any(|i| i.message.contains("mod 'someone_bus'") && i.message.contains("dependency")),
        "{:#?}",
        r.issues
    );

    write(
        &repaint,
        "mod.json",
        r#"{ "modId": "quarter_bus_red", "revision": 1, "dependencies": [ {
            "mod": { "modId": "someone_bus", "revisionMin": 1, "revisionMax": -1 },
            "modInfo": { "displayName": "Bus", "url": "" }, "loadBefore": true, "optional": false } ] }"#,
    );
    let r = validate(&ws);
    assert!(r.issues.is_empty(), "{:#?}", r.issues);

    // Without the mods folder, those references can't be checked, and we say so.
    let r = validate(&Workspace::new(&repaint));
    assert!(!r.has_errors());
    assert!(r
        .issues
        .iter()
        .any(|i| i.severity == Severity::Info && i.message.contains("not checked")));
}

#[test]
fn docs_checks_mesh_attributes_animations_and_mod_flags() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    base_mod(root, "someone_bus");
    write(
        root,
        "mod.json",
        r#"{ "modId": "someone_bus", "revision": 1, "severityRemove": "None" }"#,
    );
    // A UV1 material on a mesh without uv1, and a node animation with bad keyframes.
    write(
        root,
        "content/vehicle/bus/mat/glass.mtl",
        r#"function data() return { params = {}, type = "PHYS_TRANSPARENT_UV1_OP" } end"#,
    );
    write(
        root,
        "content/vehicle/bus/msh/body_lod0.msh",
        "function data() return { subMeshes = { {}, {} }, vertexAttr = { position = {}, uv0 = {} } } end",
    );
    write(
        root,
        "content/vehicle/bus/bus.mdl",
        &MDL.replace(
            "materials = { \"mat/body.mtl\", \"mat/glass.mtl\" } }",
            "materials = { \"mat/body.mtl\", \"mat/glass.mtl\" }, animations = {
                open = { type = \"FILE_REF\", params = { id = \"ani/open.ani\" } },
                wave = { type = \"KEYFRAME\", params = { keyframes = { { time = 100 } } } } } }",
        ),
    );
    write(
        root,
        "content/vehicle/bus/ani/open.ani",
        "function data() return { times = { 0, 500 }, transfs = { { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } } } end",
    );
    let r = validate(&Workspace::new(root));
    let msgs: Vec<String> = r
        .issues
        .iter()
        .map(|i| format!("{:?} {}", i.file, i.message))
        .collect();
    let has = |needle: &str| {
        assert!(
            msgs.iter().any(|m| m.contains(needle)),
            "missing {needle:?} in {msgs:#?}"
        )
    };
    has("requires missing mesh attribute uv1");
    has("2 times but 1 transfs");
    has("first keyframe is at 100 ms");
    has("severityRemove is \"None\"");
    assert!(
        msgs.iter()
            .any(|m| m.contains("ani/open.ani") && m.contains("transfs")),
        "{msgs:#?}"
    );
}

#[test]
fn a_texture_only_mod_is_told_about_cosmetic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    base_mod(root, "someone_paint");
    fs::remove_file(root.join("content/vehicle/bus/bus.mdl")).unwrap();
    let r = validate(&Workspace::new(root));
    assert!(
        r.issues.iter().any(|i| i.message.contains("cosmetic")),
        "{:#?}",
        r.issues
    );
}

/// Textures of the base game that materials name, as `MTL` files do.
fn mtl_with(textures: &[&str]) -> String {
    let maps: String = textures
        .iter()
        .enumerate()
        .map(|(i, t)| {
            format!("map_{i} = {{ fragmentSamplers = {{ aTex = {{ fileName = \"{t}\" }} }} }},\n")
        })
        .collect();
    format!("function data() return {{ params = {{ {maps} }}, type = \"PHYSICAL_NRML_MAP\" }} end")
}

fn zip_of(path: &Path, entries: &[(&str, &[u8])]) {
    use std::io::Write;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in entries {
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        w.start_file(*name, o).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

#[test]
fn the_games_own_textures_are_not_errors() {
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("TPF3ME_UNPACK_DIR", d.path().join("cache"));
    let my = d.path().join("my_mod");
    let dirt = "::/vehicle/shared/mat/tex/dirt_albedo.dds";
    let rust = "::/vehicle/shared/mat/tex/rust_albedo.dds";
    let set = |textures: &[&str]| {
        base_mod(&my, "my_mod");
        write(
            &my,
            "content/vehicle/bus/mat/glass.mtl",
            &mtl_with(textures),
        );
    };
    // Validates against a fresh game folder made by `make`: (errors, notes).
    let run = |name: &str, make: &dyn Fn(&Path)| {
        let game = d.path().join(name);
        fs::create_dir_all(game.join("base/content")).unwrap();
        make(&game.join("base/content"));
        let mut ws = Workspace::new(&my);
        assert!(ws.set_game_dir(&game));
        let r = validate(&ws);
        let of = |s| -> Vec<String> {
            r.issues
                .iter()
                .filter(|i| i.severity == s)
                .map(|i| i.message.clone())
                .collect()
        };
        assert_eq!(of(Severity::Warning), Vec::<String>::new(), "{name}");
        (of(Severity::Error), of(Severity::Info))
    };
    let packed = |c: &Path| {
        zip_of(
            &c.join("vehicle/shared.zip"),
            &[
                ("shared/mat/tex/dirt_albedo.dds", b"dirt-pixels"),
                ("shared/mat/tex/rust_albedo.dds", b"rust-pixels"),
            ],
        )
    };

    // Packed the way the game ships them: found, nothing to say.
    set(&[dirt, rust]);
    assert_eq!(run("packed", &packed), (vec![], vec![]));
    // Emptied by a cleaning tool, but with the marker left: unpacked again.
    for e in walk(&d.path().join("cache")) {
        if e.extension().is_some_and(|x| x == "dds") {
            fs::remove_file(e).unwrap();
        }
    }
    assert_eq!(run("packed", &|_| {}), (vec![], vec![]));

    // One damaged file: said once, as a note, and the rest still unpacks.
    let (errors, notes) = run("damaged", &|c| {
        packed(c);
        let z = c.join("vehicle/shared.zip");
        let mut b = fs::read(&z).unwrap();
        let at = b.windows(4).position(|w| w == b"dirt").unwrap();
        let at = at
            + b[at..]
                .windows(11)
                .position(|w| w == b"dirt-pixels")
                .unwrap();
        b[at] = b'X';
        fs::write(&z, b).unwrap();
    });
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with("1 reference not checked: the archive vehicle/shared.zip"));

    // An archive that can't be read at all.
    let (errors, notes) = run("unreadable", &|c| {
        write(c, "vehicle/shared.zip", "not a zip")
    });
    assert_eq!(errors, Vec::<String>::new());
    assert!(notes[0].contains("can't be read"), "{notes:?}");

    // The default textures aren't where they should be.
    let other = |c: &Path| zip_of(&c.join("vehicle/bus.zip"), &[("bus/a.dds", b"a")]);
    let (errors, notes) = run("no_defaults", &other);
    assert_eq!(errors, Vec::<String>::new());
    assert!(notes[0].starts_with("2 references not checked: the game's default"));

    // A game folder without any vehicles says nothing about vehicles.
    set(&["::/vehicle/bus/a.dds"]);
    let (errors, notes) = run("empty", &|_| {});
    assert_eq!(errors, Vec::<String>::new());
    assert!(notes[0].contains("no vehicle/"), "{notes:?}");

    // Real mistakes stay errors: a wrong base-game path, and the mod's own files.
    set(&[
        dirt,
        "::/vehicle/shared/mat/tex/dirt_albdo.dds",
        "tex/gone.dds",
    ]);
    let (errors, _) = run("typo", &packed);
    assert_eq!(errors.len(), 2, "{errors:?}");
    std::env::remove_var("TPF3ME_UNPACK_DIR");
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(walk(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

#[test]
fn sound_sets_are_checked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    base_mod(root, "someone_bus");
    let with = |set: &str| {
        MDL.replace(
            "metadata = {",
            &format!("metadata = {{ soundConfig = {{ soundSet = {{ name = \"{set}\" }}, effects = {{ horn = {{ \"horn.wav\" }} }} }},"),
        )
    };
    let wav = tpf3_formats::audio::Clip {
        rate: 48_000,
        samples: vec![0.1; 100],
    };
    let put = |rel: &str, b: Vec<u8>| {
        fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
        fs::write(root.join(rel), b).unwrap();
    };
    write(root, "content/vehicle/bus/bus.mdl", &with("sound/bus.snd"));
    put("content/vehicle/bus/horn.wav", wav.to_wav());
    put("content/vehicle/bus/sound/run.wav", wav.to_wav());
    let set = "local u = require \"::/scripts/soundsetutil.lua\"\nfunction data()\nlocal data = u.makeSoundSet()\nu.addTrackDefault(data, \"run.wav\", 5)\nreturn data\nend\n";
    write(root, "content/vehicle/bus/sound/bus.snd.lua", set);
    let r = validate(&Workspace::new(root));
    assert!(r.issues.is_empty(), "{:#?}", r.issues);

    write(
        root,
        "content/vehicle/bus/bus.mdl",
        &with("/sound/none.snd"),
    );
    fs::remove_file(root.join("content/vehicle/bus/horn.wav")).unwrap();
    write(
        root,
        "content/vehicle/bus/sound/bus.snd.lua",
        &set.replace("run.wav", "gone.wav"),
    );
    let slow = tpf3_formats::audio::Clip {
        rate: 22_050,
        ..wav
    };
    put("content/vehicle/bus/sound/run.wav", slow.to_wav());
    let r = validate(&Workspace::new(root));
    let has = |s: Severity, m: &str| {
        assert!(
            r.issues
                .iter()
                .any(|i| i.severity == s && i.message.contains(m)),
            "{m}: {:#?}",
            r.issues
        )
    };
    has(
        Severity::Error,
        "sound set \"/sound/none.snd.lua\" not found",
    );
    has(Severity::Error, "sound \"horn.wav\" not found");
    has(Severity::Error, "sound \"gone.wav\" not found");
    has(Severity::Warning, "22050 Hz");
    assert_eq!(r.issues.len(), 4, "{:#?}", r.issues);
}

/// Stations, tracks and the like name scripts and each other without the `.lua`.
#[test]
fn what_definitions_point_to_must_exist() {
    let dir = tempfile::tempdir().unwrap();
    let m = dir.path().join("mine");
    base_mod(&m, "mine");
    write(
        &m,
        "mod.json",
        r#"{ "modId": "mine", "revision": 1, "runScript": { "fileName": "mine::/mod.script@runFn" },
            "postRunScript": { "fileName": "mine::/gone.script@runFn" } }"#,
    );
    write(&m, "content/mod.script.tl", "return {}");
    write(&m, "content/track/ui/t@2x.tga", "");
    write(
        &m,
        "content/track/t.street.lua",
        "function data() return {} end",
    );
    write(
        &m,
        "content/track/t.street_template.lua",
        r#"local dir = "x/" function data() return {
            icon = "ui/t.tga", previewIcon = "ui/lost.tga",
            streetStyle = "mine::/track/t.street", fillGroundTex = "::/track/ballast.gtex",
            catenaryAdd = "wires.street_template", a = dir .. "joined.mdl",
        } end"#,
    );
    write(
        &m,
        "content/hut/hut.con.lua",
        r#"function data() return {
            updateScript = { fileName = "hut.script@updateFn" },
            model = "/vehicle/bus/bus.mdl", other = "/hut/hut.mdl", far = "someone::/x.mdl",
        } end"#,
    );
    let r = validate(&Workspace::new(&m));
    let mut got: Vec<String> = (r.issues.iter())
        .filter(|i| i.severity != Severity::Info)
        .map(|i| i.message.split(" (").next().unwrap().to_string())
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            "model \"/hut/hut.mdl\" not found",
            "postRunScript \"mine::/gone.script@runFn\" not found: the mod has no gone.script.lua or .tl",
            "script \"hut.script.lua\" not found",
            "the picture ui/lost.tga isn't there",
            "track or street \"wires.street_template.lua\" not found",
            "uses files from mod 'someone', but mod.json doesn't list it as a dependency",
        ]
    );
}

#[test]
fn a_copied_vehicle_must_name_the_games_files_with_colons() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("mods/quarter_bus_1");
    base_mod(&root, "quarter_bus");
    let rel = "content/vehicle/bus/city/city.mdl";
    let copied = MDL.replace(
        "metadata = {",
        r#"metadata = {
		soundConfig = { soundSet = { name = "/vehicle/bus/shared/sound/bus.snd" } },
		transformatorConfig = { transformator = { name = "/vehicle/shared/default_road.trf" } },
		note = { "/vehicle/bus/emissive/lights.mtl", "/vehicle/bus/own/shared/own.trf" },"#,
    );
    write(&root, "content/vehicle/bus/own/shared/own.trf.lua", "");
    write(&root, rel, &copied);
    let game = dir.path().join("game");
    let base = game.join("base/content");
    write(&base, "vehicle/shared/default_road.trf.lua", "");
    write(&base, "vehicle/bus/shared/sound/bus.snd.lua", "");
    write(&base, "vehicle/bus/emissive/lights.mtl", "");

    let mended = |ws: &Workspace| {
        let report = validate(ws);
        let script = report
            .issues
            .iter()
            .find(|i| {
                i.message
                    .starts_with("script \"/vehicle/shared/default_road.trf\"")
            })
            .unwrap_or_else(|| panic!("{:#?}", report.issues));
        assert_eq!(script.severity, Severity::Error);
        assert_eq!(script.repair, Some(Repair::GamePaths));
        let opts = CommitOptions {
            allow_overwrite: true,
            backup_dir: None,
            protected: Vec::new(),
        };
        let plan = Repair::GamePaths.plan(ws).unwrap();
        plan.commit(&opts).unwrap();
        let left = validate(ws).issues;
        assert!(
            left.iter().all(|i| i.repair != Some(Repair::GamePaths)),
            "{left:#?}"
        );
        fs::read_to_string(root.join(rel)).unwrap()
    };
    // Without the game folder, what lies in a shared folder is surely the game's.
    let blind = mended(&Workspace::new(root.clone()));
    let some = copied
        .replace("\"/vehicle/bus/shared", "\"::/vehicle/bus/shared")
        .replace("\"/vehicle/shared", "\"::/vehicle/shared");
    assert_eq!(blind, some);

    write(&root, rel, &copied);
    let mut ws = Workspace::new(root.clone());
    assert!(ws.set_game_dir(&game));
    let all = some.replace("\"/vehicle/bus/emissive", "\"::/vehicle/bus/emissive");
    assert_eq!(mended(&ws), all);

    // A script that neither has can't be put right.
    write(&root, rel, &copied.replace("default_road", "gone"));
    let report = validate(&ws);
    let gone = report
        .issues
        .iter()
        .find(|i| i.message.contains("gone.trf"));
    assert_eq!(gone.unwrap().repair, None);
}
