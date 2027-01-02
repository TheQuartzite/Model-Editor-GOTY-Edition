//! Mods that need others: what mod.json gets, and what Validate says and puts right.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tpf3_formats::repair::Repair;
use tpf3_formats::validate::{validate, Severity};
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::CommitOptions;
use tpf3_formats::{needs, soundset};

struct Mods {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

const MODEL: &str = "content/vehicle/train/pep/pep.mdl";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn model(sound: &str) -> String {
    format!(
        "function data()\nreturn {{\n  lods = {{ {{ node = {{ name = \"RootNode\" }}, visibleFrom = 0, visibleTo = 100 }} }},\n  metadata = {{ soundConfig = {{ soundSet = {{ name = \"{sound}\" }} }} }},\n  version = 1\n}}\nend\n"
    )
}

/// The PEP in the person's own staging area, beside a mod with a sound set.
fn setup(sound: &str, dependencies: Value) -> Mods {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let pep = root.join("mine/pep");
    let mj = json!({ "modId": "pep", "revision": 1, "dependencies": dependencies });
    write(&pep.join("mod.json"), &mj.to_string());
    write(&pep.join("_metadata/modinfo.json"), r#"{ "name": "PEP" }"#);
    write(&pep.join(MODEL), &model(sound));
    let kit = root.join("mine/kit_folder");
    write(
        &kit.join("mod.json"),
        r#"{ "modId": "kit", "revision": 3 }"#,
    );
    write(&kit.join("_metadata/modinfo.json"), r#"{ "name": "Kit" }"#);
    write(
        &kit.join("content/sound/motor.snd.lua"),
        "function data()\nreturn { }\nend\n",
    );
    Mods { _tmp: tmp, root }
}

impl Mods {
    fn ws(&self) -> Workspace {
        let mut ws = Workspace::new(self.root.join("mine/pep"));
        ws.add_mods_dir(&self.root.join("mine"));
        ws
    }

    fn mod_json(&self) -> Value {
        let text = fs::read_to_string(self.root.join("mine/pep/mod.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn fix(&self, how: Repair) {
        let opts = CommitOptions {
            allow_overwrite: true,
            ..Default::default()
        };
        how.plan(&self.ws()).unwrap().commit(&opts).unwrap();
    }
}

/// As in the published mods br_stations_expanded and mw_fad168.
fn whole(min: i64, max: i64) -> Value {
    json!([{
        "mod": { "modId": "kit", "revisionMin": min, "revisionMax": max },
        "modInfo": { "displayName": "Kit", "url": "" },
        "loadBefore": true,
        "optional": false
    }])
}

fn says(ws: &Workspace, what: &str) -> Vec<(Severity, Option<Repair>)> {
    (validate(ws).issues.into_iter())
        .filter(|i| i.message.contains(what))
        .map(|i| (i.severity, i.repair))
        .collect()
}

#[test]
fn a_sound_set_of_another_mod_brings_its_dependency() {
    let m = setup("", Value::Null);
    let ws = m.ws();
    let model_at = ws
        .resolve_file(&m.root.join("mine/pep").join(MODEL))
        .unwrap();
    let set = soundset::find_all(&ws)
        .into_iter()
        .find(|s| s.content_path.ends_with("motor.snd.lua"))
        .unwrap();
    let name = soundset::name_for(&model_at, &set);
    assert_eq!(name, "kit::/sound/motor.snd");
    let file = m.root.join("mine/pep").join(MODEL);
    let mut files = vec![(file.clone(), Some(model(&name).into_bytes()))];
    let notes = needs::add_to(&ws, &mut files);
    assert!(notes[0].contains("\"Kit\""), "{notes:?}");
    assert_eq!(files.len(), 2);
    for (path, bytes) in files {
        fs::write(path, bytes.unwrap()).unwrap();
    }
    assert_eq!(m.mod_json()["dependencies"], whole(1, -1));
    // Nothing more to add, and nothing to find.
    let ws = m.ws();
    let mut again = vec![(file, Some(model(&name).into_bytes()))];
    assert!(needs::add_to(&ws, &mut again).is_empty() && again.len() == 1);
    assert!(says(&ws, "depend").is_empty());
}

#[test]
fn fix_lists_what_is_used_and_fills_in_sparse_entries() {
    let m = setup("kit::/sound/motor.snd", Value::Null);
    let found = says(&m.ws(), "doesn't list it as a dependency");
    assert_eq!(found, [(Severity::Error, Some(Repair::Dependencies))]);
    m.fix(Repair::Dependencies);
    assert_eq!(m.mod_json()["dependencies"], whole(1, -1));

    // As MCE wrote it up to 7.1.5, and 7.1.6.
    for old in [
        json!([{ "mod": { "modId": "kit" }, "loadBefore": true }]),
        json!([{ "mod": { "modId": "kit", "revisionMin": 1, "revisionMax": -1 },
                 "modInfo": { "displayName": "Kit" }, "loadBefore": true, "optional": false }]),
    ] {
        let m = setup("kit::/sound/motor.snd", old);
        let found = says(&m.ws(), "lacks fields");
        assert_eq!(found, [(Severity::Error, Some(Repair::Dependencies))]);
        m.fix(Repair::Dependencies);
        assert_eq!(m.mod_json()["dependencies"], whole(1, -1));
        assert!(says(&m.ws(), "lacks fields").is_empty());
    }
}

/// Listing the mod in mod.json isn't enough: its files need its id in front.
#[test]
fn a_path_without_the_other_mods_id() {
    let m = setup("/sound/motor.snd", whole(1, -1));
    let found = says(&m.ws(), "lacks the id");
    assert_eq!(found, [(Severity::Error, Some(Repair::ModPaths))]);
    m.fix(Repair::ModPaths);
    let text = fs::read_to_string(m.root.join("mine/pep").join(MODEL)).unwrap();
    assert_eq!(text, model("kit::/sound/motor.snd"));
    assert!(says(&m.ws(), "lacks the id").is_empty());
}

#[test]
fn what_the_game_would_not_find() {
    let m = setup("kit::/sound/motor.snd", whole(1, -1));
    // Not known where the game looks: nothing to say.
    assert!(says(&m.ws(), "the game doesn't find").is_empty());
    let game = m.root.join("game/staging_area");
    fs::create_dir_all(&game).unwrap();
    let seen = || {
        let mut ws = m.ws();
        ws.set_game_mod_dirs(std::slice::from_ref(&game));
        ws
    };
    let found = says(&seen(), "the game doesn't find");
    assert_eq!(found, [(Severity::Error, None)]);
    write(
        &game.join("kit/mod.json"),
        r#"{ "modId": "kit", "revision": 3 }"#,
    );
    assert!(says(&seen(), "the game doesn't find").is_empty());
    // The game's copy needs a mod that isn't there.
    write(
        &game.join("kit/mod.json"),
        r#"{ "modId": "kit", "revision": 3, "dependencies": [{ "mod": { "modId": "deeper" } }] }"#,
    );
    let found = says(&seen(), "needs 'deeper', which isn't on this computer");
    assert_eq!(found, [(Severity::Warning, None)]);
}

#[test]
fn revisions_out_of_range() {
    for (min, max, fits) in [(1, -1, true), (-1, 3, true), (4, -1, false), (1, 2, false)] {
        let m = setup("kit::/sound/motor.snd", whole(min, max));
        let found = says(&m.ws(), "accepts revisions");
        assert_eq!(found.is_empty(), fits, "{min} to {max}: {found:?}");
    }
}

const MTL: &str = "function data()\nreturn {\n  params = { map_albedo_opacity = { albedoOpacityTex = { fileName = \"PATH\", type = \"TWOD\" } } },\n  type = \"PHYSICAL\"\n}\nend\n";

fn material(texture: &str) -> String {
    MTL.replace("PATH", texture)
}

/// A material copied from another mod still names its textures as it did there.
#[test]
fn materials_and_sound_sets_get_the_other_mods_id_too() {
    let m = setup("", whole(1, -1));
    let (pep, kit) = (
        m.root.join("mine/pep/content"),
        m.root.join("mine/kit_folder/content"),
    );
    write(&kit.join("vehicle/kit/mat/tex/roof.dds"), "");
    write(&kit.join("vehicle/kit/mat/tex/two.dds"), "");
    write(&kit.join("other/tex/two.dds"), "");
    write(&kit.join("sound/hum.wav"), "");
    write(&kit.join("vehicle/kit/van.mdl"), "");
    write(&pep.join("vehicle/train/pep/mat/own.dds"), "");
    let at = |f: &str| pep.join("vehicle/train/pep").join(f);
    // Relative in another folder; in full; not clear which; its own.
    for (file, texture) in [
        ("mat/a.mtl", "tex/roof.dds"),
        ("mat/b.mtl", "/vehicle/kit/mat/tex/roof.dds"),
        ("mat/c.mtl", "tex/two.dds"),
        ("mat/d.mtl", "own.dds"),
    ] {
        write(&at(file), &material(texture));
    }
    let sounds = |p: &str| {
        format!("local s = require \"::/scripts/soundsetutil.lua\"\nfunction data()\n  local d = s.makeSoundSet()\n  s.addEvent(d, \"horn\", {{ \"{p}\" }}, 25.0)\n  return d\nend\n")
    };
    write(&at("pep.snd.lua"), &sounds("/sound/hum.wav"));
    let unit = |p: &str| {
        format!("function data()\nreturn {{ vehicles = {{ {{ name = \"{p}\", forward = true }} }} }}\nend\n")
    };
    write(&at("pep.mu.lua"), &unit("/vehicle/kit/van.mdl"));

    let found = says(&m.ws(), "lacks the id");
    assert_eq!(found, [(Severity::Error, Some(Repair::ModPaths)); 4]);
    m.fix(Repair::ModPaths);
    let roof = material("kit::/vehicle/kit/mat/tex/roof.dds");
    for (file, text) in [
        ("mat/a.mtl", roof.clone()),
        ("mat/b.mtl", roof),
        ("mat/c.mtl", material("tex/two.dds")),
        ("mat/d.mtl", material("own.dds")),
        ("pep.snd.lua", sounds("kit::/sound/hum.wav")),
        ("pep.mu.lua", unit("kit::/vehicle/kit/van.mdl")),
    ] {
        assert_eq!(fs::read_to_string(at(file)).unwrap(), text, "{file}");
    }
    assert!(says(&m.ws(), "lacks the id").is_empty());
}

/// The game's textures in a copied material.
#[test]
fn materials_get_the_games_colons_too() {
    let m = setup("", Value::Null);
    let game = m.root.join("install");
    write(
        &game.join("base/content/vehicle/shared/mat/tex/dirt.dds"),
        "",
    );
    let file = m.root.join("mine/pep/content/vehicle/train/pep/mat/a.mtl");
    write(&file, &material("/vehicle/shared/mat/tex/dirt.dds"));
    let mut ws = m.ws();
    assert!(ws.set_game_dir(&game));
    let found = says(&ws, "should start with ::");
    assert_eq!(found, [(Severity::Error, Some(Repair::GamePaths))]);
    let opts = CommitOptions {
        allow_overwrite: true,
        ..Default::default()
    };
    Repair::GamePaths.plan(&ws).unwrap().commit(&opts).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text, material("::/vehicle/shared/mat/tex/dirt.dds"));
}

/// PEP's model → a material of Kit → textures of Kit and of a third mod.
#[test]
fn borrowed_files_are_followed_down() {
    let m = setup("", whole(1, -1));
    let (pep, kit) = (
        m.root.join("mine/pep/content"),
        m.root.join("mine/kit_folder/content"),
    );
    let unit = "function data()\nreturn { vehicles = { { name = \"kit::/van.mdl\", forward = true } } }\nend\n";
    write(&pep.join("pep.mu.lua"), unit);
    write(
        &kit.join("van.mdl"),
        "function data()\nreturn { lods = { { node = { mesh = \"van.msh\", materials = { \"mat/van.mtl\" } } } }, version = 2 }\nend\n",
    );
    write(&kit.join("van.msh"), "");
    write(&kit.join("mat/van.mtl"), &material("paint::/tex/red.dds"));
    let found = says(
        &m.ws(),
        "from the mod 'paint', which isn't on this computer",
    );
    assert_eq!(found, [(Severity::Warning, None)]);

    write(
        &m.root.join("mine/paint/mod.json"),
        r#"{ "modId": "paint", "revision": 1 }"#,
    );
    assert_eq!(
        says(&m.ws(), "\"paint::/tex/red.dds\", which isn't there").len(),
        1
    );
    write(&m.root.join("mine/paint/content/tex/red.dds"), "");
    assert!(says(&m.ws(), "isn't there").is_empty());
    let found = says(&m.ws(), "neither mod lists it");
    assert_eq!(found, [(Severity::Warning, Some(Repair::Dependencies))]);
    m.fix(Repair::Dependencies);
    assert_eq!(m.mod_json()["dependencies"][1]["mod"]["modId"], "paint");
    assert!(says(&m.ws(), "neither mod lists it").is_empty());
}

/// Borrowing brings an entry with every field that published mods have: the game leaves a
/// mod out of its list if it can't read its mod.json.
#[test]
fn every_entry_is_whole_whatever_is_known_of_the_mod() {
    for name in [None, Some("Kit")] {
        let mut mj = tpf3_formats::modjson::ModJson::new("pep");
        mj.add_dependency("kit", name);
        assert!(needs::sparse(&mj).is_empty());
        let v: Value = serde_json::from_str(&mj.to_json()).unwrap();
        let mut wanted = whole(1, -1);
        wanted[0]["modInfo"]["displayName"] = json!(name.unwrap_or("kit"));
        assert_eq!(v["dependencies"], wanted);
    }
}

#[test]
fn entries_the_game_could_not_read() {
    let mut odd = whole(1, -1);
    odd[0]["mod"]["revisionMin"] = json!("1");
    odd[0]["optional"] = json!("false");
    odd[0]["modInfo"]["url"] = Value::Null;
    let m = setup("", odd);
    assert_eq!(says(&m.ws(), "of dependency #1 is").len(), 3);
    let twice = [whole(1, -1), whole(1, -1)];
    let m = setup("", json!([twice[0][0], twice[1][0]]));
    assert_eq!(says(&m.ws(), "listed twice").len(), 1);
    let m = setup("", json!([{ "mod": { "modId": "pep" } }]));
    assert_eq!(says(&m.ws(), "this mod itself").len(), 1);
}

#[test]
fn mods_that_need_each_other_and_mods_with_one_id() {
    let m = setup("kit::/sound/motor.snd", whole(1, -1));
    assert!(says(&m.ws(), "in turn").is_empty() && says(&m.ws(), "only one").is_empty());
    write(
        &m.root.join("mine/kit_folder/mod.json"),
        r#"{ "modId": "kit", "revision": 3, "dependencies": [{ "mod": { "modId": "pep" } }] }"#,
    );
    assert_eq!(says(&m.ws(), "in turn").len(), 1);
    write(
        &m.root.join("mine/pep test/mod.json"),
        r#"{ "modId": "pep", "revision": 1 }"#,
    );
    assert_eq!(says(&m.ws(), "shows only one of them").len(), 1);
}

/// Saved with a byte order mark, by Notepad for one.
#[test]
fn a_mod_json_with_a_byte_order_mark_still_gets_its_dependency() {
    let m = setup("kit::/sound/motor.snd", Value::Null);
    let file = m.root.join("mine/pep/mod.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("\u{feff}{text}")).unwrap();
    m.fix(Repair::Dependencies);
    assert_eq!(m.mod_json()["dependencies"], whole(1, -1));
}
