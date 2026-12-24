//! Porting made-up mods in the layouts of TPF1 and TPF2.
#![cfg(feature = "port")]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use tpf3_formats::port::look::{key, Game, OldMod, SoundPlan};
use tpf3_formats::port::{port, Fix, Options, Report};
use tpf3_formats::validate::validate;
use tpf3_formats::workspace::Workspace;

fn put(root: &Path, path: &str, contents: impl AsRef<[u8]>) {
    let to = root.join(path);
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::write(to, contents).unwrap();
}

/// One triangle, 4 m long and 2 m wide, at height `z`. `more` goes into the `.msh`.
fn mesh(root: &Path, name: &str, z: f32, more: &str) {
    let mut blob: Vec<u8> = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
    let corners = [[-2.0, -1.0, z], [2.0, -1.0, z], [-2.0, 1.0, z]];
    let uv = [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]];
    blob.extend(corners.iter().flatten().flat_map(|f: &f32| f.to_le_bytes()));
    blob.extend(uv.iter().flatten().flat_map(|f| f.to_le_bytes()));
    for _ in 0..3 {
        blob.extend([0.0f32, 0.0, 1.0].iter().flat_map(|f| f.to_le_bytes()));
    }
    let path = format!("res/models/mesh/{name}");
    put(root, &format!("{path}.blob"), blob);
    let index = "{ count = 12, offset = 0 }";
    put(
        root,
        &path,
        format!(
            "function data() return {{ {more} subMeshes = {{ {{\n\
             indices = {{ position = {index}, uv0 = {index}, normal = {index} }},\n\
             materials = {{ \"x/paint.mtl\" }} }} }},\n\
             vertexAttr = {{\n\
             position = {{ count = 36, numComp = 3, offset = 12 }},\n\
             uv0 = {{ count = 24, numComp = 2, offset = 48 }},\n\
             normal = {{ count = 36, numComp = 3, offset = 72 }} }} }} end"
        ),
    );
}

/// An uncompressed 16 by 16 `.tga` of one colour, blue first.
fn tga(colour: [u8; 4]) -> Vec<u8> {
    let mut b = vec![0u8; 18];
    (b[2], b[12], b[14], b[16], b[17]) = (2, 16, 16, 32, 8);
    b.extend(colour.repeat(256));
    b
}

/// A tenth of a second of 8-bit sound.
fn wav() -> Vec<u8> {
    let mut b = b"RIFF\x84\x03\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    b.extend(8000u32.to_le_bytes().repeat(2));
    b.extend([1, 0, 8, 0]);
    b.extend(b"data\x60\x03\0\0");
    b.extend((0..864u32).map(|i| (i * 7 % 256) as u8));
    b
}

const MOVED: &str = "{ 1,0,0,0, 0,1,0,0, 0,0,1,0, 3,0,1,1 }";

fn tpf2(root: &Path) {
    put(
        root,
        "mod.lua",
        r#"function data() return { info = { name = _("NAME"), description = "Two cars",
            authors = { { name = "A. Maker", role = "CREATOR" } } } } end"#,
    );
    put(
        root,
        "strings.lua",
        r#"function data() return { en = { NAME = "Night Train", LOCO = "Loco", LEFTOVER = "x" },
            de = { LOCO = "Lok" } } end"#,
    );
    for (n, z) in [("body", 1.0), ("axle", 0.5), ("lamp", 2.0)] {
        mesh(root, &format!("x/{n}.msh"), z, "");
    }
    // The same as another, under another name.
    mesh(root, "x/body_too.msh", 1.0, "");
    put(
        root,
        "res/models/material/x/paint.mtl",
        r#"function data() return { type = "PHYS_TRANSPARENT", params = {
            map_albedo_opacity = { fileName = "Paint Ä.tga", type = "TWOD" },
            map_metal_gloss_ao = { fileName = "lost.dds", type = "TWOD" },
            color_blend = { albedoScale = 1.2 } } } end"#,
    );
    put(root, "res/textures/Paint Ä.tga", tga([10, 20, 200, 255]));
    put(root, "res/textures/unused.tga", tga([0, 0, 0, 255]));
    put(
        root,
        "res/models/animation/x/door.ani",
        format!("function data() return {{ times = {{ 100, 3000 }}, transfs = {{ {MOVED}, {MOVED} }} }} end"),
    );
    let model = |body: &str, engines: &str, more: &str| {
        format!(
            r#"local speed = 160
            function data() return {{ version = 1,
            boundingInfo = {{ bbMin = {{ -2, -1, 0 }}, bbMax = {{ 2, 1, 4 }} }},
            collider = {{ type = "MESH", params = {{}} }},
            lods = {{ {{ visibleFrom = 0, visibleTo = 500, node = {{ children = {{
                {{ mesh = "x/{body}.msh", materials = {{ "x/paint.mtl" }}, transf = {MOVED},
                   animations = {{ open_doors = {{ type = "FILE_REF", params = {{ id = "x/door.ani" }} }} }} }},
                {{ mesh = "x/axle.msh", materials = {{ "x/paint.mtl" }} }},
                {{ mesh = "x/axle.msh", materials = {{ "x/paint.mtl" }} }},
                {{ mesh = "x/lamp.msh", materials = {{ "x/paint.mtl" }} }},
            }} }} }} }},
            metadata = {{
                availability = {{ yearFrom = 1970, yearTo = 0 }},
                description = {{ name = _("LOCO"), description = "" }},
                maintenance = {{ lifespan = 20 * 730.5 }},
                railVehicle = {{ topSpeed = speed / 3.6, weight = 80, engines = {{ {engines} }},
                    soundSet = {{ name = "hum" }},
                    configs = {{ {{ axles = {{ "x/axle.msh" }}, frontForwardParts = {{ 4 }} }} }} }},
                transportVehicle = {{ carrier = "RAIL", {more}
                    compartmentsList = {{ {{ loadConfigs = {{ {{ cargoEntries = {{
                        {{ capacity = 7, type = "PASSENGERS" }} }}, toHide = {{ 4 }} }} }} }} }} }},
                seatProvider = {{ seats = {{ {{ group = 1, crew = false, transf = {MOVED} }} }} }},
                particleSystem = {{ emitters = {{ {{ child = 1, position = {{ 0, 0, 4 }},
                    size01 = {{ 1, 5 }}, lifeTime = 4 }} }} }} }} }} end"#
        )
    };
    put(
        root,
        "res/models/model/vehicle/train/x/Loco.mdl",
        model(
            "body",
            r#"{ type = "DIESEL", power = 900, tractiveEffort = 200 }"#,
            "",
        ),
    );
    put(
        root,
        "res/models/model/vehicle/waggon/x/Loco.mdl",
        model(
            "body_too",
            "",
            r#"groupFileName = "vehicle/train/x/loco.mdl","#,
        ),
    );
    put(
        root,
        "res/models/model/vehicle/bus/x.mdl",
        "function data() return { metadata = { roadVehicle = {} } } end",
    );
    put(
        root,
        "res/config/multiple_unit/night.lua",
        r#"function data() return { name = "Set", vehicles = {
            { name = "vehicle/train/x/loco.mdl", forward = true },
            { name = "vehicle/waggon/x/Loco.mdl", forward = false } } } end"#,
    );
    put(root, "res/audio/effects/hum.wav", wav());
    put(
        root,
        "res/config/sound_set/hum.lua",
        r#"local soundeffectsutil = require "soundeffectsutil"
        function data() return { tracks = { { name = "hum.wav", refDist = 25 } },
            events = {}, updateFn = function(input) return {
                tracks = { { gain = input.speed01, pitch = 1 } }, events = {} } end } end"#,
    );
}

fn tpf1(root: &Path) {
    put(
        root,
        "mod.lua",
        "function data() return { info = { name = 'Coal Wagon', authors = {} } } end",
    );
    mesh(root, "x/body.msh", 1.0, "matConfigs = { { 0 } },");
    mesh(root, "x/coal.msh", 1.5, "matConfigs = { { 0 } },");
    put(
        root,
        "res/models/material/x/paint.mtl",
        r#"function data() return { type = "PHYSICAL", params = {
            map_albedo = { fileName = "paint.tga", type = "TWOD" } } } end"#,
    );
    put(root, "res/textures/paint.tga", tga([10, 20, 200, 255]));
    put(
        root,
        "res/models/group/x/bogie.grp",
        r#"function data() return { children = { { id = "vehicle/train/wheel.msh", type = "MESH" } },
            matConfigs = { { 0 } } } end"#,
    );
    put(
        root,
        "res/models/model/vehicle/waggon/coal.mdl",
        format!(
            r#"function data() return {{
            boundingInfo = {{ bbMin = {{ -2, -1, 0 }}, bbMax = {{ 2, 1, 3 }} }},
            lods = {{ {{ visibleFrom = 0, visibleTo = 200, matConfigs = {{ {{ 0, 0, 0 }} }}, children = {{
                {{ id = "x/body.msh", type = "MESH", transf = {MOVED} }},
                {{ id = "x/bogie.grp", type = "GROUP", transf = {MOVED} }},
                {{ id = "x/coal.msh", type = "MESH", transf = {MOVED} }} }} }} }},
            metadata = {{ description = {{ name = "Coal" }}, maintenance = {{ lifespan = 25 }},
                railVehicle = {{ topSpeed = 90, weight = 12, engines = {{}},
                    configs = {{ {{ axles = {{}} }} }} }},
                transportVehicle = {{ capacities = {{
                    {{ type = "COAL", capacity = 13, loadIndicator = {{ type = "LEVEL",
                        params = {{ id = 2, maxHeight = 0.8 }} }} }} }} }} }} }} end"#
        ),
    );
}

fn run(fill: fn(&Path)) -> (tempfile::TempDir, OldMod, Report) {
    let tmp = tempfile::tempdir().unwrap();
    let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
    fill(&old);
    fs::create_dir_all(&new).unwrap();
    let m = OldMod::read(&old, &|_| {}).unwrap();
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    let all: BTreeSet<String> = m.vehicles.iter().map(|v| key(&v.file)).collect();
    let o = Options::for_mod(&m);
    let r = port(&m, &all, &o, &new, &|_| {}, &AtomicBool::new(false)).unwrap();
    let v = validate(&Workspace::new(&r.root));
    assert!(!v.has_errors(), "{:#?}", v.issues);
    // Nothing half-finished stays, and the same port isn't written twice.
    assert_eq!(fs::read_dir(&new).unwrap().count(), 1);
    assert!(port(&m, &all, &o, &new, &|_| {}, &AtomicBool::new(false)).is_err());
    (tmp, m, r)
}

fn folder(r: &Report) -> PathBuf {
    r.first.as_ref().unwrap().parent().unwrap().to_path_buf()
}

#[test]
fn a_tpf2_train() {
    let (_tmp, m, r) = run(tpf2);
    assert_eq!((m.game, m.name.as_str()), (Game::Tpf2, "Night Train"));
    assert_eq!(m.others, [("road vehicles or trams", 1)]);
    assert_eq!((m.sounds.len(), &m.sounds[0].plan), (1, &SoundPlan::Own));
    assert_eq!((r.vehicles, r.sets, r.sound_sets), (2, 1, 1));
    assert_eq!((r.lamps, r.smoke), (2, 2));
    // body_too.msh, and the bus and the picture that nothing needs.
    assert!(r.merged >= 1);
    assert_eq!(r.unused, 2);
    assert!(r
        .todo
        .iter()
        .any(|t| t.fix == Fix::Materials && t.about == ["lost.dds"]));

    let dir = folder(&r);
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap();
    // Two files of the same name end up side by side.
    let (loco, coach) = (read("loco.mdl"), read("x_loco.mdl"));
    for has in [
        "topSpeed = 44.444",
        "weightEmpty = 80000",
        "lifespan = 14610",
        "axles = { \"axle\", \"axle_2\", }",
        "::/vehicle/shared/ani/front_forward_parts_on.ani",
        "toHide = { \"lamp\", }",
        "capacity = 8",
        "\"PASSENGERS\"",
        "name = _(\"LOCO\")",
        "sound/hum.snd\"",
        "particleId = \"diesel_exhaust\"",
        // 100 to 3000 ms.
        "arrivalDelay = 3000",
        "type = \"BOX\"",
    ] {
        assert!(loco.contains(has), "{has}\n{loco}");
    }
    assert!(coach.contains("groupFileName = \"loco.mdl\""), "{coach}");
    assert!(coach.contains("engineTransportModes = { }"));
    let set = read("night.mu.lua");
    assert!(set.contains("\"x_loco.mdl\"") && set.contains("forward = false"));

    let paint = read("mat/paint.mtl");
    // Nothing in the picture is clear.
    assert!(paint.contains("type = \"PHYSICAL\"") && !paint.contains("opacity"));
    // PHYSICAL has no colour mask, so its setting goes too.
    assert!(!paint.contains("color_blend"));
    assert!(paint.contains("\"tex/paint.dds\""), "{paint}");
    assert!(paint.contains("default_metal_gloss_ao.dds"));
    assert!(read("ani/door.ani").contains("times = { 0, 100, 3000, }"));

    let text = fs::read_to_string(r.root.join("strings.json")).unwrap();
    assert!(text.contains("Lok") && !text.contains("LEFTOVER"));
    let info = fs::read_to_string(r.root.join("_metadata/modinfo.json")).unwrap();
    assert!(info.contains("A. Maker") && info.contains("Night Train"));
}

#[test]
fn a_tpf1_wagon() {
    let (_tmp, m, r) = run(tpf1);
    assert_eq!(m.game, Game::Tpf1);
    let coal = fs::read_to_string(folder(&r).join("coal.mdl")).unwrap();
    for has in [
        // Kilometres an hour and years.
        "topSpeed = 25,",
        "lifespan = 18262",
        "::/cargos/coal/coal.cargo",
        "loadIndicator = \"load_0\"",
        // The heap's outline, moved with it.
        "bbMin = { 1, -1, 2.5, }",
        "bbMax = { 5, 1, 3.3, }",
        "capacity = 12",
    ] {
        assert!(coal.contains(has), "{has}\n{coal}");
    }
    // The heap itself is gone: the game draws one.
    assert!(!coal.contains("coal.msh"), "{coal}");
    assert!(r
        .todo
        .iter()
        .any(|t| t.fix == Fix::Parts && t.about == ["vehicle/train/wheel.msh"]));
}

#[test]
fn stopping_and_bad_choices_leave_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old");
    tpf1(&old);
    let m = OldMod::read(&old, &|_| {}).unwrap();
    let new = tmp.path().join("new");
    fs::create_dir_all(&new).unwrap();
    let mut o = Options::for_mod(&m);
    let one = BTreeSet::from([key(&m.vehicles[0].file)]);
    let go = |picked: &BTreeSet<String>, o: &Options, stop: bool| {
        port(&m, picked, o, &new, &|_| {}, &AtomicBool::new(stop)).is_err()
    };
    assert!(go(&one, &o, true));
    assert!(go(&BTreeSet::new(), &o, false));
    o.mod_id = "../else".into();
    assert!(go(&one, &o, false));
    assert_eq!(fs::read_dir(&new).unwrap().count(), 0);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);

    let none = tmp.path().join("nothing");
    put(&none, "readme.txt", "x");
    assert!(OldMod::read(&none, &|_| {}).is_err());
}
