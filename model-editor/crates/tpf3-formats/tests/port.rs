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
    assert_eq!(m.others, [("private cars", 1)]);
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

/// A model of eight boxes: 1 to 8 are its nodes, with a wheel at 2 and 3.
fn model(root: &Path, file: &str, metadata: &str) {
    let node = |mesh: &str, x: i32| {
        format!(
            r#"{{ mesh = "x/{mesh}.msh", materials = {{ "x/paint.mtl" }},
                transf = {{ 2,0,0,0, 0,2,0,0, 0,0,2,0, {x},0,1,1 }} }},"#
        )
    };
    let nodes: String = ["body", "w1", "w2", "a", "b", "c", "d", "e"]
        .iter()
        .enumerate()
        .map(|(i, m)| node(m, i as i32))
        .collect();
    put(
        root,
        &format!("res/models/model/vehicle/{file}"),
        format!(
            r#"function data() return {{ version = 1,
            boundingInfo = {{ bbMin = {{ -2, -1, 0 }}, bbMax = {{ 2, 1, 4 }} }},
            lods = {{ {{ visibleFrom = 0, visibleTo = 500, node = {{ children = {{ {nodes} }} }} }} }},
            metadata = {{ {metadata} }} }} end"#
        ),
    );
}

fn every_kind(root: &Path) {
    put(
        root,
        "mod.lua",
        "function data() return { info = { name = 'Mixed', authors = {} } } end",
    );
    put(
        root,
        "res/models/material/x/paint.mtl",
        r#"function data() return { type = "PHYSICAL", params = {
            map_albedo = { fileName = "paint.tga", type = "TWOD" } } } end"#,
    );
    put(root, "res/textures/paint.tga", tga([10, 20, 200, 255]));
    for (n, z) in [("body", 1.0), ("w1", 0.5), ("w2", 0.6), ("a", 0.1)] {
        mesh(root, &format!("x/{n}.msh"), z, "");
    }
    for (n, z) in [("b", 0.2), ("c", 0.3), ("d", 0.4), ("e", 0.7)] {
        mesh(root, &format!("x/{n}.msh"), z, "");
    }
    let carries = |carrier: &str, what: &str| {
        format!(
            r#"transportVehicle = {{ carrier = "{carrier}", compartmentsList = {{ {{ loadConfigs = {{ {{
                cargoEntries = {{ {{ capacity = 8, type = "{what}" }} }}, toHide = {{}} }} }} }} }} }},"#
        )
    };
    let road = r#"roadVehicle = { topSpeed = 20, weight = 11,
        engine = { type = "DIESEL", power = 200, tractiveEffort = 50 },
        soundSet = { name = "bus_modern", horn = "" },
        configs = { { wheels = { "x/w1.msh" }, axles = { "x/w2.msh" }, steeringParts = { 4 },
            brakeLights = { 5 }, blinkLightsLeft = { 6 }, blinkLightsRight = { 7 }, headLights = { 8 },
            fakeBogies = { { group = 1, position = 6, offset = 0 }, { group = 1, position = 2, offset = 0 },
                { group = 1, position = -1, offset = 0 }, { group = 1, position = -4, offset = 0 } } } } },"#;
    let people = carries("ROAD", "PASSENGERS");
    let seat = "seatProvider = { seats = { { group = 1, crew = true } } },";
    model(root, "bus/one.mdl", &format!("{road} {people} {seat}"));
    model(root, "bus/two.mdl", &format!("{road} {people}"));
    model(root, "car/small.mdl", &format!("{road} car = {{}},"));
    let coal = carries("ROAD", "COAL");
    model(root, "truck/lorry.mdl", &format!("{road} {coal} {seat}"));
    let people = carries("TRAM", "PASSENGERS");
    model(
        root,
        "tram/tram.mdl",
        &format!(
            r#"railVehicle = {{ topSpeed = 15, weight = 20, soundSet = {{ name = "tram_modern" }},
            engines = {{ {{ type = "ELECTRIC", power = 100, tractiveEffort = 50 }} }},
            configs = {{ {{ axles = {{ "x/w1.msh" }}, blinkingLights0 = {{ 5 }}, blinkingLights1 = {{ 6 }} }} }} }},
            {people} {seat}"#
        ),
    );
    let people = carries("AIR", "PASSENGERS");
    model(
        root,
        "plane/plane.mdl",
        &format!(
            r#"airVehicle = {{ topSpeed = 200, weight = 20100, maxPayload = 500, maxThrust = 138000,
            idleThrust = 6400, timeToFullThrust = 2, wingArea = 122, type = "SMALL",
            configs = {{ {{ wheels = {{ "x/w1.msh" }}, axles = {{ "x/w2.msh" }}, steeringParts = {{}},
                aileronLeft = {{ ids = {{ 4 }}, maxAngle = 30 }}, flaps = {{ ids = {{ 5 }}, maxAngle = 20 }},
                props = {{ 6 }}, propsBlurred = {{ 7 }}, strobeLights = {{ 8 }} }} }} }},
            soundConfig = {{ soundSet = {{ name = "aircraft_jet_modern" }} }}, {people} {seat}"#
        ),
    );
    let people = carries("WATER", "PASSENGERS");
    model(
        root,
        "ship/ship.mdl",
        &format!(
            r#"waterVehicle = {{ topSpeed = 12, weight = 177000, area = 10, availPower = 5000, maxRpm = 300,
            type = "BIG", waterLine = {{ {{ -3, 0 }}, {{ 3, 0 }} }},
            configs = {{ {{ paddles = {{ ids = {{ 4 }}, maxAngle = 0 }},
                rudder = {{ ids = {{ 5 }}, maxAngle = 60 }}, flags = {{ ids = {{ 6 }}, maxAngle = 9 }} }} }} }},
            soundConfig = {{ soundSet = {{ name = "ship_steamer" }} }}, {people} {seat}"#
        ),
    );
}

#[test]
fn every_kind_of_vehicle() {
    let (_tmp, m, r) = run(every_kind);
    assert_eq!(m.others, [("private cars", 1)]);
    let kinds: Vec<_> = m.vehicles.iter().map(|v| v.kind()).collect();
    assert_eq!(kinds, ["Bus", "Bus", "Plane", "Ship", "Tram", "Truck"]);
    // In the folder of what most of them are.
    let dir = folder(&r);
    assert!(dir
        .to_string_lossy()
        .replace('\\', "/")
        .contains("content/vehicle/bus/"));
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap();
    let check = |f: &str, all: &[&str]| {
        let text = read(f);
        for has in all {
            assert!(text.contains(has), "{f}: {has}\n{text}");
        }
        text
    };
    let one = check(
        "one.mdl",
        &[
            "transportModes = { \"BUS\", }",
            "engineTransportModes = { \"BUS\", }",
            "carrier = \"ROAD\"",
            "axles = { \"w2\", }",
            "wheels = { \"w1\", }",
            "steeringParts = { \"a\", }",
            "::/vehicle/shared/default_road.trf",
            "::/vehicle/shared/ani/brake_lights_on.ani",
            "::/vehicle/shared/ani/blink_lights_left_off.ani",
            "::/vehicle/shared/ani/blink_lights_right_on.ani",
            "weightEmpty = 11000",
            "power = 200",
            "drivingLicense = \"BUS\"",
            // The front one of four, and one in the middle of the rest.
            "position = 6,",
            "position = -1,",
            // The game at hand isn't known, so only a set that is sure to be there.
            "::/vehicle/truck/shared/sound/truck_old.snd",
        ],
    );
    assert_eq!(one.matches("position = ").count(), 2);
    assert!(!one.contains("friction"));
    check(
        "lorry.mdl",
        &[
            "transportModes = { \"TRUCK\", }",
            "drivingLicense = \"TRUCK\"",
        ],
    );
    check(
        "tram.mdl",
        &[
            "transportModes = { \"TRAM\", \"ELECTRIC_TRAM\", }",
            "engineTransportModes = { \"ELECTRIC_TRAM\", }",
            "::/vehicle/tram/shared/default_tram.trf",
            "::/vehicle/tram/shared/sound/tram_modern.snd",
            "blink_lights_left_on",
            "drivingLicense = \"TRAM\"",
        ],
    );
    let plane = check(
        "plane.mdl",
        &[
            "transportModes = { \"SMALL_AIRCRAFT\", }",
            "::/vehicle/shared/default_air.trf",
            "hasFlaps = true",
            "weightEmpty = 20100",
            "weightMaxPayload = 500",
            // One metre up, and as far along as its place in the list.
            "wheelRadii = { ",
            "id = \"ani/aileron_left.ani\"",
            "props_off",
            "props_blurred_on",
            "strobe_lights",
            "drivingLicense = \"AIR\"",
        ],
    );
    assert!(!plane.contains("soundConfig"));
    // Flush with the wing, then the back edge down.
    let flaps = read("ani/flaps.ani");
    assert!(
        flaps.contains("times = { 0, 1000, }") && flaps.contains("0.34202, 0,"),
        "{flaps}"
    );
    let ship = check(
        "ship.mdl",
        &[
            "transportModes = { \"SHIP\", }",
            "weightEmpty = 177000",
            "waterLine = {",
            "id = \"ani/paddles.ani\"",
            "id = \"ani/rudder.ani\"",
            "drivingLicense = \"WATER\"",
        ],
    );
    assert!(!ship.contains("landVehicle"));
    for (fix, about) in [
        (Fix::Sounds, "Plane"),
        (Fix::Parts, "Ship (flags)"),
        (Fix::Lights, "Tram"),
    ] {
        let found = r
            .todo
            .iter()
            .any(|t| t.fix == fix && t.about.iter().any(|a| a == about));
        assert!(found, "{about}: {:#?}", r.todo);
    }
}
