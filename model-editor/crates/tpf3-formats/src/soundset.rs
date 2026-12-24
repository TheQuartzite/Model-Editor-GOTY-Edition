//! Sound sets: `.snd.lua` files that say what a vehicle, station or industry
//! sounds like.
//!
//! From the TPF3 modding docs (tf3-docs.transportfever.net, "Sound sets", and the
//! official wiki): every sound set of the game is built with a helper script,
//!
//! ```lua
//! local soundsetutil = require "::/scripts/soundsetutil.lua"
//!
//! function data()
//! local data = soundsetutil.makeSoundSet()
//! soundsetutil.addTrackParam01(data, "drive.wav", 18.0,
//!     { { 0.0, 0.0 }, { 0.1, 0.3 }, { 1.0, 1.0 } }, { { 0.0, 1.0 } }, { "vehicle", "speed01" })
//! soundsetutil.addEvent(data, "openDoors", { "bell.wav" }, 5.0)
//! return data
//! end
//! ```
//!
//! - *Tracks* loop; *events* play once each time the game triggers their key.
//! - Sound files are named from the `.snd.lua` file, like any TPF3 path.
//! - A model names its set in `metadata.soundConfig.soundSet.name`, without the
//!   `.lua`.
//!
//! The file is code, but it isn't run: each call of a known helper is read as one
//! sound. Editing rewrites only the arguments that changed; anything else in the
//! file stays as it was.

use std::collections::BTreeMap;

use crate::audio::Clip;
use crate::lua::{self, call_list, quote, Edits, Node, ParseError, Span, Value};
use crate::mdl_edit::num;
use crate::path::{rebase_for_copy, reference_to, ResPath, Resolved, Scope};

/// How the game's helper script is loaded from a mod.
const REQUIRE: &str = "::/scripts/soundsetutil.lua";

/// True for a content path or file name ending in `.snd.lua`.
pub fn is_sound_set(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".snd.lua")
}

/// What an argument of a helper holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// When an event plays (`"horn"`).
    Event,
    /// One sound file.
    File,
    /// Several, of which one is picked at random.
    Files,
    Number,
    /// `{ { input, value }, … }`
    Curve,
    /// What drives a curve: `{ "vehicle", "speed01" }`.
    Input,
    /// Three numbers.
    Three,
    /// `"file.script@function"`
    Script,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Param {
    /// Its name in the docs.
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub about: &'static str,
}

const fn p(id: &'static str, label: &'static str, kind: Kind, about: &'static str) -> Param {
    Param {
        id,
        label,
        kind,
        about,
    }
}

const KEY: Param = p("key", "Plays when", Kind::Event, "What triggers the sound");
const FILE: Param = p("name", "Sound file", Kind::File, "The .wav that loops");
const FILES: Param = p(
    "names",
    "Sound files",
    Kind::Files,
    "With several files, one is picked at random each time",
);
const DIST: Param = p(
    "refDist",
    "Reference distance",
    Kind::Number,
    "The distance the loudness is measured at (refDist). A larger number is heard from further away",
);
const GAIN: Param = p(
    "gainCurve",
    "Volume",
    Kind::Curve,
    "The volume for each input value; 1 is the file as it is",
);
const PITCH: Param = p(
    "pitchCurve",
    "Pitch",
    Kind::Curve,
    "The pitch for each input value; 1 is the file as it is, 2 an octave up",
);
const GAIN_IN: Param = p(
    "infoGain",
    "Volume follows",
    Kind::Input,
    "The value of the vehicle, station or industry that the volume follows",
);
const PITCH_IN: Param = p(
    "infoPitch",
    "Pitch follows",
    Kind::Input,
    "The value the pitch follows; the same as the volume if left out",
);
const SCRIPT: Param = p(
    "customUpdateScript",
    "Script",
    Kind::Script,
    "The function that works out volume and pitch, as file.script@function",
);

/// One of the functions of the game's `soundsetutil.lua`.
#[derive(Debug, PartialEq)]
pub struct Helper {
    pub func: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    /// The arguments after `data`.
    pub params: &'static [Param],
}

pub const HELPERS: &[Helper] = &[
    Helper {
        func: "addTrackParam01",
        label: "Loop with curves",
        about: "Loops, with a volume and pitch that follow the speed, engine power or another value.",
        params: &[FILE, DIST, GAIN, PITCH, GAIN_IN, PITCH_IN],
    },
    Helper {
        func: "addSimpleTrackParam01",
        label: "Loop that fades",
        about: "Loops at its own pitch, as loud as the value it follows.",
        params: &[FILE, DIST, GAIN_IN],
    },
    Helper {
        func: "addTrackDefault",
        label: "Constant loop",
        about: "Loops at the same volume and pitch all the time.",
        params: &[FILE, DIST],
    },
    Helper {
        func: "addEvent",
        label: "Event",
        about: "Plays once when something happens, such as the horn or the doors.",
        params: &[KEY, FILES, DIST],
    },
    Helper {
        func: "addEventParam01",
        label: "Event with curves",
        about: "Plays once when something happens, with a volume and pitch that follow a value.",
        params: &[KEY, FILES, DIST, GAIN, PITCH, GAIN_IN, PITCH_IN],
    },
    Helper {
        func: "addTrackBrake",
        label: "Brakes",
        about: "Loops while braking, by speed and braking force.",
        params: &[
            FILE,
            DIST,
            p(
                "maxGain",
                "Loudest volume",
                Kind::Number,
                "The most the brakes are heard; modern brakes have less",
            ),
        ],
    },
    Helper {
        func: "addTrackSqueal",
        label: "Wheel squeal",
        about: "Loops in tight curves and over switches, by speed and side force.",
        params: &[FILE, DIST],
    },
    Helper {
        func: "addEventClacks",
        label: "Rail joints",
        about: "Clacks as the axles run over rail joints, by speed, weight and number of axles.",
        params: &[
            FILES,
            DIST,
            p(
                "axleRefWeight",
                "Weight per axle",
                Kind::Number,
                "The weight on one axle when fully loaded",
            ),
        ],
    },
    Helper {
        func: "makeRoadVehicle2",
        label: "Road vehicle engine",
        about: "The idle and driving loops of a road vehicle, blended by speed.",
        params: &[
            p(
                "speeds",
                "Speeds",
                Kind::Three,
                "From 0 to 1: idle is loudest between the first two, and gone at the third, where the driving sound takes over",
            ),
            p("idle", "Idle sound", Kind::File, "Loops while standing"),
            p(
                "idleSpeed",
                "Idle pitch",
                Kind::Number,
                "How the idle pitch rises with speed; usually 0.075",
            ),
            p(
                "idleGain0",
                "Idle volume at rest",
                Kind::Number,
                "The volume of the idle sound when standing",
            ),
            p("drive", "Driving sound", Kind::File, "Loops while driving"),
            p(
                "driveSpeed",
                "Driving pitch",
                Kind::Number,
                "How the driving pitch rises with speed; usually 0.4",
            ),
            DIST,
            GAIN_IN,
            PITCH_IN,
        ],
    },
    Helper {
        func: "makeSteamTrain",
        label: "Steam engine",
        about: "The idle loop, running loop and chuffs of a steam engine.",
        params: &[
            p("idle", "Idle sound", Kind::File, "Loops while standing"),
            p("fast", "Fast sound", Kind::File, "Loops while running fast"),
            p(
                "tracksRefDist",
                "Reference distance of the loops",
                Kind::Number,
                "The distance the loudness of the loops is measured at",
            ),
            p(
                "chuffNames",
                "Chuffs",
                Kind::Files,
                "With several files, one is picked at random for each chuff",
            ),
            p(
                "chuffsRefDist",
                "Reference distance of the chuffs",
                Kind::Number,
                "The distance the loudness of the chuffs is measured at",
            ),
            p(
                "chuffsFastFreq",
                "Fast chuff rate",
                Kind::Number,
                "A factor in the volume and pitch of the fast sound",
            ),
            p(
                "refWeight",
                "Reference weight",
                Kind::Number,
                "The weight at which the chuffs have their normal volume",
            ),
        ],
    },
    Helper {
        func: "addTrackCustom",
        label: "Loop with a script",
        about: "Loops with a volume and pitch worked out by a script.",
        params: &[FILE, DIST, GAIN, PITCH, GAIN_IN, PITCH_IN, SCRIPT],
    },
    Helper {
        func: "addEventCustom",
        label: "Event with a script",
        about: "Plays when a script says so, with the volume and pitch it gives.",
        params: &[KEY, FILES, DIST, GAIN, PITCH, GAIN_IN, PITCH_IN, SCRIPT],
    },
];

/// The event keys the game triggers, and when.
pub const EVENTS: &[(&str, &str)] = &[
    ("horn", "Horn (leaving a station)"),
    ("openDoors", "Doors open (after arriving)"),
    ("closeDoors", "Doors close (before leaving)"),
    ("clacks", "Axle on a rail joint (trains)"),
    ("chuffs", "Steam chuff (trains)"),
    ("sonicBoom", "Breaking the sound barrier (aircraft)"),
    ("land", "Touchdown (aircraft)"),
    ("random1", "About every second (buildings)"),
    ("random2", "About every 2 seconds (buildings)"),
    ("random4", "About every 4 seconds (buildings)"),
    ("random8", "About every 8 seconds (buildings)"),
    ("random16", "About every 16 seconds (buildings)"),
    ("random32", "About every 32 seconds (buildings)"),
    ("random64", "About every 64 seconds (buildings)"),
];

/// The inputs the game's own sound sets use, and what they are.
pub const INPUTS: &[(&str, &str, &str)] = &[
    ("vehicle", "speed01", "Speed (0 to 1)"),
    ("vehicle", "power01", "Engine power (0 to 1)"),
    ("industry", "production01", "Industry: production (0 to 1)"),
    ("industry", "boosted01", "Industry: boosted (0 to 1)"),
    (
        "industry",
        "doubleBoosted01",
        "Industry: boosted twice (0 to 1)",
    ),
    ("industry", "idle01", "Industry: idle (0 to 1)"),
    ("station", "crowd01", "Station: passengers (0 to 1)"),
    ("station", "cargo01", "Station: cargo (0 to 1)"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    /// Left out, or `nil`.
    Missing,
    Text(String),
    Number(f64),
    Texts(Vec<String>),
    Numbers(Vec<f64>),
    Curve(Vec<[f64; 2]>),
    Pair(String, String),
    /// Worked out by code (a variable, a sum); kept as it is written.
    Code(String),
}

impl Arg {
    fn read(kind: Kind, n: &Node, src: &str) -> Arg {
        let code = || Arg::Code(src[n.span.start..n.span.end].to_string());
        if n.value == Value::Nil {
            return Arg::Missing;
        }
        // Every entry of a plain list, or nothing if one isn't what's expected.
        fn all<T>(n: &Node, each: impl Fn(&Node) -> Option<T>) -> Option<Vec<T>> {
            let t = n.as_table()?;
            if t.array().count() != t.entries.len() {
                return None;
            }
            t.array().map(each).collect()
        }
        let text = |n: &Node| n.as_str().map(String::from);
        let read = match kind {
            Kind::Event | Kind::File | Kind::Script => text(n).map(Arg::Text),
            Kind::Number => n.as_number().map(Arg::Number),
            Kind::Files => all(n, text).map(Arg::Texts),
            Kind::Three => all(n, Node::as_number)
                .filter(|v| v.len() == 3)
                .map(Arg::Numbers),
            Kind::Curve => all(n, |p| all(p, Node::as_number)?.try_into().ok()).map(Arg::Curve),
            Kind::Input => all(n, text).and_then(|v| match &v[..] {
                [a, b] => Some(Arg::Pair(a.clone(), b.clone())),
                _ => None,
            }),
        };
        read.unwrap_or_else(code)
    }

    fn to_lua(&self) -> String {
        let list = |v: Vec<String>| {
            if v.is_empty() {
                "{ }".to_string()
            } else {
                format!("{{ {} }}", v.join(", "))
            }
        };
        match self {
            Arg::Missing => "nil".into(),
            Arg::Text(s) => quote(s),
            Arg::Number(v) => num(*v),
            Arg::Texts(v) => list(v.iter().map(|s| quote(s)).collect()),
            Arg::Numbers(v) => list(v.iter().map(|v| num(*v)).collect()),
            Arg::Curve(v) => list(
                v.iter()
                    .map(|[x, y]| format!("{{ {}, {} }}", num(*x), num(*y)))
                    .collect(),
            ),
            Arg::Pair(a, b) => list(vec![quote(a), quote(b)]),
            Arg::Code(s) => s.clone(),
        }
    }

    /// Something to start from.
    pub fn default_for(param: &Param) -> Arg {
        match param.kind {
            Kind::Event => Arg::Text("horn".into()),
            Kind::File | Kind::Script => Arg::Text(String::new()),
            Kind::Files => Arg::Texts(Vec::new()),
            Kind::Number => Arg::Number(match param.id {
                "maxGain" | "idleGain0" => 1.0,
                "idleSpeed" => 0.075,
                "driveSpeed" => 0.4,
                "axleRefWeight" => 10.0,
                "chuffsFastFreq" => 10.0,
                "refWeight" => 100.0,
                _ => 25.0,
            }),
            Kind::Curve if param.id == "pitchCurve" => Arg::Curve(vec![[0.0, 1.0], [1.0, 1.0]]),
            Kind::Curve => Arg::Curve(vec![[0.0, 0.0], [1.0, 1.0]]),
            Kind::Input if param.id == "infoPitch" => Arg::Missing,
            Kind::Input => Arg::Pair("vehicle".into(), "speed01".into()),
            Kind::Three => Arg::Numbers(vec![0.0, 0.1, 0.3]),
        }
    }
}

/// One call of a helper.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub helper: &'static Helper,
    /// One for each of the helper's `params`.
    pub args: Vec<Arg>,
    /// Which of the file's calls it is; `None` for one that isn't in the file yet.
    call: Option<usize>,
}

impl Sound {
    pub fn new(helper: &'static Helper) -> Sound {
        Sound {
            helper,
            args: helper.params.iter().map(Arg::default_for).collect(),
            call: None,
        }
    }

    /// The same sound again, as a new one.
    pub fn duplicate(&self) -> Sound {
        Sound {
            call: None,
            ..self.clone()
        }
    }

    pub fn arg(&self, id: &str) -> Option<&Arg> {
        let i = self.helper.params.iter().position(|p| p.id == id)?;
        self.args.get(i)
    }

    /// Every sound file it names.
    pub fn files(&self) -> Vec<&str> {
        self.helper
            .params
            .iter()
            .zip(&self.args)
            .flat_map(|(p, a)| match (p.kind, a) {
                (Kind::File, Arg::Text(s)) => vec![s.as_str()],
                (Kind::Files, Arg::Texts(v)) => v.iter().map(String::as_str).collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// What's still missing before it can work, in plain words.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (p, a) in self.helper.params.iter().zip(&self.args) {
            let empty = match a {
                Arg::Text(s) => s.trim().is_empty(),
                Arg::Texts(v) => v.is_empty() || v.iter().any(|s| s.trim().is_empty()),
                Arg::Curve(v) => v.is_empty(),
                Arg::Pair(a, b) => a.trim().is_empty() || b.trim().is_empty(),
                // The docs only let the pitch input be left out.
                Arg::Missing => p.id != "infoPitch",
                _ => false,
            };
            if empty {
                out.push(match p.kind {
                    Kind::File | Kind::Files => {
                        format!("{}: no sound file chosen", p.label)
                    }
                    _ => format!("{}: empty", p.label),
                });
            }
            if let Arg::Curve(v) = a {
                if v.windows(2).any(|w| w[1][0] < w[0][0]) {
                    out.push(format!("{}: the points aren't in order", p.label));
                }
            }
        }
        out
    }

    /// The value of every argument as Lua, without the ones left out at the end.
    fn texts(&self) -> Vec<String> {
        let n = self
            .args
            .iter()
            .rposition(|a| *a != Arg::Missing)
            .map_or(0, |i| i + 1);
        self.args[..n].iter().map(Arg::to_lua).collect()
    }
}

/// Why a sound set can't be edited as a list of sounds.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    Broken(ParseError),
    /// Readable Lua, but not built with the game's helper script.
    NoHelper,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Broken(e) => write!(f, "{e}"),
            ReadError::NoHelper => write!(
                f,
                "it isn't built with the game's soundsetutil, so it can only be changed in a text editor"
            ),
        }
    }
}

/// What a `.snd.lua` holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SoundSet {
    pub sounds: Vec<Sound>,
    /// Sounds added inside loops, conditions or with helpers the editor doesn't
    /// know. They stay in the file but aren't listed.
    pub hidden: usize,
}

/// The parts of a file that an edit needs.
struct Frame {
    list: lua::CallList,
    /// `soundsetutil.` and `data`, as this file calls them.
    prefix: String,
    data: String,
}

fn frame(src: &str) -> Result<Frame, ReadError> {
    let list = call_list(src).map_err(ReadError::Broken)?;
    let start = list
        .calls
        .iter()
        .find(|c| last_name(&c.func) == "makeSoundSet")
        .ok_or(ReadError::NoHelper)?;
    let prefix = start.func.strip_suffix("makeSoundSet").unwrap_or_default();
    Ok(Frame {
        prefix: prefix.to_string(),
        data: start.assigned.clone().ok_or(ReadError::NoHelper)?,
        list,
    })
}

fn last_name(func: &str) -> &str {
    func.rsplit('.').next().unwrap_or(func)
}

fn helper(func: &str) -> Option<&'static Helper> {
    HELPERS.iter().find(|h| h.func == last_name(func))
}

impl SoundSet {
    pub fn parse(src: &str) -> Result<SoundSet, ReadError> {
        let f = frame(src)?;
        let mut set = SoundSet::default();
        let adds = |func: &str| {
            let n = last_name(func);
            func.starts_with(&f.prefix) && (n.starts_with("add") || n.starts_with("make"))
        };
        for (i, c) in f.list.calls.iter().enumerate() {
            let takes_data =
                matches!(c.args.first(), Some(a) if src[a.span.start..a.span.end] == f.data);
            match helper(&c.func) {
                Some(h) if takes_data && c.args.len() <= h.params.len() + 1 => {
                    let args = h
                        .params
                        .iter()
                        .enumerate()
                        .map(|(i, p)| match c.args.get(i + 1) {
                            Some(n) => Arg::read(p.kind, n, src),
                            None => Arg::Missing,
                        })
                        .collect();
                    set.sounds.push(Sound {
                        helper: h,
                        args,
                        call: Some(i),
                    });
                }
                _ if last_name(&c.func) != "makeSoundSet" && adds(&c.func) => set.hidden += 1,
                _ => {}
            }
        }
        set.hidden += f.list.nested.iter().filter(|n| adds(n)).count();
        Ok(set)
    }

    /// A new file without any sounds.
    pub fn empty_file() -> String {
        format!(
            "local soundsetutil = require {}\n\nfunction data()\n\nlocal data = soundsetutil.makeSoundSet()\n\nreturn data\n\nend\n",
            quote(REQUIRE)
        )
    }

    /// `src` (the file this set was read from) with the changes written in.
    pub fn apply_to(&self, src: &str) -> Result<String, String> {
        let f = frame(src).map_err(|e| e.to_string())?;
        let was = SoundSet::parse(src).map_err(|e| e.to_string())?;
        let mut e = Edits::new();
        for old in &was.sounds {
            let call = &f.list.calls[old.call.expect("read from the file")];
            match self.sounds.iter().find(|s| s.call == old.call) {
                None => e.replace(whole_lines(src, call.span), ""),
                Some(new) if new.args != old.args => {
                    let (texts, had) = (new.texts(), old.texts());
                    // The first argument is `data`.
                    if texts.len() + 1 == call.args.len() {
                        for (i, t) in texts.iter().enumerate() {
                            if new.args[i] != old.args[i] {
                                e.replace(call.args[i + 1].span, t.clone());
                            }
                        }
                    } else {
                        // Arguments were added or taken off at the end.
                        let keep = texts.iter().zip(&had).take_while(|(a, b)| a == b).count();
                        let end = call.args.last().map_or(call.span.end, |a| a.span.end);
                        let from = call.args.get(keep).map_or(end, |a| a.span.end);
                        let rest: String = texts[keep..].iter().map(|t| format!(", {t}")).collect();
                        e.replace(
                            Span {
                                start: from,
                                end: end.max(from),
                            },
                            rest,
                        );
                    }
                }
                Some(_) => {}
            }
        }
        let new: String = self
            .sounds
            .iter()
            .filter(|s| s.call.is_none())
            .map(|s| (s, s.texts().join(", ")))
            .map(|(s, args)| format!("{}{}({}, {args})\n", f.prefix, s.helper.func, f.data))
            .collect();
        if !new.is_empty() {
            let at = f
                .list
                .return_at
                .ok_or("the file has no `return`, so sounds can't be added")?;
            let line = src[..at].rfind('\n').map_or(0, |i| i + 1);
            let indent = &src[line..at];
            let text = if indent.trim().is_empty() {
                let body: String = new.lines().map(|l| format!("{l}\n{indent}")).collect();
                format!("{body}\n{indent}")
            } else {
                format!("\n{new}\n")
            };
            e.replace(Span { start: at, end: at }, text);
        }
        let out = e.apply(src).map_err(|e| e.to_string())?;
        // Read back before it counts.
        let now = SoundSet::parse(&out).map_err(|e| format!("that would break the file: {e}"))?;
        let args = |s: &SoundSet| -> Vec<(&str, Vec<Vec<String>>)> {
            let mut by: BTreeMap<&str, Vec<Vec<String>>> = BTreeMap::new();
            for s in &s.sounds {
                by.entry(s.helper.func).or_default().push(s.texts());
            }
            by.values_mut().for_each(|v| v.sort());
            by.into_iter().collect()
        };
        if args(&now) != args(self) || now.hidden != self.hidden {
            return Err("the file has an unusual layout, so it was left alone".into());
        }
        Ok(out)
    }

    /// Every sound file it names, once each.
    pub fn files(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.sounds.iter().flat_map(Sound::files).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// `span` with the rest of its line, if nothing else is written there.
fn whole_lines(src: &str, span: Span) -> Span {
    let start = src[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let end = src[span.end..]
        .find('\n')
        .map_or(src.len(), |i| span.end + i + 1);
    let alone =
        src[start..span.start].trim().is_empty() && matches!(src[span.end..end].trim(), "" | ";");
    if alone {
        Span { start, end }
    } else {
        span
    }
}

/// The text of the sound set at `from` for a copy somewhere else: every path in it
/// is written out in full, so the copy still finds the sounds and scripts of the
/// original.
pub fn copy_text(src: &str, from: &Resolved) -> Result<String, String> {
    let mut e = Edits::new();
    for s in lua::string_tokens(src).map_err(|e| e.to_string())? {
        let lower = s.text.to_ascii_lowercase();
        let is_path = [".wav", ".lua", ".tl"].iter().any(|x| lower.ends_with(x))
            || lower.contains(".script@");
        if !is_path {
            continue;
        }
        if s.joined {
            return Err(format!(
                "it puts the path \"{}\" together in code, so a copy wouldn't find its sounds",
                s.text
            ));
        }
        let new = rebase_for_copy(&s.text, &from.content_path, &from.scope)
            .map_err(|e| format!("the path \"{}\" can't be read: {e}", s.text))?;
        if new != s.text {
            e.replace_string(s.span, &new);
        }
    }
    e.apply(src).map_err(|e| e.to_string())
}

/// How the model at `model` names the sound set at `set`.
pub fn name_for(model: &Resolved, set: &Resolved) -> String {
    let r = reference_to(model, set);
    r.strip_suffix(".lua").unwrap_or(&r).to_string()
}

/// The `.snd.lua` that a `soundSet.name` written in `model` means.
pub fn set_named(model: &Resolved, name: &str) -> Option<Resolved> {
    let r = ResPath::parse(name).ok()?;
    Some(r.resolve(&model.content_path, &model.scope)).map(|mut r| {
        r.content_path.push_str(".lua");
        r
    })
}

/// Where a sound file named in the set at `set` is.
pub fn file_named(set: &Resolved, name: &str) -> Option<Resolved> {
    Some(
        ResPath::parse(name)
            .ok()?
            .resolve(&set.content_path, &set.scope),
    )
}

/// A file name the game accepts, made from any name: `Class 37 Horn!` becomes
/// `class_37_horn`.
pub fn plain_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// The value of a curve at `x`, as the game works it out: straight lines between
/// the points, and flat beyond the ends.
pub fn sample_curve(points: &[[f64; 2]], x: f64) -> f64 {
    let Some(first) = points.first() else {
        return 1.0;
    };
    if x <= first[0] {
        return first[1];
    }
    for w in points.windows(2) {
        let ([x0, y0], [x1, y1]) = (w[0], w[1]);
        if x <= x1 {
            return if x1 > x0 {
                y0 + (y1 - y0) * (x - x0) / (x1 - x0)
            } else {
                y1
            };
        }
    }
    points[points.len() - 1][1]
}

// ----- Hearing a set without the game -----

/// How long the test drive takes, in seconds.
pub const DRIVE_SECONDS: f64 = 16.0;

/// Speed and engine power (0 to 1) at a moment of the test drive: it stands, speeds
/// up, cruises, brakes and stands again.
pub fn drive_at(t: f64) -> (f64, f64) {
    match t {
        t if t < 2.0 => (0.0, 0.0),
        t if t < 8.0 => ((t - 2.0) / 6.0, 1.0),
        t if t < 10.0 => (1.0, 0.4),
        t if t < 14.0 => (1.0 - (t - 10.0) / 4.0, 0.0),
        _ => (0.0, 0.0),
    }
}

/// How a track's volume and pitch change over the drive, or `None` if only the
/// game knows (brakes, squeal, scripts, the ready-made engines).
fn track_at(s: &Sound) -> Option<impl Fn(f64, f64) -> (f64, f64) + '_> {
    let known = |a: Option<&Arg>| match a {
        Some(Arg::Pair(g, k)) if g == "vehicle" && k == "speed01" => Some(0),
        Some(Arg::Pair(g, k)) if g == "vehicle" && k == "power01" => Some(1),
        _ => None,
    };
    let curve = |id: &str| match s.arg(id) {
        Some(Arg::Curve(c)) => Some(c.as_slice()),
        _ => None,
    };
    let (gain, pitch, gain_in, pitch_in): (Option<&[_]>, Option<&[_]>, _, _) = match s.helper.func {
        "addTrackDefault" => (Some(&[][..]), Some(&[][..]), 0, 0),
        "addSimpleTrackParam01" => (None, Some(&[][..]), known(s.arg("infoGain"))?, 0),
        "addTrackParam01" => {
            let g = known(s.arg("infoGain"))?;
            let p = match s.arg("infoPitch") {
                Some(Arg::Missing) => g,
                a => known(a)?,
            };
            (Some(curve("gainCurve")?), Some(curve("pitchCurve")?), g, p)
        }
        _ => return None,
    };
    Some(move |speed: f64, power: f64| {
        let input = |i| if i == 0 { speed } else { power };
        (
            gain.map_or(input(gain_in), |c| sample_curve(c, input(gain_in))),
            pitch.map_or(1.0, |c| sample_curve(c, input(pitch_in))),
        )
    })
}

/// Whether a test drive would have anything to play.
pub fn can_drive(set: &SoundSet) -> bool {
    set.sounds.iter().any(|s| track_at(s).is_some())
}

/// The set as heard on a short drive, mixed at the speed and power of
/// [`drive_at`], with the doors and the horn. `clip` gives the sound of a file
/// name. Also returns the labels of the sounds that only the game can play.
pub fn drive(set: &SoundSet, clip: impl Fn(&str) -> Option<Clip>) -> (Clip, Vec<&'static str>) {
    let rate = crate::audio::RATE as f64;
    let mut mix = vec![0.0f32; (DRIVE_SECONDS * rate) as usize];
    let mut left_out = Vec::new();
    for s in &set.sounds {
        let files = s.files();
        let Some(file) = files.first() else { continue };
        if let Some(at) = track_at(s) {
            let Some(c) = clip(file).filter(|c| !c.samples.is_empty()) else {
                continue;
            };
            let n = c.samples.len();
            let mut pos = 0.0f64;
            for (i, out) in mix.iter_mut().enumerate() {
                let (speed, power) = drive_at(i as f64 / rate);
                let (gain, pitch) = at(speed, power);
                let k = pos as usize;
                let f = (pos - k as f64) as f32;
                let v = c.samples[k % n] * (1.0 - f) + c.samples[(k + 1) % n] * f;
                *out += v * gain as f32;
                pos = (pos + pitch.max(0.0) * c.rate as f64 / rate) % n as f64;
            }
            continue;
        }
        let when = match (s.helper.func, s.arg("key")) {
            ("addEvent", Some(Arg::Text(k))) => match k.as_str() {
                "closeDoors" => Some(0.2),
                "horn" => Some(1.5),
                "openDoors" => Some(14.3),
                _ => None,
            },
            _ => None,
        };
        match when {
            Some(t) => {
                let Some(c) = clip(file) else { continue };
                let c = c.at_rate(crate::audio::RATE);
                let from = (t * rate) as usize;
                for (out, v) in mix[from..].iter_mut().zip(&c.samples) {
                    *out += v;
                }
            }
            None => left_out.push(s.helper.label),
        }
    }
    left_out.sort_unstable();
    left_out.dedup();
    let peak = mix.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    if peak > 0.95 {
        mix.iter_mut().for_each(|v| *v *= 0.95 / peak);
    }
    (
        Clip {
            rate: crate::audio::RATE,
            samples: mix,
        },
        left_out,
    )
}

/// Every sound set of this mod, the game and the other mods, in that order.
pub fn find_all(ws: &crate::workspace::Workspace) -> Vec<Resolved> {
    let mut out = Vec::new();
    for (scope, root) in ws.roots() {
        // The open mod is listed once, not again under its own id.
        if scope != Scope::Current && ws.is_current(&scope) {
            continue;
        }
        let mut here = crate::archive::packed_files(&root, "");
        here.extend(crate::workspace::ModFolder::files_in(&root));
        here.retain(|f| is_sound_set(f));
        here.sort();
        here.dedup();
        out.extend(here.into_iter().map(|content_path| Resolved {
            scope: scope.clone(),
            content_path,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: &str = r#"-- My engine.
local soundsetutil = require "::/scripts/soundsetutil.lua"

function data()

local data = soundsetutil.makeSoundSet()
local dist = 25.0

-- idle
soundsetutil.addTrackParam01(data, "class37/idle.wav", dist,
		{ { 0.0, 1.0 }, { 0.15, .6 }, { 1.0, 0.0 } },
		{ { 0.0, 0.85 }, { 1.0, 1.1 } }, {"vehicle", "speed01"})
soundsetutil.addTrackBrake(data, "::/vehicle/train/shared/sound/brake.wav", 20.0, 0.5) -- modern
soundsetutil.addEvent(data, "horn", { "class37/horn_1.wav", "class37/horn_2.wav" }, 60.0)

for i = 1, 3 do
	soundsetutil.addTrackDefault(data, "x" .. i .. ".wav", 5.0)
end

return data

end
"#;

    #[test]
    fn reads_the_calls() {
        let s = SoundSet::parse(SET).unwrap();
        assert_eq!(s.sounds.len(), 3);
        assert_eq!(s.hidden, 1);
        let idle = &s.sounds[0];
        assert_eq!(idle.arg("refDist"), Some(&Arg::Code("dist".into())));
        assert_eq!(
            idle.arg("gainCurve"),
            Some(&Arg::Curve(vec![[0.0, 1.0], [0.15, 0.6], [1.0, 0.0]]))
        );
        assert_eq!(idle.arg("infoPitch"), Some(&Arg::Missing));
        assert!(idle.problems().is_empty());
        assert_eq!(
            s.sounds[2].files(),
            ["class37/horn_1.wav", "class37/horn_2.wav"]
        );
        // Nothing changed, nothing rewritten.
        assert_eq!(s.apply_to(SET).unwrap(), SET);
    }

    #[test]
    fn edits_touch_only_what_changed() {
        let mut s = SoundSet::parse(SET).unwrap();
        s.sounds[0].args[2] = Arg::Curve(vec![[0.0, 0.5]]);
        s.sounds[2].args[2] = Arg::Number(80.5);
        let out = s.apply_to(SET).unwrap();
        let want = SET
            .replace(
                "{ { 0.0, 1.0 }, { 0.15, .6 }, { 1.0, 0.0 } }",
                "{ { 0, 0.5 } }",
            )
            .replace("}, 60.0)", "}, 80.5)");
        assert_eq!(out, want);
    }

    #[test]
    fn arguments_at_the_end_come_and_go() {
        let mut s = SoundSet::parse(SET).unwrap();
        s.sounds[0].args[5] = Arg::Pair("vehicle".into(), "power01".into());
        let out = s.apply_to(SET).unwrap();
        assert_eq!(
            out,
            SET.replace(
                r#"{"vehicle", "speed01"})"#,
                r#"{"vehicle", "speed01"}, { "vehicle", "power01" })"#
            )
        );
        let mut s = SoundSet::parse(&out).unwrap();
        s.sounds[0].args[5] = Arg::Missing;
        assert_eq!(s.apply_to(&out).unwrap(), SET);
    }

    #[test]
    fn sounds_are_added_and_removed() {
        let mut s = SoundSet::parse(SET).unwrap();
        s.sounds.remove(2);
        s.sounds.remove(0);
        let mut new = Sound::new(&HELPERS[3]);
        assert_eq!(new.problems().len(), 1);
        new.args[1] = Arg::Texts(vec!["a.wav".into()]);
        s.sounds.push(new);
        let out = s.apply_to(SET).unwrap();
        assert!(!out.contains("horn_1") && !out.contains("idle.wav"));
        assert!(out.contains("-- idle\nsoundsetutil.addTrackBrake"));
        assert!(out.contains("-- modern"));
        assert!(
            out.contains(
                "end\n\nsoundsetutil.addEvent(data, \"horn\", { \"a.wav\" }, 25)\n\nreturn data\n"
            ),
            "{out}"
        );
        assert_eq!(SoundSet::parse(&out).unwrap().sounds.len(), 2);
    }

    #[test]
    fn every_helper_writes_and_reads_back() {
        let mut s = SoundSet::parse(&SoundSet::empty_file()).unwrap();
        assert!(s.sounds.is_empty());
        s.sounds = HELPERS.iter().map(Sound::new).collect();
        let out = s.apply_to(&SoundSet::empty_file()).unwrap();
        let back = SoundSet::parse(&out).unwrap();
        assert_eq!(back.sounds.len(), HELPERS.len());
        for (a, b) in back.sounds.iter().zip(&s.sounds) {
            assert_eq!((a.helper, &a.args), (b.helper, &b.args));
        }
        // A left-out argument before a given one is written as nil.
        assert!(
            out.contains("{ \"vehicle\", \"speed01\" }, nil, \"\")"),
            "{out}"
        );
    }

    #[test]
    fn other_layouts_are_refused() {
        let e = SoundSet::parse("function data() return { tracks = {}, events = {} } end");
        assert_eq!(e, Err(ReadError::NoHelper));
        assert!(matches!(
            SoundSet::parse("function data() local a = {"),
            Err(ReadError::Broken(_))
        ));
        // Another name for the script and the table is fine.
        let src = "local s = require \"::/scripts/soundsetutil.lua\"\nfunction data()\n  local d = s.makeSoundSet()\n  s.addTrackDefault(d, 'a.wav', 3)\n  return d\nend\n";
        let mut set = SoundSet::parse(src).unwrap();
        set.sounds.push(set.sounds[0].duplicate());
        let out = set.apply_to(src).unwrap();
        assert!(
            out.contains("  s.addTrackDefault(d, \"a.wav\", 3)\n  \n  return d"),
            "{out}"
        );
    }

    #[test]
    fn copies_find_the_original_sounds() {
        let base = Resolved {
            scope: Scope::BaseGame,
            content_path: "vehicle/bus/shared/sound/bus.snd.lua".into(),
        };
        let src = "local u = require \"/scripts/soundsetutil.lua\"\nfunction data()\nlocal data = u.makeSoundSet()\nu.addEvent(data, \"horn\", { \"horn.wav\" }, 5.0)\nreturn data\nend\n";
        let out = copy_text(src, &base).unwrap();
        assert_eq!(
            out,
            src.replace("\"/scripts/", "\"::/scripts/")
                .replace("horn.wav", "::/vehicle/bus/shared/sound/horn.wav")
        );
        assert!(copy_text(&src.replace("\"horn.wav\"", "dir .. \"horn.wav\""), &base).is_err());
    }

    #[test]
    fn names_on_models() {
        let at = |scope, p: &str| Resolved {
            scope,
            content_path: p.into(),
        };
        let model = at(Scope::Current, "vehicle/train/c37/c37.mdl");
        let mine = at(Scope::Current, "sound_set/class37.snd.lua");
        let game = at(Scope::BaseGame, "vehicle/train/shared/sound/d.snd.lua");
        assert_eq!(name_for(&model, &mine), "/sound_set/class37.snd");
        assert_eq!(
            name_for(&model, &game),
            "::/vehicle/train/shared/sound/d.snd"
        );
        for s in [mine, game] {
            assert_eq!(set_named(&model, &name_for(&model, &s)), Some(s));
        }
        assert_eq!(plain_name(" Class 37 - Horn!.x"), "class_37_-_horn_x");
    }

    #[test]
    fn curves_and_the_test_drive() {
        let c = [[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]];
        for (x, y) in [(-1.0, 0.0), (0.25, 0.5), (0.5, 1.0), (2.0, 0.0)] {
            assert!((sample_curve(&c, x) - y).abs() < 1e-9);
        }
        let src = SET.replace("for i = 1, 3 do", "if false then");
        let set = SoundSet::parse(&src).unwrap();
        assert!(can_drive(&set));
        let one = Clip {
            rate: crate::audio::RATE,
            samples: vec![0.5; 4800],
        };
        let (out, left) = drive(&set, |f| f.contains("idle").then(|| one.clone()));
        assert_eq!(left, ["Brakes"]);
        let at = |t: f64| out.samples[(t * out.rate as f64) as usize];
        // Idle is full while standing and silent at top speed.
        assert!((at(1.0) - 0.5).abs() < 1e-3 && at(9.0).abs() < 1e-3);
    }
}
