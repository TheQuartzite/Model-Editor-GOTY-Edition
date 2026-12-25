//! Reads an old mod and lists what is in it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::script::Script;
use super::sounds;
use super::source::Source;
use super::value::V;

pub const MODELS: &str = "res/models/model/";
pub const UNITS: &str = "res/config/multiple_unit/";
pub const SETS: &str = "res/config/sound_set/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Game {
    Tpf1,
    Tpf2,
}

impl Game {
    pub fn name(self) -> &'static str {
        match self {
            Game::Tpf1 => "TPF1",
            Game::Tpf2 => "TPF2",
        }
    }
}

/// What a vehicle runs on, and what TPF3 calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Carrier {
    Rail,
    Tram,
    Bus,
    Truck,
    Ship,
    Plane,
    Helicopter,
}

impl Carrier {
    /// The folder below `content/vehicle/` that TPF3 keeps them in.
    pub fn folder(self) -> &'static str {
        match self {
            Carrier::Rail => "train",
            Carrier::Tram => "tram",
            Carrier::Bus => "bus",
            Carrier::Truck => "truck",
            Carrier::Ship => "ship",
            Carrier::Plane => "plane",
            Carrier::Helicopter => "helicopter",
        }
    }

    pub fn is_road(self) -> bool {
        matches!(self, Carrier::Bus | Carrier::Truck)
    }

    pub fn is_air(self) -> bool {
        matches!(self, Carrier::Plane | Carrier::Helicopter)
    }
}

/// The parts of the metadata that say how a vehicle moves.
pub const BODIES: [&str; 4] = ["railVehicle", "roadVehicle", "waterVehicle", "airVehicle"];

/// The one of [`BODIES`] that a model has.
pub fn body(data: &V) -> Option<&V> {
    BODIES.iter().find_map(|b| data.at(&["metadata", b]))
}

#[derive(Debug)]
pub struct Vehicle {
    /// Below `res/models/model/`, in its real spelling.
    pub file: String,
    pub name: String,
    pub carrier: Carrier,
    pub years: (i64, i64),
    /// `ELECTRIC`, `DIESEL`, `STEAM`, `HORSE`; none for a wagon.
    pub engine: Option<String>,
    pub passengers: bool,
    /// Only the heading of a group of vehicles in the old game's menu.
    pub heading: bool,
    /// There's nothing to see in it.
    pub empty: bool,
    pub sound: Option<String>,
    pub game: Game,
    pub data: V,
}

impl Vehicle {
    pub fn kind(&self) -> &'static str {
        match self.carrier {
            Carrier::Rail => {}
            Carrier::Tram => return "Tram",
            Carrier::Bus => return "Bus",
            Carrier::Truck => return "Truck",
            Carrier::Ship => return "Ship",
            Carrier::Plane => return "Plane",
            Carrier::Helicopter => return "Helicopter",
        }
        match (self.engine.as_deref(), self.passengers) {
            (Some("STEAM"), _) => "Steam",
            (Some("DIESEL"), _) => "Diesel",
            (Some(_), _) => "Electric",
            (None, true) => "Coach",
            (None, false) => "Wagon",
        }
    }
}

#[derive(Debug)]
pub struct TrainSet {
    /// Below `res/config/multiple_unit/`.
    pub file: String,
    pub name: String,
    /// The vehicles it names, as keys of [`OldMod::vehicle`].
    pub parts: Vec<String>,
    pub data: V,
}

/// How a sound set can come along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundPlan {
    /// The mod's own, converted.
    Own,
    /// One of the game's, which TPF3 has too.
    Game,
    /// Its own, but it can't be converted, with the reason.
    Unreadable(String),
    /// Neither in the mod nor in the game.
    Missing,
}

#[derive(Debug)]
pub struct SoundUse {
    pub name: String,
    pub plan: SoundPlan,
    /// The old games' sets that fit the first vehicle using it, best first.
    pub stand_ins: &'static [&'static str],
    /// Keys of the vehicles that use it.
    pub vehicles: Vec<String>,
}

#[derive(Debug)]
pub struct OldMod {
    pub source: Arc<Source>,
    pub game: Game,
    pub name: String,
    pub description: String,
    pub authors: Vec<(String, Option<String>)>,
    /// By language, then by key.
    pub strings: BTreeMap<String, BTreeMap<String, String>>,
    pub vehicles: Vec<Vehicle>,
    pub sets: Vec<TrainSet>,
    pub sounds: Vec<SoundUse>,
    /// What else is in it and stays behind: what, and how many.
    pub others: Vec<(&'static str, usize)>,
    /// Files that couldn't be read, with the reason.
    pub problems: Vec<(String, String)>,
    globals: BTreeMap<String, V>,
}

/// `vehicle\Train/../X.MDL` → `vehicle/x.mdl`: how files are told apart.
pub fn key(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for p in path.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/").to_lowercase()
}

pub fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// A name for people from a file name.
fn spelled_out(path: &str) -> String {
    let words = stem(path).replace(['_', '-'], " ");
    let mut c = words.trim().chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

impl OldMod {
    pub fn read(picked: &Path, progress: &(dyn Fn(f32) + Sync)) -> Result<OldMod, String> {
        let source = Arc::new(Source::open(picked)?);
        let mut m = OldMod {
            game: Game::Tpf2,
            name: String::new(),
            description: String::new(),
            authors: Vec::new(),
            strings: BTreeMap::new(),
            vehicles: Vec::new(),
            sets: Vec::new(),
            sounds: Vec::new(),
            others: Vec::new(),
            problems: Vec::new(),
            globals: BTreeMap::new(),
            source,
        };
        m.read_strings();
        m.read_info();
        m.read_vehicles(progress);
        m.read_sets();
        m.find_headings();
        m.read_sounds();
        let unread = m.problems.iter().any(|(f, _)| f.starts_with(MODELS));
        if m.vehicles.is_empty() && !unread {
            let has = m
                .others
                .iter()
                .map(|(w, n)| format!("{n} {w}"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(if has.is_empty() {
                "There are no vehicles in it.".into()
            } else {
                format!("There are no vehicles for players in it, only {has}. Those can't be ported yet.")
            });
        }
        Ok(m)
    }

    /// Something that runs this mod's files.
    pub fn script(&self) -> Result<Script, String> {
        let source = self.source.clone();
        Script::new(
            Rc::new(move |n| source.script(n)),
            &self.globals,
            // Only mods that set names in strings.lua use names that may be missing.
            !self.globals.is_empty(),
        )
    }

    /// Run a settings file of the mod.
    pub fn run(&self, path: &str) -> Result<V, String> {
        let src = self
            .source
            .text(path)
            .ok_or_else(|| "it isn't there".to_string())?;
        self.script()?.data(&src, stem_and_ending(path))
    }

    pub fn vehicle(&self, k: &str) -> Option<&Vehicle> {
        self.vehicles.iter().find(|v| key(&v.file) == k)
    }

    /// A text in English, or whatever language there is.
    pub fn say(&self, v: Option<&V>) -> String {
        let Some(v) = v else { return String::new() };
        let text = v.text().unwrap_or_default();
        if !matches!(v, V::Tr(_)) {
            return text.to_string();
        }
        ["en"]
            .iter()
            .filter_map(|l| self.strings.get(*l))
            .chain(self.strings.values())
            .find_map(|l| l.get(text))
            .cloned()
            .unwrap_or_else(|| text.to_string())
    }

    fn read_strings(&mut self) {
        let Some(src) = self.source.text("strings.lua") else {
            return;
        };
        let script = match self.script() {
            Ok(s) => s,
            Err(e) => return self.problems.push(("strings.lua".into(), e)),
        };
        let before: BTreeSet<String> = script.globals().into_keys().collect();
        match script.data(&src, "strings.lua") {
            Ok(V::Map(langs)) => {
                for (lang, texts) in langs {
                    if let V::Map(t) = texts {
                        let t = t
                            .into_iter()
                            .filter_map(|(k, v)| Some((k, v.text()?.to_string())))
                            .collect();
                        self.strings.insert(lang, t);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => self.problems.push(("strings.lua".into(), e)),
        }
        self.globals = script
            .globals()
            .into_iter()
            .filter(|(k, _)| !before.contains(k) && k != "data")
            .collect();
    }

    fn read_info(&mut self) {
        let info = match self.run("mod.lua") {
            Ok(mut v) => v.take("info").unwrap_or_default(),
            Err(e) => {
                // Some put it together with scripts that need the running game.
                let text = self.source.text("mod.lua").unwrap_or_default();
                let read = info_from_text(&text);
                if !text.is_empty() && read.get("name").is_none() {
                    self.problems.push(("mod.lua".into(), e));
                }
                read
            }
        };
        self.name = self.say(info.get("name")).trim().to_string();
        if self.name.is_empty() {
            self.name = spelled_out(&self.source.name());
        }
        self.description = self.say(info.get("description")).trim().to_string();
        for a in info.get("authors").map(V::list).unwrap_or_default() {
            let name = a.get("name").and_then(V::text).unwrap_or_default().trim();
            if !name.is_empty() {
                let role = a.get("role").and_then(V::text).map(String::from);
                self.authors.push((name.to_string(), role));
            }
        }
    }

    fn read_vehicles(&mut self, progress: &(dyn Fn(f32) + Sync)) {
        let mut todo = Vec::new();
        for path in self.source.list(MODELS, ".mdl") {
            let text = self.source.text(path).unwrap_or_default();
            let k = path.to_lowercase();
            // Some mods put the metadata together in a script of their own.
            let built = text.contains("require")
                && [
                    "train", "waggon", "wagon", "tram", "bus", "truck", "ship", "plane",
                ]
                .iter()
                .any(|d| k.contains(&format!("/vehicle/{d}/")));
            if built || BODIES.iter().any(|b| text.contains(b)) {
                todo.push(path.to_string());
            }
        }
        let next = AtomicUsize::new(0);
        let found = Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .min(todo.len().max(1));
        let this = &*self;
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = todo.get(i) else { break };
                    let got = this.run(path);
                    found
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((path, got));
                    progress(i as f32 / todo.len() as f32);
                });
            }
        });
        let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
        found.sort_by_key(|(p, _)| p.to_lowercase());
        let mut vehicles = Vec::new();
        let mut problems = Vec::new();
        let mut cars = 0;
        for (path, got) in found {
            match got {
                Ok(data) if body(&data).is_some() => {
                    let car = data.at(&["metadata", "roadVehicle"]).is_some()
                        && data.at(&["metadata", "transportVehicle"]).is_none();
                    if car {
                        cars += 1;
                    } else {
                        vehicles.push(self.vehicle_from(&path[MODELS.len()..], data));
                    }
                }
                Ok(_) => {}
                Err(e) => problems.push((path.clone(), e)),
            }
        }
        self.problems.append(&mut problems);
        // One file in the newer layout says which game the mod is for.
        self.game = if vehicles.is_empty() || vehicles.iter().any(|v| v.game == Game::Tpf2) {
            Game::Tpf2
        } else {
            Game::Tpf1
        };
        for v in &mut vehicles {
            v.game = self.game;
        }
        self.vehicles = vehicles;
        let cons = self.source.list("res/construction/", ".con").count()
            + self.source.list("res/construction/", ".module").count();
        self.others = [("private cars", cars), ("constructions", cons)]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect();
    }

    fn vehicle_from(&self, file: &str, data: V) -> Vehicle {
        let meta = |p: &[&str]| data.get("metadata").and_then(|m| m.at(p));
        let year = |k: &str| {
            meta(&["availability", k])
                .and_then(V::num)
                .map_or(0, |n| n as i64)
        };
        let body = body(&data).unwrap_or(&V::Nil);
        let mut engine = engines(body).first().map(|e| {
            let kind = e.get("type").and_then(V::text).unwrap_or("DIESEL");
            kind.to_uppercase()
        });
        let name = self.say(meta(&["description", "name"]));
        let loads = super::cargo::loads(meta(&["transportVehicle"]).unwrap_or(&V::Nil));
        let passengers = loads.iter().flatten().flat_map(|l| &l.entries).any(|e| {
            e.get("type")
                .and_then(V::text)
                .is_none_or(|t| t == "PASSENGERS")
        });
        let sound = [body.get("soundSet"), meta(&["soundConfig", "soundSet"])]
            .into_iter()
            .flatten()
            .find_map(|s| {
                s.text()
                    .or_else(|| s.get("name").and_then(V::text))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            });
        let has = |b: &str| meta(&[b]).is_some();
        let says = |v: Option<&V>, what: &str| {
            v.and_then(V::text)
                .is_some_and(|t| t.eq_ignore_ascii_case(what))
        };
        let carrier = if has("railVehicle") {
            if says(meta(&["transportVehicle", "carrier"]), "TRAM") {
                Carrier::Tram
            } else {
                Carrier::Rail
            }
        } else if has("waterVehicle") {
            Carrier::Ship
        } else if has("airVehicle") {
            let lifts = body.get("isHelicopter") == Some(&V::Bool(true));
            if lifts || says(body.get("type"), "HELICOPTER") {
                Carrier::Helicopter
            } else {
                Carrier::Plane
            }
        } else if passengers {
            Carrier::Bus
        } else {
            Carrier::Truck
        };
        // Ships don't say what drives them.
        if carrier == Carrier::Ship && sound.as_ref().is_some_and(|s| s.contains("steam")) {
            engine = Some("STEAM".into());
        }
        // TPF2 reads TPF1's layout too, but its files have a version, name their loads
        // differently and count days instead of years.
        let old = data
            .get("lods")
            .map(V::list)
            .unwrap_or_default()
            .iter()
            .all(|l| l.get("node").is_none());
        let newer = data.get("version").is_some()
            || meta(&["transportVehicle", "compartments"]).is_some()
            || meta(&["transportVehicle", "compartmentsList"]).is_some()
            || meta(&["maintenance", "lifespan"])
                .and_then(V::num)
                .is_some_and(|n| n > 300.0);
        Vehicle {
            file: file.to_string(),
            name: if name.trim().is_empty() {
                spelled_out(file)
            } else {
                name.trim().to_string()
            },
            carrier,
            years: (year("yearFrom"), year("yearTo")),
            engine,
            passengers,
            heading: false,
            empty: !shows_something(&data),
            sound,
            game: if old && !newer {
                Game::Tpf1
            } else {
                Game::Tpf2
            },
            data,
        }
    }

    fn read_sets(&mut self) {
        let paths: Vec<String> = self.source.list(UNITS, ".lua").map(String::from).collect();
        for path in paths {
            match self.run(&path) {
                Ok(data) => {
                    let parts = data
                        .get("vehicles")
                        .map(V::list)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|v| v.get("name").and_then(V::text).map(key))
                        .collect();
                    let name = self.say(data.get("name"));
                    self.sets.push(TrainSet {
                        name: if name.trim().is_empty() {
                            spelled_out(&path)
                        } else {
                            name.trim().to_string()
                        },
                        file: path[UNITS.len()..].to_string(),
                        parts,
                        data,
                    });
                }
                Err(e) => self.problems.push((path, e)),
            }
        }
    }

    /// Vehicles that only stand for a group in the menu: others name them, and they
    /// aren't sold by themselves nor part of a train set.
    fn find_headings(&mut self) {
        let named: BTreeSet<String> = self
            .vehicles
            .iter()
            .filter_map(|v| Some((key(&v.file), group_of(&v.data)?)))
            .filter(|(own, group)| own != group)
            .map(|(_, group)| group)
            .collect();
        // Some are of another kind than the vehicles listed under them.
        let kinds: BTreeMap<String, Carrier> = self
            .vehicles
            .iter()
            .filter_map(|v| Some((group_of(&v.data)?, v.carrier)))
            .collect();
        let used: BTreeSet<&String> = self.sets.iter().flat_map(|s| &s.parts).collect();
        for v in &mut self.vehicles {
            let k = key(&v.file);
            let only_sets = v
                .data
                .at(&["metadata", "transportVehicle", "multipleUnitOnly"])
                .and_then(V::bool)
                .unwrap_or(false);
            v.heading = !used.contains(&k) && (v.empty || (named.contains(&k) && only_sets));
            if let (true, Some(c)) = (v.heading, kinds.get(&k)) {
                v.carrier = *c;
            }
        }
    }

    fn read_sounds(&mut self) {
        let mut uses: BTreeMap<String, SoundUse> = BTreeMap::new();
        for v in &self.vehicles {
            let Some(name) = v.sound.as_ref().filter(|_| !v.heading) else {
                continue;
            };
            uses.entry(name.to_lowercase())
                .or_insert_with(|| SoundUse {
                    name: name.clone(),
                    plan: SoundPlan::Missing,
                    stand_ins: sounds::stand_ins(v),
                    vehicles: Vec::new(),
                })
                .vehicles
                .push(key(&v.file));
        }
        for u in uses.values_mut() {
            u.plan = match self.own_set(&u.name) {
                Some(path) => match self.convert_set(&path, |f| Some(f.to_string())) {
                    Ok(_) => SoundPlan::Own,
                    Err(e) => SoundPlan::Unreadable(e),
                },
                None if sounds::is_old_set(&u.name) => SoundPlan::Game,
                None => SoundPlan::Missing,
            };
        }
        self.sounds = uses.into_values().collect();
    }

    /// The mod's own file for a sound set. It may be in a folder of its own.
    pub fn own_set(&self, name: &str) -> Option<String> {
        self.source
            .list(SETS, ".lua")
            .find(|p| stem(p).eq_ignore_ascii_case(name))
            .map(String::from)
    }

    pub fn convert_set(
        &self,
        path: &str,
        file: impl FnMut(&str) -> Option<String>,
    ) -> Result<sounds::Converted, String> {
        let src = self.source.text(path).ok_or("it isn't there")?;
        sounds::convert(&self.script()?, &src, stem_and_ending(path), file)
    }
}

/// Name, description and authors out of a `mod.lua` that couldn't be run.
fn info_from_text(text: &str) -> V {
    /// The text that `key = "…"` or `key = _("…")` gives, and what comes after it.
    fn value<'a>(text: &'a str, key: &str) -> Option<(V, &'a str)> {
        let mut rest = text;
        loop {
            let at = rest.find(key)?;
            let word = !rest[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            rest = &rest[at + key.len()..];
            let Some(v) = rest.trim_start().strip_prefix('=').filter(|_| word) else {
                continue;
            };
            let v = v.trim_start();
            let (v, tr) = match v.strip_prefix('_') {
                Some(v) => (v.trim_start_matches([' ', '(']), true),
                None => (v, false),
            };
            let quote = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (inside, after) = v[1..].split_once(quote)?;
            let v = if tr {
                V::Tr(inside.into())
            } else {
                V::s(inside)
            };
            return Some((v, after));
        }
    }
    let mut out = V::Map(BTreeMap::new());
    let Some(info) = text
        .match_indices("info")
        .map(|(i, _)| &text[i + 4..])
        .find(|t| t.trim_start().starts_with('='))
    else {
        return out;
    };
    let (about, authors) = info.split_once("authors").unwrap_or((info, ""));
    for k in ["name", "description"] {
        if let Some((v, _)) = value(about, k) {
            out.set(k, v);
        }
    }
    let mut left = authors.split("tags").next().unwrap_or("");
    let mut list = Vec::new();
    while let Some((name, after)) = value(left, "name") {
        list.push(V::map([("name", name)]));
        left = after;
    }
    out.set("authors", V::List(list));
    out
}

/// The engines of a vehicle. Road vehicles had only one.
pub fn engines(body: &V) -> Vec<V> {
    let one = body.get("engine").filter(|e| matches!(e, V::Map(_)));
    body.get("engines")
        .map(V::list)
        .unwrap_or_default()
        .iter()
        .chain(one)
        .filter(|e| !e.is_empty())
        .cloned()
        .collect()
}

/// The vehicle that a vehicle is grouped under.
pub fn group_of(data: &V) -> Option<String> {
    data.at(&["metadata", "transportVehicle", "groupFileName"])
        .and_then(V::text)
        .filter(|s| !s.is_empty())
        .map(key)
}

fn stem_and_ending(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn shows_something(data: &V) -> bool {
    fn mesh(n: &V) -> bool {
        n.get("mesh").is_some()
            || n.get("id").is_some()
            || n.get("children")
                .map(V::list)
                .unwrap_or_default()
                .iter()
                .any(mesh)
    }
    data.get("lods")
        .map(V::list)
        .unwrap_or_default()
        .iter()
        .any(|l| l.get("node").is_some_and(mesh) || mesh(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_mod_whose_script_needs_the_game() {
        let v = info_from_text(
            "local x = { fullname = 'no' }\nfunction data() return { info = {\n\
             name = _(\"mod_name\"), description = 'About it',\n\
             authors = { { name = \"One\" }, { name = \"Two\", role = \"CREATOR\" } },\n\
             tags = {}, params = { { name = \"Not a person\" } } } } end",
        );
        assert_eq!(v.get("name"), Some(&V::Tr("mod_name".into())));
        assert_eq!(v.get("description"), Some(&V::s("About it")));
        assert_eq!(v.get("authors").unwrap().list().len(), 2);
        assert!(info_from_text("").get("name").is_none());
    }
}
