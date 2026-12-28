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
        assert_eq!(found, [(Severity::Info, Some(Repair::Dependencies))]);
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
