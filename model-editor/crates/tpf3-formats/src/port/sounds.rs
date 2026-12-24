//! Converts sound sets.
//!
//! A TPF2 sound set names its loops and events, and has a function that works out how
//! loud and how high each one is. TPF3 wants curves instead. The function is called with
//! many speeds and powers, and the values it gives are written down as curves. Brakes,
//! wheel squeal, rail joints and steam chuffs have helpers of their own in both games,
//! which `builtins.lua` recognises.

use mlua::{Function, Table, Value};

use super::script::Script;
use crate::lua::quote;
use crate::soundset::{Arg, Helper, Sound, SoundSet, HELPERS};

/// The game's own sets that went by a short name in TPF2.
pub const GAME_SETS: &[(&str, &str, &str)] = &[
    ("train_diesel", "train", "Diesel"),
    ("train_electric_modern", "train", "Electric, modern"),
    ("train_electric_old", "train", "Electric, old"),
    ("train_steam_modern", "train", "Steam, modern"),
    ("train_steam_old", "train", "Steam, old"),
    ("cabcar_modern", "train", "Cab car"),
    ("waggon_modern", "waggon", "Coach, modern"),
    ("waggon_old", "waggon", "Coach, old"),
    ("waggon_freight_modern", "waggon", "Goods wagon, modern"),
    ("waggon_freight_old", "waggon", "Goods wagon, old"),
];

/// Where TPF3 keeps the set that TPF2 called `name`.
pub fn game_set(name: &str) -> Option<String> {
    GAME_SETS
        .iter()
        .find(|(n, ..)| *n == name)
        .map(|(n, group, _)| format!("::/vehicle/{group}/shared/sound/{n}.snd"))
}

/// The set to use when a vehicle's own can't be: by its engine, or as a wagon.
pub fn stand_in(engine: Option<&str>, passengers: bool, modern: bool) -> &'static str {
    match (engine, passengers, modern) {
        (Some("STEAM"), ..) => "train_steam_old",
        (Some("DIESEL"), ..) => "train_diesel",
        (Some(_), _, true) => "train_electric_modern",
        (Some(_), _, false) => "train_electric_old",
        (None, true, true) => "waggon_modern",
        (None, true, false) => "waggon_old",
        (None, false, true) => "waggon_freight_modern",
        (None, false, false) => "waggon_freight_old",
    }
}

/// Where TPF3 has a sound of TPF2's own (`vehicle/train/brakes.wav`), if it kept it.
pub fn stock_sound(file: &str) -> Option<String> {
    let name = file.replace('\\', "/");
    let name = name.trim_start_matches('/').strip_prefix("vehicle/")?;
    let (folder, file) = name.rsplit_once('/')?;
    let stem = file.strip_suffix(".wav")?;
    include_str!("stock_sounds.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once(": "))
        .find_map(|(place, names)| {
            let (group, dir) = place.split_once('/')?;
            let has = dir == folder
                && names.split(' ').any(|n| match n.split_once("..") {
                    None => n == stem,
                    Some((first, last)) => {
                        let start = first.trim_end_matches(|c: char| c.is_ascii_digit());
                        let number = |s: &str| s.parse::<u32>().ok();
                        match (
                            stem.strip_prefix(start).and_then(number),
                            number(&first[start.len()..]),
                            number(last),
                        ) {
                            (Some(n), Some(a), Some(b)) => (a..=b).contains(&n),
                            _ => false,
                        }
                    }
                });
            has.then(|| format!("::/vehicle/{group}/shared/sound/{name}"))
        })
}

pub struct Converted {
    /// The `.snd.lua`.
    pub text: String,
    pub notes: Vec<String>,
}

/// What a loop or event does at one speed and power.
struct Now {
    gain: f64,
    pitch: f64,
    kind: Option<String>,
    a: Option<f64>,
    b: Option<f64>,
}

fn number(t: &Table, key: &str) -> Option<f64> {
    t.raw_get::<Option<f64>>(key).ok().flatten()
}

fn now(t: Option<Table>) -> Now {
    let Some(t) = t else {
        return Now {
            gain: 1.0,
            pitch: 1.0,
            kind: None,
            a: None,
            b: None,
        };
    };
    Now {
        gain: number(&t, "gain").unwrap_or(1.0),
        pitch: number(&t, "pitch").unwrap_or(1.0),
        kind: t.raw_get("__kind").ok().flatten(),
        a: number(&t, "__a"),
        b: number(&t, "__b"),
    }
}

/// The set's function, called with one speed and power.
struct Update<'a> {
    script: &'a Script,
    f: Option<Function>,
}

impl Update<'_> {
    fn at(&self, speed: f64, power: f64) -> Result<Option<Table>, String> {
        let Some(f) = &self.f else { return Ok(None) };
        let run = || -> mlua::Result<Option<Table>> {
            let input = self.script.lua().create_table()?;
            for (k, v) in [
                ("speed01", speed),
                ("power01", power),
                ("speed", speed * 40.0),
                ("topSpeed", 40.0),
                ("weight", 60.0),
                ("numAxles", 4.0),
                ("brakeDecel", 0.0),
                ("sideForce", 0.0),
                ("maxSideForce", 1.0),
                ("gameSpeedUp", 1.0),
                ("chuffStep", 1.0),
            ] {
                input.set(k, v)?;
            }
            f.call(input)
        };
        run().map_err(|e| {
            let e = e.to_string();
            e.lines().next().unwrap_or_default().to_string()
        })
    }

    fn part(&self, group: &str, key: Value, speed: f64, power: f64) -> Result<Now, String> {
        let t = self.at(speed, power)?;
        let part = t
            .and_then(|t| t.get::<Option<Table>>(group).ok().flatten())
            .and_then(|t| t.get::<Option<Table>>(key).ok().flatten());
        Ok(now(part))
    }

    /// Where on the 0 to 1 scale to look: evenly, and wherever a curve bends.
    fn grid(&self) -> Result<Vec<f64>, String> {
        for i in 0..=10 {
            self.at(i as f64 / 10.0, 1.0 - i as f64 / 10.0)?;
        }
        let mut grid: Vec<f64> = (0..=20).map(|i| i as f64 / 20.0).collect();
        if let Ok(bends) = self.script.lua().globals().get::<Table>("__bends") {
            for (x, _) in bends.pairs::<f64, Value>().flatten() {
                // Just after it too, for a curve that jumps.
                grid.extend(
                    [x, x + 0.001]
                        .into_iter()
                        .filter(|x| (0.0..=1.0).contains(x)),
                );
            }
        }
        grid.sort_by(f64::total_cmp);
        grid.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        grid.truncate(400);
        Ok(grid)
    }
}

type Curve = Vec<[f64; 2]>;

/// Leave out the points that a straight line between their neighbours gives anyway.
fn simplified(points: &Curve) -> Curve {
    fn keep(p: &[[f64; 2]], from: usize, out: &mut Vec<usize>) {
        let ([x0, y0], [x1, y1]) = (p[0], p[p.len() - 1]);
        let far = p
            .iter()
            .enumerate()
            .map(|(i, [x, y])| {
                let line = y0 + (y1 - y0) * (x - x0) / (x1 - x0).max(1e-12);
                (i, (y - line).abs())
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = far.filter(|(i, d)| *d > 0.002 && *i > 0 && *i + 1 < p.len()) {
            keep(&p[..=i], from, out);
            out.push(from + i);
            keep(&p[i..], from + i, out);
        }
    }
    let Some(last) = points.len().checked_sub(1).filter(|n| *n > 0) else {
        return points.clone();
    };
    let mut at = vec![0];
    keep(points, 0, &mut at);
    at.push(last);
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    at.into_iter()
        .map(|i| [points[i][0], points[i][1]].map(round))
        .collect()
}

fn spread(c: &Curve) -> f64 {
    let (lo, hi) = c.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
        (lo.min(p[1]), hi.max(p[1]))
    });
    (hi - lo).max(0.0)
}

fn helper(name: &str) -> &'static Helper {
    HELPERS
        .iter()
        .find(|h| h.func == name)
        .expect("one of the game's helpers")
}

fn sound(func: &str, args: Vec<Arg>) -> Sound {
    let mut s = Sound::new(helper(func));
    for (slot, a) in s.args.iter_mut().zip(args) {
        *slot = a;
    }
    s
}

fn vehicle(input: &str) -> Arg {
    Arg::Pair("vehicle".into(), input.into())
}

/// Tonnes in the old games, kilograms in TPF3.
fn weight(tonnes: Option<f64>, usual: f64) -> Arg {
    Arg::Number(tonnes.unwrap_or(usual) * 1000.0)
}

/// Volume and pitch curves, and what each follows.
fn curves(
    up: &Update,
    grid: &[f64],
    group: &str,
    key: Value,
    notes: &mut Vec<String>,
    what: &str,
) -> Result<(Curve, Curve, &'static str, &'static str), String> {
    let mut by = [[Curve::new(), Curve::new()], [Curve::new(), Curve::new()]];
    for x in grid {
        for (i, (s, p)) in [(*x, 1.0), (0.5, *x)].into_iter().enumerate() {
            let n = up.part(group, key.clone(), s, p)?;
            by[i][0].push([*x, n.gain]);
            by[i][1].push([*x, n.pitch]);
        }
    }
    let mut pick = |which: usize| {
        let (s, p) = (spread(&by[0][which]), spread(&by[1][which]));
        if s.min(p) > 0.05 {
            notes.push(format!(
                "{what} followed both speed and power; its {} now follows {} only",
                ["volume", "pitch"][which],
                if p > s { "power" } else { "speed" }
            ));
        }
        if p > s {
            (simplified(&by[1][which]), "power01")
        } else {
            (simplified(&by[0][which]), "speed01")
        }
    };
    let ((gain, by_gain), (pitch, by_pitch)) = (pick(0), pick(1));
    Ok((gain, pitch, by_gain, by_pitch))
}

/// Read the set in `src` and write it for TPF3. `file` gives a sound's path in the new
/// mod, or nothing if there is no such sound.
pub fn convert(
    script: &Script,
    src: &str,
    name: &str,
    mut file: impl FnMut(&str) -> Option<String>,
) -> Result<Converted, String> {
    let data = script.table(src, name)?;
    let up = Update {
        script,
        f: data.get("updateFn").ok().flatten(),
    };
    let grid = up.grid()?;
    let mut notes = Vec::new();
    let mut set = SoundSet::parse(&SoundSet::empty_file()).map_err(|e| e.to_string())?;
    let short = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();

    let tracks: Vec<Table> = data
        .get::<Option<Table>>("tracks")
        .ok()
        .flatten()
        .map(|t| t.sequence_values().flatten().collect())
        .unwrap_or_default();
    // The parts of a steam engine: loops, then chuffs.
    let (mut idle, mut fast, mut steam) = (None, None, (None, None));
    for (i, t) in tracks.iter().enumerate() {
        let old: String = t.get("name").unwrap_or_default();
        let dist = Arg::Number(number(t, "refDist").unwrap_or(25.0));
        let key = Value::Integer(i as i64 + 1);
        let first = up.part("tracks", key.clone(), 0.5, 1.0)?;
        // A common way to say "nothing here".
        if old.is_empty() || short(&old).starts_with("silence") {
            continue;
        }
        let Some(new) = file(&old) else {
            notes.push(format!("{} is missing, so it was left out", short(&old)));
            continue;
        };
        let new_file = Arg::Text(new);
        match first.kind.as_deref() {
            Some("brake") => set.sounds.push(sound(
                "addTrackBrake",
                vec![new_file, dist, Arg::Number(first.a.unwrap_or(1.0))],
            )),
            Some("squeal") => set
                .sounds
                .push(sound("addTrackSqueal", vec![new_file, dist])),
            Some("chuffIdle") => {
                steam = (first.a, first.b);
                idle = Some((new_file, dist));
            }
            Some("chuffFast") => fast = Some(new_file),
            _ => {
                let (gain, pitch, by_gain, by_pitch) =
                    curves(&up, &grid, "tracks", key, &mut notes, &short(&old))?;
                if gain.iter().all(|p| p[1] < 0.002) {
                    notes.push(format!(
                        "{} was never heard, so it was left out",
                        short(&old)
                    ));
                    continue;
                }
                let mut args = vec![
                    new_file,
                    dist,
                    Arg::Curve(gain),
                    Arg::Curve(pitch),
                    vehicle(by_gain),
                ];
                if by_pitch != by_gain {
                    args.push(vehicle(by_pitch));
                }
                set.sounds.push(sound("addTrackParam01", args));
            }
        }
    }

    let mut events: Vec<(String, Table)> = data
        .get::<Option<Table>>("events")
        .ok()
        .flatten()
        .map(|t| t.pairs().flatten().collect())
        .unwrap_or_default();
    events.sort_by(|a, b| a.0.cmp(&b.0));
    for (key, t) in events {
        let old: Vec<String> = t.get("names").unwrap_or_default();
        let dist = Arg::Number(number(&t, "refDist").unwrap_or(25.0));
        let mut new = Vec::new();
        for f in &old {
            match file(f) {
                Some(f) => new.push(f),
                None => notes.push(format!("{} is missing, so it was left out", short(f))),
            }
        }
        if new.is_empty() {
            continue;
        }
        let names = Arg::Texts(new);
        let as_value = |k: &str| script.lua().create_string(k).map(Value::String);
        let lua_key = as_value(&key).map_err(|e| e.to_string())?;
        let first = up.part("events", lua_key.clone(), 0.5, 1.0)?;
        match first.kind.as_deref() {
            Some("clacks") => set.sounds.push(sound(
                "addEventClacks",
                vec![names, dist, weight(first.a, 10.0)],
            )),
            Some("chuff") => match (idle.take(), fast.take()) {
                (Some((idle, tracks_dist)), Some(fast)) => set.sounds.push(sound(
                    "makeSteamTrain",
                    vec![
                        idle,
                        fast,
                        tracks_dist,
                        names,
                        dist,
                        Arg::Number(steam.0.unwrap_or(10.0)),
                        weight(steam.1, 100.0),
                    ],
                )),
                _ => notes.push("the steam sounds are incomplete, so they were left out".into()),
            },
            _ => {
                let mut quiet = Vec::new();
                let (gain, pitch, by, _) = curves(&up, &grid, "events", lua_key, &mut quiet, &key)?;
                let plain = |c: &Curve| c.iter().all(|p| (p[1] - 1.0).abs() < 0.02);
                set.sounds.push(if plain(&gain) && plain(&pitch) {
                    sound("addEvent", vec![Arg::Text(key), names, dist])
                } else {
                    sound(
                        "addEventParam01",
                        vec![
                            Arg::Text(key),
                            names,
                            dist,
                            Arg::Curve(gain),
                            Arg::Curve(pitch),
                            vehicle(by),
                        ],
                    )
                });
            }
        }
    }
    if set.sounds.is_empty() {
        return Err("none of its sounds could be found".into());
    }
    // Written afresh: every sound is new to the empty file.
    let text = set
        .apply_to(&SoundSet::empty_file())
        .map_err(|e| format!("{}: {e}", quote(name)))?;
    Ok(Converted { text, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    fn run(src: &str) -> Result<(SoundSet, Vec<String>), String> {
        let s = Script::new(Rc::new(|_| None), &BTreeMap::new(), false)?;
        let c = convert(&s, src, "test", |f| {
            stock_sound(f).or_else(|| f.starts_with("own/").then(|| f[4..].to_string()))
        })?;
        Ok((
            SoundSet::parse(&c.text).map_err(|e| e.to_string())?,
            c.notes,
        ))
    }

    #[test]
    fn a_function_becomes_curves() {
        let (set, notes) = run(r#"
local u = require "soundeffectsutil"
function data() return {
	tracks = {
		{ name = "own/motor.wav", refDist = 20 },
		{ name = "own/fan.wav", refDist = 25 },
		{ name = "vehicle/train/brakes.wav", refDist = 25 },
		{ name = "own/quiet.wav", refDist = 25 },
		{ name = "gone.wav", refDist = 25 },
	},
	events = {
		clacks = { names = { "vehicle/clack/modern/part_7.wav" }, refDist = 15 },
		horn = { names = { "own/horn.wav" }, refDist = 50 },
		openDoors = { names = { "own/open.wav" }, refDist = 5 },
	},
	updateFn = function (input) return {
		tracks = {
			{ gain = u.sampleCurve({ { 0, 0 }, { 0.163, 0.65 }, { 0.164, 0 }, { 1, 0 } }, input.speed01), pitch = 1 },
			{ gain = u.sampleCurve({ { 0, 0.2 }, { 1, 1 } }, input.power01), pitch = 0.8 + 0.4 * input.speed01 },
			u.brake(input.speed, input.brakeDecel, 0.4),
			{ gain = 0, pitch = 1 },
			{ gain = 1, pitch = 1 },
		},
		events = {
			clacks = u.clacks(input.speed, input.weight, input.numAxles, 12, input.gameSpeedUp),
			horn = { gain = 0.5, pitch = 1 },
		},
	} end,
} end"#)
        .unwrap();
        let by = |f: &str| set.sounds.iter().find(|s| s.helper.func == f).unwrap();
        let motor = &set.sounds[0];
        assert_eq!(motor.arg("name"), Some(&Arg::Text("motor.wav".into())));
        // The sudden end is still sudden.
        assert_eq!(
            motor.arg("gainCurve"),
            Some(&Arg::Curve(vec![
                [0.0, 0.0],
                [0.163, 0.65],
                [0.164, 0.0],
                [1.0, 0.0]
            ]))
        );
        let fan = &set.sounds[1];
        assert_eq!(fan.arg("infoGain"), Some(&vehicle("power01")));
        assert_eq!(fan.arg("infoPitch"), Some(&vehicle("speed01")));
        assert_eq!(
            fan.arg("pitchCurve"),
            Some(&Arg::Curve(vec![[0.0, 0.8], [1.0, 1.2]]))
        );
        assert_eq!(by("addTrackBrake").arg("maxGain"), Some(&Arg::Number(0.4)));
        assert_eq!(
            by("addEventClacks").arg("axleRefWeight"),
            Some(&Arg::Number(12000.0))
        );
        assert_eq!(
            by("addEvent").arg("key"),
            Some(&Arg::Text("openDoors".into()))
        );
        assert_eq!(
            by("addEventParam01").arg("key"),
            Some(&Arg::Text("horn".into()))
        );
        assert_eq!(set.sounds.len(), 6);
        assert!(notes.iter().any(|n| n.contains("gone.wav is missing")));
        assert!(notes
            .iter()
            .any(|n| n.contains("quiet.wav was never heard")));
    }

    #[test]
    fn sets_made_with_the_old_helpers() {
        let (set, _) = run(r#"
local s = require "soundsetutil"
function data()
	local d = s.makeSoundSet()
	s.addTrackParam01(d, "own/a.wav", 18, { { 0, 0 }, { 0.5, 1 } }, { { 0, 1 }, { 1, 2 } }, "speed01")
	s.addTrackSqueal(d, "vehicle/train/wheels_ringing1.wav", 25)
	s.makeSteamTrain(d, "own/i.wav", "own/f.wav", 20, { "vehicle/train_steam_old/chuff_10.wav" }, 30, 9, 80)
	s.addEventClacks(d, { "own/c.wav" }, 15, 8)
	return d
end"#)
        .unwrap();
        let funcs: Vec<&str> = set.sounds.iter().map(|s| s.helper.func).collect();
        assert_eq!(
            funcs,
            [
                "addTrackParam01",
                "addTrackSqueal",
                "makeSteamTrain",
                "addEventClacks"
            ]
        );
        assert_eq!(set.sounds[2].arg("refWeight"), Some(&Arg::Number(80000.0)));
        assert!(run("function data() return { tracks = {} } end").is_err());
        assert!(run(
            "function data() return { tracks = {}, updateFn = function(i) return i.x.y end } end"
        )
        .is_err());
    }

    #[test]
    fn stock_sounds_are_known_by_name() {
        assert_eq!(
            stock_sound("vehicle/clack/modern/part_10.wav").as_deref(),
            Some("::/vehicle/train/shared/sound/clack/modern/part_10.wav")
        );
        assert!(stock_sound("vehicle/clack/modern/part_11.wav").is_none());
        assert!(stock_sound("vehicle/train_electric_modern/horn_13.wav").is_none());
        assert!(stock_sound("vehicle/waggon_modern/_waggon_modern.wav").is_some());
        assert!(GAME_SETS.iter().all(|(n, ..)| game_set(n).is_some()));
    }
}
