//! Your staging area and the game's, compared and brought in line.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tpf3_formats::sync::*;

struct T {
    dir: tempfile::TempDir,
}

impl T {
    fn new() -> Self {
        let t = T {
            dir: tempfile::tempdir().unwrap(),
        };
        for d in ["mine", "game"] {
            fs::create_dir(t.p(d)).unwrap();
        }
        t
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    /// Write a file saved `age` minutes ago.
    fn put(&self, rel: &str, text: &str, age: u64) {
        let p = self.p(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        let f = fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age * 60))
            .unwrap();
    }
    fn a_mod(&self, rel: &str, id: &str) {
        self.put(
            &format!("{rel}/mod.json"),
            &format!(r#"{{"modId": "{id}"}}"#),
            99,
        );
    }
    fn get(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.p(rel)).ok()
    }
    fn compare(&self) -> Vec<Pair> {
        compare(&self.p("mine"), &self.p("game")).unwrap()
    }
    fn only(&self) -> Pair {
        let mut v = self.compare();
        assert_eq!(v.len(), 1);
        v.remove(0)
    }
    fn run(&self, preset: Preset, remove: bool) -> Done {
        let p = self.only();
        let acts = p.plan(preset, remove);
        apply(&[(p, acts)], &self.p("backups"), &[]).unwrap()
    }
}

/// Changed in yours, changed in the game's, left over in the game's, and uploaded.
fn edited() -> T {
    let t = T::new();
    for side in ["mine", "game"] {
        t.a_mod(&format!("{side}/bus_1"), "bus");
    }
    t.put("mine/bus_1/content/tex/side.dds", "new paint", 1);
    t.put("game/bus_1/content/tex/side.dds", "old paint", 50);
    t.put("mine/bus_1/content/tex/roof.dds", "roof", 1);
    t.put("game/bus_1/content/old/gone.dds", "renamed", 50);
    t.put("mine/bus_1/_metadata/modinfo.json", "{}", 50);
    t.put("game/bus_1/_metadata/modinfo.json", r#"{"tags": 1}"#, 1);
    t.put("game/bus_1/_metadata/mod.io_fileid.txt", "6587675\n", 5);
    t
}

#[test]
fn lists_mods_with_where_they_differ() {
    let t = T::new();
    t.a_mod("mine/a_1", "a");
    t.a_mod("game/b_1", "b");
    t.a_mod("mine/same_1", "same");
    t.a_mod("game/same_1", "same");
    // Same contents, copied later: still the same.
    t.put("mine/same_1/content/x.mdl", "x", 9);
    t.put("game/same_1/content/x.mdl", "x", 2);
    // The same mod in a folder with another name.
    t.a_mod("mine/tram_work", "tram");
    t.a_mod("game/tram_1", "tram");
    t.put("mine/tram_work/content/x.mdl", "x", 2);
    // Not mods.
    t.put("mine/notes/todo.txt", "", 1);
    t.put("game/tlconfig.lua", "", 1);
    let got: Vec<_> = t
        .compare()
        .into_iter()
        .map(|p| (p.name.clone(), p.state()))
        .collect();
    let want = [
        ("a_1", State::OnlyMine),
        ("b_1", State::OnlyGame),
        ("same_1", State::Same),
        ("tram_work", State::MineNewer),
    ]
    .map(|(n, s)| (n.to_string(), s));
    assert_eq!(got, want);
    let tram = t.compare().remove(3);
    assert_eq!(tram.game, t.p("game/tram_1"));
}

#[test]
fn newest_wins_both_ways() {
    let t = edited();
    let p = t.only();
    assert_eq!(p.state(), State::BothChanged);
    assert_eq!(p.modio_id.as_deref(), Some("6587675"));
    let done = t.run(Preset::Newest, false);
    assert_eq!((done.to_game, done.to_mine, done.removed), (2, 2, 0));
    assert_eq!(
        t.get("game/bus_1/content/tex/side.dds").unwrap(),
        "new paint"
    );
    assert_eq!(t.get("game/bus_1/content/tex/roof.dds").unwrap(), "roof");
    assert_eq!(
        t.get("mine/bus_1/_metadata/modinfo.json").unwrap(),
        r#"{"tags": 1}"#
    );
    assert!(t.p("mine/bus_1/_metadata/mod.io_fileid.txt").is_file());
    // A leftover isn't brought back or removed without being asked.
    assert!(!t.p("mine/bus_1/content/old").exists());
    let p = t.only();
    assert_eq!(p.state(), State::Unclear);
    assert_eq!(p.files.len(), 1);
}

#[test]
fn one_way_with_removal_keeps_the_modio_id_and_backs_up() {
    let t = edited();
    let done = t.run(Preset::ToGame, true);
    assert_eq!((done.to_game, done.to_mine, done.removed), (3, 0, 1));
    assert!(!t.p("game/bus_1/content/old").exists());
    assert_eq!(
        t.get("game/bus_1/_metadata/mod.io_fileid.txt").unwrap(),
        "6587675\n"
    );
    let kept = done.backup.unwrap();
    let game = t.p("game/bus_1/content");
    let game: PathBuf = game
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect();
    for (f, text) in [("tex/side.dds", "old paint"), ("old/gone.dds", "renamed")] {
        assert_eq!(fs::read_to_string(kept.join(&game).join(f)).unwrap(), text);
    }
    // Only the id is left to bring over.
    assert_eq!(t.only().files.len(), 1);
}

#[test]
fn a_different_modio_id_is_never_replaced() {
    let t = edited();
    t.put("mine/bus_1/_metadata/mod.io_fileid.txt", "1", 0);
    for preset in [Preset::Newest, Preset::ToGame, Preset::ToMine] {
        let p = t.only();
        let i = p.files.iter().position(|f| f.rel == MODIO_ID_FILE).unwrap();
        assert_eq!(p.plan(preset, true)[i], Act::Leave);
    }
}

#[test]
fn a_mod_only_in_one_goes_over_whole() {
    let t = T::new();
    t.a_mod("game/b_1", "b");
    t.put("game/b_1/content/x.mdl", "x", 5);
    t.run(Preset::Newest, false);
    assert_eq!(t.get("mine/b_1/content/x.mdl").unwrap(), "x");
    assert_eq!(t.only().state(), State::Same);
}

#[test]
fn never_into_the_game_or_the_same_folder() {
    let t = edited();
    let p = t.only();
    let acts = p.plan(Preset::Newest, false);
    let e = apply(&[(p, acts)], &t.p("backups"), &[t.p("game")]).unwrap_err();
    assert!(e.contains("never writes"), "{e}");
    assert_eq!(
        t.get("mine/bus_1/_metadata/modinfo.json").unwrap(),
        "{}",
        "nothing at all is written"
    );
    assert!(compare(&t.p("mine"), &t.p("mine")).is_err());
    assert!(compare(&t.p("mine"), &t.p("mine/bus_1")).is_err());
    assert!(compare(&t.p("mine"), Path::new("/nowhere/at/all")).is_err());
}

#[cfg(unix)]
#[test]
fn a_linked_mod_is_the_same_mod() {
    let t = T::new();
    t.a_mod("mine/bus_1", "bus");
    std::os::unix::fs::symlink(t.p("mine/bus_1"), t.p("game/bus_1")).unwrap();
    assert_eq!(t.only().state(), State::Same);
}
