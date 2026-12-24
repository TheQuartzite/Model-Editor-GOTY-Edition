//! What the game shows and simulates for a model: its name, years, price, engine
//! power, speed, weight, capacity and emissions, all in the `.mdl`'s `metadata`.
//!
//! [`load`] reads them as text fields in the units people use (km/h, kW, years);
//! [`plan`] writes back only the fields that were changed. Field meanings and units
//! are from the TPF3 docs (guides "Vehicles" and "Models and assets").
//!
//! Names are usually translation keys, `_("VEHICLE_X_NAME")`. When the mod's
//! `strings.json` has the key, the texts there are what's edited.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json};

use crate::lua::{quote, Node, Table, Value};
use crate::mdl::Mdl;
use crate::mdl_edit::num;
use crate::mdl_tree::{at, child, keys, set_at, Step};
use crate::moddetails::{read_optional, write_like, FileChange};

/// What a field shows when the file says `-1`: the game works the value out.
pub const AUTO: &str = "auto";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// The file's value is what's shown times `scale`. With `auto`, `-1` means
    /// "worked out by the game".
    Number {
        scale: f64,
        auto: bool,
        whole: bool,
    },
    /// A year; 0 or nothing means no limit.
    Year,
    Flag,
    Text,
    Choice(&'static [&'static str]),
    /// Words separated by commas.
    List,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub label: &'static str,
    pub unit: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
    path: Vec<Step>,
    saved: String,
    /// What the field shows; change it, then [`plan`].
    pub edit: String,
    /// The file has this key (even if its list is empty).
    pub in_file: bool,
    /// The file computes this value, so it can't be edited here: its text.
    pub locked: Option<String>,
}

impl Field {
    pub fn is_changed(&self) -> bool {
        self.edit.trim() != self.saved
    }

    pub fn is_on(&self) -> bool {
        self.edit == "true"
    }

    /// Turn a flag on or off. Off is left out of the file unless it was there.
    pub fn set_on(&mut self, on: bool) {
        self.edit = match (on, self.saved.as_str()) {
            (true, _) => "true".into(),
            (false, "true") => "false".into(),
            (false, was) => was.to_string(),
        };
    }

    /// The key as written in the file, e.g. `landVehicle.topSpeed`.
    pub fn key(&self) -> String {
        let mut s = String::new();
        for p in self.path.iter().skip(1) {
            match p {
                Step::Key(k) if s.is_empty() => s.push_str(k),
                Step::Key(k) => {
                    s.push('.');
                    s.push_str(k);
                }
                Step::Index(i) => s.push_str(&format!("[{}]", i + 1)),
            }
        }
        s
    }

    /// The Lua text for what the field shows; `None` when it's empty, which takes
    /// the key out of the file.
    fn to_lua(&self) -> Result<Option<String>, String> {
        let t = self.edit.trim();
        let label = self.label;
        if self.kind == Kind::List {
            let words: Vec<String> = t
                .split([',', ';'])
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(quote)
                .collect();
            return Ok(Some(if words.is_empty() {
                "{ }".into()
            } else {
                format!("{{ {}, }}", words.join(", "))
            }));
        }
        if t.is_empty() {
            return Ok(None);
        }
        let number = || {
            number(t).ok_or_else(|| {
                format!(
                    "{label}: \"{t}\" isn't a number. Write 1250.5, without thousands separators."
                )
            })
        };
        Ok(Some(match self.kind {
            Kind::Number { auto: true, .. } if t.eq_ignore_ascii_case(AUTO) => "-1".into(),
            Kind::Number { scale, whole, .. } => {
                let v = number()?;
                if v < 0.0 {
                    return Err(format!("{label} can't be below 0."));
                }
                if whole && v.fract() != 0.0 {
                    return Err(format!("{label} must be a whole number."));
                }
                num(v * scale)
            }
            Kind::Year => {
                let v = number()?;
                if v < 0.0 || v.fract() != 0.0 {
                    return Err(format!("{label} must be a year such as 1995, or empty."));
                }
                num(v)
            }
            Kind::Flag => t.to_string(),
            Kind::Text | Kind::Choice(_) => quote(t),
            Kind::List => unreachable!("handled above"),
        }))
    }
}

/// A number with a decimal point or comma. `None` for anything else, including
/// `1,250`, which could mean either.
pub fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some((_, decimals)) = s.split_once(',') {
        if decimals.len() == 3 || s.contains('.') {
            return None;
        }
    }
    s.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    pub note: &'static str,
    pub fields: Vec<Field>,
}

/// A text that players read: written in the `.mdl`, or in `strings.json` under a key.
#[derive(Debug, Clone, PartialEq)]
pub struct Words {
    pub label: &'static str,
    path: Vec<Step>,
    /// The key inside `_("...")`, when this mod's `strings.json` has it.
    pub key: Option<String>,
    /// The key's text per language, as in `strings.json`.
    pub langs: Vec<(String, String)>,
    saved_langs: Vec<(String, String)>,
    /// The text or key written in the `.mdl`.
    pub direct: String,
    saved_direct: String,
    /// Write `direct` in the `.mdl` rather than change `strings.json`.
    pub own: bool,
    /// The `.mdl` writes it plain, without `_()`.
    plain: bool,
    pub locked: Option<String>,
}

impl Words {
    pub fn is_changed(&self) -> bool {
        if self.own {
            self.direct != self.saved_direct
        } else {
            self.langs != self.saved_langs
        }
    }

    /// The text is a key with no translation in this mod.
    pub fn is_unknown_key(&self) -> bool {
        self.own && self.direct == self.saved_direct && looks_like_key(&self.direct)
    }

    /// Stop using `strings.json` for this model: start from its English text.
    pub fn write_own(&mut self) {
        let text = self
            .langs
            .iter()
            .find(|(l, _)| l.starts_with("en"))
            .or(self.langs.first())
            .map(|(_, t)| t.clone());
        self.langs = self.saved_langs.clone();
        self.direct = text.unwrap_or_default();
        self.own = true;
    }

    /// Back to the texts in `strings.json`.
    pub fn use_key(&mut self) {
        self.direct = self.saved_direct.clone();
        self.own = false;
    }
}

/// `VEHICLE_BUS_X_NAME`: capitals, digits and underscores, no spaces.
fn looks_like_key(s: &str) -> bool {
    s.contains('_')
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

pub const ENGINE_TYPES: &[&str] = &["HORSE", "STEAM", "DIESEL", "ELECTRIC"];

#[derive(Debug, Clone, PartialEq)]
pub struct Engine {
    /// Its place in the file; `None` for an added engine.
    from: Option<usize>,
    pub kind: Field,
    pub power: Field,
    pub effort: Field,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Engines {
    path: Vec<Step>,
    saved_len: usize,
    pub list: Vec<Engine>,
    pub locked: Option<String>,
}

impl Engines {
    fn reshaped(&self) -> bool {
        self.list.len() != self.saved_len || self.list.iter().any(|e| e.from.is_none())
    }

    pub fn is_changed(&self) -> bool {
        self.reshaped()
            || self
                .list
                .iter()
                .any(|e| e.kind.is_changed() || e.power.is_changed() || e.effort.is_changed())
    }

    pub fn add(&mut self) {
        let mut e = engine(None, &[], None);
        let like = self.list.last();
        e.kind.edit = like.map_or("DIESEL".into(), |l| l.kind.edit.clone());
        self.list.push(e);
    }

    /// Total power in kW, if every engine has a number.
    pub fn total_power(&self) -> Option<f64> {
        self.list.iter().map(|e| number(&e.power.edit)).sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub name: Words,
    pub description: Words,
    pub sections: Vec<Section>,
    /// Road, tram and rail vehicles.
    pub engines: Option<Engines>,
    /// The mod's `strings.json`.
    strings: Option<PathBuf>,
    /// Why `strings.json` couldn't be used, if it's there but broken.
    pub strings_error: Option<String>,
}

impl Details {
    pub fn is_changed(&self) -> bool {
        self.name.is_changed()
            || self.description.is_changed()
            || self.fields().any(Field::is_changed)
            || self.engines.as_ref().is_some_and(Engines::is_changed)
    }

    /// The details as in `mdl`, which has this one's `.mdl` changes already. Keeps
    /// the changed texts that go in `strings.json`.
    pub fn reload(&self, mdl: &Mdl, root: Option<&Path>) -> Details {
        let mut d = load(mdl, root);
        for (new, old) in [
            (&mut d.name, &self.name),
            (&mut d.description, &self.description),
        ] {
            if new.key == old.key && !new.own && !old.own && new.saved_langs == old.saved_langs {
                new.langs = old.langs.clone();
            }
        }
        d
    }

    fn fields(&self) -> impl Iterator<Item = &Field> {
        self.sections.iter().flat_map(|s| &s.fields)
    }

    /// The field written under `key` (see [`Field::key`]).
    pub fn field(&self, key: &str) -> Option<&Field> {
        self.fields().find(|f| f.key() == key)
    }

    pub fn field_mut(&mut self, key: &str) -> Option<&mut Field> {
        self.sections
            .iter_mut()
            .flat_map(|s| &mut s.fields)
            .find(|f| f.key() == key)
    }

    /// Things that are allowed but probably not meant.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let year = |k: &str| {
            self.field(k)
                .and_then(|f| number(&f.edit))
                .filter(|y| *y > 0.0)
        };
        if let (Some(a), Some(b)) = (year("availability.yearFrom"), year("availability.yearTo")) {
            if b < a {
                out.push(format!(
                    "The last year ({b}) is before the first year ({a}), so it can never be bought."
                ));
            }
        }
        if let (Some(e), Some(modes)) = (
            &self.engines,
            self.field("transportVehicle.engineTransportModes")
                .filter(|f| f.in_file || f.is_changed()),
        ) {
            let none = modes.edit.trim().is_empty();
            if !e.list.is_empty() && none {
                out.push("It has an engine, but \"Moves itself on\" is empty, so it can't drive by itself.".into());
            } else if e.list.is_empty() && !none && e.is_changed() {
                out.push(
                    "It has no engine now. Empty \"Moves itself on\" too, as wagons do.".into(),
                );
            }
            let electric = !e.list.is_empty() && e.list.iter().all(|e| e.kind.edit == "ELECTRIC");
            let kind_changed = e.reshaped() || e.list.iter().any(|e| e.kind.is_changed());
            let plain_rail = modes
                .edit
                .split(',')
                .any(|m| matches!(m.trim(), "TRAIN" | "TRAM"));
            if kind_changed && electric && plain_rail {
                out.push("All its engines are electric, but \"Moves itself on\" still allows track without overhead wires.".into());
            }
            if kind_changed
                && !electric
                && !e.list.is_empty()
                && !none
                && !plain_rail
                && modes.edit.contains("ELECTRIC_")
            {
                out.push("Not all its engines are electric, but \"Moves itself on\" only allows track with overhead wires.".into());
            }
        }
        out
    }
}

// ---- Reading ----

/// A number the way a person would write it: 19.444 m/s is 70 km/h, not 69.9984.
fn shown(v: f64) -> String {
    let near = (v * 10.0).round() / 10.0;
    if (v - near).abs() <= 0.003 * v.abs().min(1.0) {
        num(near)
    } else {
        num((v * 1000.0).round() / 1000.0)
    }
}

fn text_of(src: &str, n: &Node) -> String {
    let t = &src[n.span.start..n.span.end];
    let short: String = t.chars().take(60).collect();
    if short.len() < t.len() {
        format!("{short}…")
    } else {
        short
    }
}

/// What the field shows for `n`, or `None` if it isn't a plain value of its kind.
fn show(kind: Kind, n: &Node) -> Option<String> {
    Some(match (kind, &n.value) {
        (_, Value::Nil) => String::new(),
        (Kind::Number { auto: true, .. }, Value::Number(v)) if *v < 0.0 => AUTO.into(),
        (Kind::Number { scale: 1.0, .. }, Value::Number(v)) => num(*v),
        (Kind::Number { scale, .. }, Value::Number(v)) => shown(v / scale),
        (Kind::Year, Value::Number(v)) if *v == 0.0 => String::new(),
        (Kind::Year, Value::Number(v)) => num(*v),
        (Kind::Flag, Value::Bool(b)) => b.to_string(),
        (Kind::Text | Kind::Choice(_), Value::Str(s)) => s.clone(),
        (Kind::List, Value::Table(t)) => {
            let words: Vec<&str> = t.array().map(Node::as_str).collect::<Option<_>>()?;
            if words.len() != t.entries.len() {
                return None;
            }
            words.join(", ")
        }
        _ => return None,
    })
}

struct Reader<'a> {
    src: &'a str,
    root: &'a Node,
}

impl Reader<'_> {
    fn field(
        &self,
        path: Vec<Step>,
        label: &'static str,
        unit: &'static str,
        kind: Kind,
        hint: &'static str,
    ) -> Field {
        let n = at(self.root, &path);
        let text = n.map(|n| show(kind, n));
        let locked = match (n, &text) {
            (Some(n), Some(None)) => Some(text_of(self.src, n)),
            _ => None,
        };
        let saved = text.flatten().unwrap_or_default();
        Field {
            label,
            unit,
            hint,
            kind,
            path,
            edit: saved.clone(),
            saved,
            in_file: n.is_some(),
            locked,
        }
    }

    fn meta(
        &self,
        path: &str,
        label: &'static str,
        unit: &'static str,
        kind: Kind,
        hint: &'static str,
    ) -> Field {
        self.field(keys(&format!("metadata.{path}")), label, unit, kind, hint)
    }

    fn has(&self, path: &str) -> bool {
        at(self.root, &keys(&format!("metadata.{path}"))).is_some()
    }

    fn words(&self, label: &'static str, key: &str, strings: &Map<String, Json>) -> Words {
        let path = keys(&format!("metadata.description.{key}"));
        let n = at(self.root, &path);
        let text = n.and_then(Node::as_text).unwrap_or_default().to_string();
        let plain = n.is_some_and(|n| n.as_str().is_some());
        let langs: Vec<(String, String)> = if plain || text.is_empty() {
            Vec::new()
        } else {
            strings
                .iter()
                .filter_map(|(l, m)| Some((l.clone(), m.get(&text)?.as_str()?.to_string())))
                .collect()
        };
        Words {
            label,
            path,
            key: (!langs.is_empty()).then(|| text.clone()),
            own: langs.is_empty(),
            saved_langs: langs.clone(),
            langs,
            saved_direct: text.clone(),
            direct: text,
            plain,
            locked: n
                .filter(|n| n.as_text().is_none() && n.value != Value::Nil)
                .map(|n| text_of(self.src, n)),
        }
    }
}

fn engine(r: Option<&Reader>, list: &[Step], from: Option<usize>) -> Engine {
    let field = |key: &str, label, unit, kind| {
        let mut path = list.to_vec();
        path.push(Step::Index(from.unwrap_or(0)));
        path.push(Step::Key(key.into()));
        match r {
            Some(r) => r.field(path, label, unit, kind, ""),
            None => Field {
                label,
                unit,
                hint: "",
                kind,
                path,
                saved: String::new(),
                edit: String::new(),
                in_file: false,
                locked: None,
            },
        }
    };
    Engine {
        from,
        kind: field("type", "Engine type", "", Kind::Choice(ENGINE_TYPES)),
        power: field("power", "Power", "kW", PLAIN),
        effort: field("tractiveEffort", "Tractive effort", "kN", PLAIN),
    }
}

const PLAIN: Kind = scaled(1.0);
const WHOLE: Kind = Kind::Number {
    scale: 1.0,
    auto: false,
    whole: true,
};
const PLAIN_AUTO: Kind = Kind::Number {
    scale: 1.0,
    auto: true,
    whole: false,
};
const WHOLE_AUTO: Kind = Kind::Number {
    scale: 1.0,
    auto: true,
    whole: true,
};
const KMH: Kind = scaled(1.0 / 3.6);
const SIZES: &[&str] = &["SMALL", "BIG"];

const fn scaled(scale: f64) -> Kind {
    Kind::Number {
        scale,
        auto: false,
        whole: false,
    }
}

/// Every place under `transportVehicle` with a `capacity`, in the current form
/// (`compartments` > `loadConfigs` > `cargoEntry`) and the older ones.
fn cargo_entries(tv: &Node, base: &[Step]) -> Vec<Vec<Step>> {
    fn visit(n: &Node, path: &mut Vec<Step>, out: &mut Vec<Vec<Step>>) {
        let Some(t) = n.as_table() else { return };
        if t.get("capacity").is_some() {
            out.push(path.clone());
            return;
        }
        let named = t.named().map(|(k, v)| (Step::Key(k.into()), v));
        let listed = t.array().enumerate().map(|(i, v)| (Step::Index(i), v));
        for (step, v) in named.chain(listed) {
            path.push(step);
            visit(v, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    for key in [
        "compartments",
        "compartmentsList",
        "loadConfigs",
        "capacities",
    ] {
        let step = Step::Key(key.into());
        if let Some(n) = child(tv, &step) {
            let mut path = base.to_vec();
            path.push(step);
            visit(n, &mut path, &mut out);
        }
    }
    out
}

fn cargo_title(path: &[Step], many: bool) -> String {
    if !many {
        return "Capacity".into();
    }
    let places: Vec<usize> = path
        .iter()
        .filter_map(|s| match s {
            Step::Index(i) => Some(i + 1),
            Step::Key(_) => None,
        })
        .collect();
    match places.as_slice() {
        [c, l, rest @ ..] => {
            let mut s = format!("Capacity: compartment {c}, load option {l}");
            for r in rest {
                s.push_str(&format!(", cargo {r}"));
            }
            s
        }
        [c] => format!("Capacity: compartment {c}"),
        [] => "Capacity".into(),
    }
}

/// The mod folder `file` is in: the nearest one above it with a `mod.json`.
pub fn mod_root(file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .find(|d| d.join("mod.json").is_file())
        .map(Path::to_path_buf)
}

fn parse_strings(text: &str) -> Result<Map<String, Json>, String> {
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(Json::Object(m)) => Ok(m),
        Ok(_) => Err("strings.json isn't a JSON object `{ ... }`".into()),
        Err(e) => Err(format!("strings.json isn't valid JSON: {e}")),
    }
}

/// Read a model's details. `root` is its mod's folder, for `strings.json`.
pub fn load(mdl: &Mdl, root: Option<&Path>) -> Details {
    let r = Reader {
        src: &mdl.file.src,
        root: &mdl.file.root,
    };
    let path = root.map(|d| d.join("strings.json"));
    let read = path.as_deref().map_or(Ok(None), read_optional);
    let (strings, strings_error) =
        match read.and_then(|t| t.as_deref().map(parse_strings).transpose()) {
            Ok(m) => (m.unwrap_or_default(), None),
            Err(e) => (Map::new(), Some(e)),
        };

    let mut sections = Vec::new();
    let sold = r.has("transportVehicle");
    let vehicle = sold || r.has("car");

    let mut store = vec![
        r.meta(
            "availability.yearFrom",
            "First year",
            "",
            Kind::Year,
            "The first year it can be bought. Empty: from the start.",
        ),
        r.meta(
            "availability.yearTo",
            "Last year",
            "",
            Kind::Year,
            "The last year it can be bought. Empty: never withdrawn.",
        ),
    ];
    if sold {
        store.extend([
            r.meta("transportVehicle.groupFileName", "Group", "", Kind::Text, "The menu model (.mdl) of the Vehicle Store entry it shares with its variants, relative to this file. Empty: an entry of its own. The Store group tab can make a menu model."),
            r.meta("transportVehicle.multipleUnitOnly", "Sold only in multiple units", "", Kind::Flag, "Not sold on its own, only as part of a multiple unit (.mu.lua)."),
            r.meta("transportVehicle.reversible", "Can be part of a push-pull train", "", Kind::Flag, "The train can turn round without swapping the locomotive."),
            r.meta("transportVehicle.filterTags", "Depot tags", "", Kind::List, "A depot sells it only if the vehicle has all of the depot's tags. The game's depots use: default. If the list is empty, no depot sells it."),
        ]);
    }
    sections.push(Section {
        title: if sold {
            "Vehicle Store"
        } else {
            "Availability"
        }
        .into(),
        note: "",
        fields: store,
    });

    if sold || r.has("cost") || r.has("maintenance") {
        sections.push(Section {
            title: "Price and upkeep".into(),
            note: "",
            fields: vec![
                r.meta(
                    "cost.price",
                    "Price",
                    "",
                    WHOLE_AUTO,
                    "Auto: the game works it out from the vehicle's values. Empty: free.",
                ),
                r.meta(
                    "cost.priceScale",
                    "Price multiplier",
                    "×",
                    PLAIN,
                    "Multiplies an automatic price. Empty: 1.",
                ),
                r.meta(
                    "maintenance.runningCosts",
                    "Running costs",
                    "per year",
                    WHOLE_AUTO,
                    "Auto: the game works them out from the vehicle's values.",
                ),
                r.meta(
                    "maintenance.runningCostScale",
                    "Running cost multiplier",
                    "×",
                    PLAIN,
                    "Multiplies automatic running costs. Empty: 1.",
                ),
                // Quarter days: 4 × 365.25 per year.
                r.meta(
                    "maintenance.lifespan",
                    "Lifespan",
                    "years",
                    scaled(1461.0),
                    "Years at normal game speed.",
                ),
            ],
        });
    }

    // Speed, weight and engines sit in landVehicle, or in older files in
    // roadVehicle / railVehicle.
    let rail = !r.has("landVehicle.weightEmpty");
    let land = if r.has("landVehicle") {
        Some("landVehicle")
    } else if let Some(b) = ["railVehicle", "roadVehicle"]
        .into_iter()
        .find(|b| r.has(&format!("{b}.topSpeed")) || r.has(&format!("{b}.engines")))
    {
        Some(b)
    } else {
        let carrier = at(r.root, &keys("metadata.transportVehicle.carrier")).and_then(Node::as_str);
        matches!(carrier, Some("ROAD" | "TRAM" | "RAIL")).then_some("landVehicle")
    };
    let mut engines = None;
    if let Some(b) = land {
        let weight = if rail && r.has(&format!("{b}.weight")) {
            // Older files give tonnes under another name.
            r.meta(
                &format!("{b}.weight"),
                "Empty weight",
                "kg",
                scaled(0.001),
                "",
            )
        } else {
            r.meta(&format!("{b}.weightEmpty"), "Empty weight", "kg", PLAIN, "")
        };
        sections.push(Section {
            title: "Speed and weight".into(),
            note: "",
            fields: vec![
                r.meta(&format!("{b}.topSpeed"), "Top speed", "km/h", KMH, ""),
                weight,
                r.meta(&format!("{b}.weightMaxPayload"), "Payload weight", "kg", PLAIN, "Extra weight when fully loaded."),
                r.meta(&format!("{b}.brakeDeceleration"), "Braking", "m/s²", PLAIN, "How hard it brakes. The game's trains and trams use 2.5; its road vehicles leave it empty."),
                r.meta(&format!("{b}.friction"), "Friction", "", PLAIN, "Rolling friction. The game's trains and trams use 0.02; its road vehicles leave it empty."),
            ],
        });
        let list = keys(&format!("metadata.{b}.engines"));
        let node = at(r.root, &list);
        let n = node
            .and_then(Node::as_table)
            .map_or(0, |t| t.array().count());
        let readable = node.is_none_or(|n| {
            n.value == Value::Nil
                || n.as_table()
                    .is_some_and(|t| t.array().all(|e| e.as_table().is_some()))
        });
        engines = Some(Engines {
            list: (0..if readable { n } else { 0 })
                .map(|i| engine(Some(&r), &list, Some(i)))
                .collect(),
            saved_len: n,
            locked: node.filter(|_| !readable).map(|n| text_of(r.src, n)),
            path: list,
        });
    }
    if r.has("waterVehicle") {
        sections.push(Section {
            title: "Ship".into(),
            note: "",
            fields: vec![
                r.meta("waterVehicle.availPower", "Power", "kW", scaled(1000.0), ""),
                r.meta("waterVehicle.topSpeed", "Top speed", "km/h", KMH, ""),
                r.meta("waterVehicle.weightEmpty", "Empty weight", "kg", PLAIN, ""),
                r.meta("waterVehicle.weightMaxPayload", "Payload weight", "kg", PLAIN, "Extra weight when fully loaded."),
                r.meta("waterVehicle.area", "Underwater area", "m²", PLAIN, "Largest cross section of the hull under water. More area, more drag."),
                r.meta("waterVehicle.maxRpm", "Propeller speed", "rpm", PLAIN, "Top speed of the propeller or paddle wheel, for the animation."),
                r.meta("waterVehicle.type", "Size", "", Kind::Choice(SIZES), "SMALL can use small piers; BIG needs the large harbour. Only used when \"Runs on\" is empty."),
            ],
        });
    }
    if r.has("airVehicle") {
        sections.push(Section {
            title: "Aircraft".into(),
            note: "",
            fields: vec![
                r.meta("airVehicle.maxThrust", "Thrust", "kN", scaled(1000.0), "Highest thrust of all engines together."),
                r.meta("airVehicle.idleThrust", "Idle thrust", "kN", scaled(1000.0), ""),
                r.meta("airVehicle.timeToFullThrust", "Time to full thrust", "s", PLAIN, ""),
                r.meta("airVehicle.topSpeed", "Top speed", "km/h", KMH, ""),
                r.meta("airVehicle.weightEmpty", "Empty weight", "kg", PLAIN, ""),
                r.meta("airVehicle.weightMaxPayload", "Payload weight", "kg", PLAIN, "Extra weight when fully loaded."),
                r.meta("airVehicle.wingArea", "Wing area", "m²", PLAIN, "More area, more lift."),
                r.meta("airVehicle.hasFlaps", "Has flaps", "", Kind::Flag, ""),
                r.meta("airVehicle.type", "Size", "", Kind::Choice(SIZES), "SMALL can use small airfields; BIG needs an airport. Only used when \"Runs on\" is empty."),
            ],
        });
    }

    if let Some(tv) = at(r.root, &keys("metadata.transportVehicle")) {
        let entries = cargo_entries(tv, &keys("metadata.transportVehicle"));
        let many = entries.len() > 1;
        for path in &entries {
            let sub = |k: &str| [path.clone(), keys(k)].concat();
            let mut fields = vec![r.field(
                sub("capacity"),
                "Capacity",
                "",
                WHOLE,
                "Passengers or units of cargo. Seats shown on the model don't change with it.",
            )];
            if at(r.root, &sub("type")).is_some() {
                fields.push(r.field(
                    sub("type"),
                    "Cargo",
                    "",
                    Kind::Text,
                    "The one cargo type it carries (older form).",
                ));
            } else {
                fields.extend([
                    r.field(sub("cargoTypeSet.cargoClassesIncluded"), "Cargo classes", "", Kind::List, "Whole groups of cargo: PASSENGERS, UNIVERSAL (every normal cargo), GOODS, FLATBED, BULK, LIQUID."),
                    r.field(sub("cargoTypeSet.cargoTypesIncluded"), "Also carries", "", Kind::List, "Single cargo types, by file name without .lua, for example iron_ore.cargo."),
                    r.field(sub("cargoTypeSet.cargoClassesExcluded"), "Except classes", "", Kind::List, "Groups of cargo it can't carry."),
                    r.field(sub("cargoTypeSet.cargoTypesExcluded"), "Except types", "", Kind::List, "Single cargo types it can't carry, for example iron_ore.cargo."),
                ]);
            }
            sections.push(Section {
                title: cargo_title(path, many),
                note: "",
                fields,
            });
        }
        sections.push(Section {
            title: "Loading and comfort".into(),
            note: if entries.is_empty() { "This model has no compartments, so there is no capacity to edit." } else { "" },
            fields: vec![
                r.meta("transportVehicle.loadSpeed", "Loading speed", "", PLAIN_AUTO, "For passengers, about one per person who can use the doors at the same time. Auto: the game estimates it."),
                r.meta("transportVehicle.comfortFactor", "Comfort", "0 to 1", PLAIN_AUTO, "How slowly passengers lose patience on board. 0.5 is average. Auto: a fixed value per kind of vehicle."),
                r.meta("transportVehicle.arrivalDelay", "Wait before loading", "s", scaled(1000.0), "Time between stopping and loading, for the doors to open."),
                r.meta("transportVehicle.departureDelay", "Wait before leaving", "s", scaled(1000.0), "Time between loading and leaving, for the doors to close."),
            ],
        });
        sections.push(Section {
            title: "Track and road types".into(),
            note: "",
            fields: vec![
                r.meta("transportVehicle.transportModes", "Runs on", "", Kind::List, "BUS, TRUCK, TRAM, ELECTRIC_TRAM, TRAM_TRACK, ELECTRIC_TRAM_TRACK, TRAIN, ELECTRIC_TRAIN, SMALL_SHIP, SHIP, SMALL_AIRCRAFT, AIRCRAFT, HELICOPTER"),
                r.meta("transportVehicle.engineTransportModes", "Moves itself on", "", Kind::List, "The same names. An electric locomotive runs on TRAIN and ELECTRIC_TRAIN but moves itself only on ELECTRIC_TRAIN. Wagons leave this empty."),
            ],
        });
    }
    if vehicle || r.has("emissions") {
        sections.push(Section {
            title: "Emissions".into(),
            note: "",
            fields: vec![
                r.meta(
                    "emissions.noise.score",
                    "Noise",
                    "0 to 100",
                    PLAIN_AUTO,
                    "Compared with vehicles of the same kind. Auto: the game estimates it.",
                ),
                r.meta(
                    "emissions.pollution.score",
                    "Pollution",
                    "0 to 100",
                    PLAIN_AUTO,
                    "Compared with vehicles of the same kind. Auto: the game estimates it.",
                ),
            ],
        });
    }

    Details {
        name: r.words("Name", "name", &strings),
        description: r.words("Description", "description", &strings),
        sections,
        engines,
        strings: path,
        strings_error,
    }
}

/// Other `.mdl` and `.lua` files of the mod that use the translation key `key`.
pub fn other_users(root: &Path, file: &Path, key: &str) -> Vec<PathBuf> {
    fn visit(dir: &Path, f: &mut impl FnMut(PathBuf)) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => visit(&e.path(), f),
                Ok(t) if t.is_file() => f(e.path()),
                _ => {}
            }
        }
    }
    let quoted = [format!("\"{key}\""), format!("'{key}'")];
    let mut out = Vec::new();
    visit(&root.join("content"), &mut |p| {
        let named = p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mdl") || e.eq_ignore_ascii_case("lua"));
        if named && p != file {
            if let Ok(t) = std::fs::read_to_string(&p) {
                if quoted.iter().any(|q| t.contains(q)) {
                    out.push(p);
                }
            }
        }
    });
    out.sort();
    out
}

// ---- Writing ----

/// The `engines` list with engines added or removed. Kept ones keep their text.
fn engines_lua(src: &str, e: &Engines) -> Result<String, String> {
    let mdl = Mdl::parse(src).map_err(|e| e.to_string())?;
    let old: Vec<&Node> = at(&mdl.file.root, &e.path)
        .and_then(Node::as_table)
        .map(|t: &Table| t.array().collect())
        .unwrap_or_default();
    let mut out = String::from("{");
    for en in &e.list {
        let text = match en.from {
            Some(i) => {
                let n = old
                    .get(i)
                    .ok_or("the engines changed on disk; open the model again")?;
                src[n.span.start..n.span.end].to_string()
            }
            None => {
                let part = |f: &Field| -> Result<String, String> {
                    f.to_lua()?.ok_or(format!(
                        "Fill in the new engine's {}.",
                        f.label.to_lowercase()
                    ))
                };
                format!(
                    "{{ power = {}, tractiveEffort = {}, type = {}, }}",
                    part(&en.power)?,
                    part(&en.effort)?,
                    part(&en.kind)?
                )
            }
        };
        out.push_str(&format!(" {text},"));
    }
    out.push_str(" }");
    Ok(out)
}

/// The files to write so `file` (as it is in `mdl`) gets the changed details.
pub fn plan(file: &Path, mdl: &Mdl, d: &Details) -> Result<Vec<FileChange>, String> {
    let before = mdl.file.src.clone();
    let mut text = before.clone();

    if let Some(e) = &d.engines {
        // Values first, while the places still match the file.
        for f in e
            .list
            .iter()
            .filter(|e| e.from.is_some())
            .flat_map(|e| [&e.kind, &e.power, &e.effort])
            .filter(|f| f.is_changed())
        {
            text = set_at(&text, &f.path, f.to_lua()?.as_deref())?;
        }
        if e.reshaped() {
            let v = engines_lua(&text, e)?;
            text = set_at(&text, &e.path, Some(&v))?;
        }
    }
    for f in d.fields().filter(|f| f.is_changed()) {
        text = set_at(&text, &f.path, f.to_lua()?.as_deref()).map_err(|e| {
            if e.starts_with(f.label) {
                e
            } else {
                format!("{}: {e}", f.label)
            }
        })?;
    }

    let mut out = Vec::new();
    let mut strings: Vec<(&str, &str, &str)> = Vec::new();
    for w in [&d.name, &d.description] {
        if !w.is_changed() {
            continue;
        }
        if w.own {
            let t = w.direct.trim();
            if t.is_empty() && w.label == "Name" {
                return Err("The name can't be empty.".into());
            }
            // An empty text isn't wrapped: translating "" gives odd results.
            let v = if w.plain || t.is_empty() {
                quote(t)
            } else {
                format!("_({})", quote(t))
            };
            text = set_at(&text, &w.path, Some(&v)).map_err(|e| format!("{}: {e}", w.label))?;
        } else {
            let key = w.key.as_deref().unwrap_or_default();
            for ((lang, new), (_, old)) in w.langs.iter().zip(&w.saved_langs) {
                if new != old {
                    if new.trim().is_empty() && w.label == "Name" {
                        return Err(format!("The name ({lang}) can't be empty."));
                    }
                    strings.push((lang, key, new));
                }
            }
        }
    }
    if text != before {
        out.push(FileChange {
            path: file.to_path_buf(),
            before: Some(before),
            after: text,
        });
    }
    if let (false, Some(path)) = (strings.is_empty(), &d.strings) {
        let before = read_optional(path)?;
        let mut all = parse_strings(before.as_deref().unwrap_or("{}"))?;
        for (lang, key, new) in strings {
            let table = all
                .get_mut(lang)
                .and_then(Json::as_object_mut)
                .ok_or_else(|| {
                    format!("'{lang}' is no longer in strings.json; open the model again")
                })?;
            table.insert(key.into(), Json::String(new.into()));
        }
        out.push(FileChange {
            after: write_like(before.as_deref(), &all),
            path: path.clone(),
            before,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCO: &str = r#"function data()
return {
	version = 2,
	metadata = {
		availability = { yearFrom = 1995, yearTo = 0 }, -- years
		cost = { price = -1, },
		description = { name = _("LOCO_NAME"), description = _("Plain English"), },
		landVehicle = {
			engines = {
				{ power = 3000, tractiveEffort = 300, type = "ELECTRIC", extra = 1, }, -- front
				{ power = 500, tractiveEffort = 100, type = "DIESEL", },
			},
			topSpeed = 19.444, -- m/s, slow
			weightEmpty = 80000,
		},
		transformatorConfig = { pantographMin = 0.1, pantographMax = 0.9, },
		transportVehicle = {
			carrier = "RAIL",
			compartments = { { loadConfigs = {
				{ cargoEntry = { capacity = 80, cargoTypeSet = { cargoClassesIncluded = { "PASSENGERS", }, }, seats = { }, }, toHide = { }, },
				{ cargoEntry = { capacity = 20 * 2, }, },
			}, }, },
			engineTransportModes = { "ELECTRIC_TRAIN", },
			filterTags = { "default", },
			loadSpeed = 5 -- the last one, without a comma
		},
	},
}
end
"#;

    fn mdl(s: &str) -> Mdl {
        Mdl::parse(s).unwrap()
    }

    fn set(d: &mut Details, key: &str, v: &str) {
        d.field_mut(key).unwrap_or_else(|| panic!("no {key}")).edit = v.into();
    }

    fn saved(m: &Mdl, d: &Details) -> String {
        let c = plan(Path::new("a.mdl"), m, d).unwrap();
        assert_eq!(c.len(), 1);
        Mdl::parse(c[0].after.as_str()).unwrap();
        c[0].after.clone()
    }

    #[test]
    fn reads_in_everyday_units() {
        let d = load(&mdl(LOCO), None);
        let v = |k: &str| d.field(k).unwrap().edit.clone();
        assert_eq!(v("landVehicle.topSpeed"), "70");
        assert_eq!(v("availability.yearFrom"), "1995");
        assert_eq!(v("availability.yearTo"), "");
        assert_eq!(v("cost.price"), AUTO);
        assert_eq!(v("transportVehicle.filterTags"), "default");
        let e = d.engines.as_ref().unwrap();
        assert_eq!(e.total_power(), Some(3500.0));
        let cap: Vec<_> = d.fields().filter(|f| f.label == "Capacity").collect();
        assert_eq!(cap[0].edit, "80");
        assert_eq!(cap[1].locked.as_deref(), Some("20 * 2"));
        assert!(d.name.is_unknown_key());
        assert!(!d.description.is_unknown_key());
        assert!(!d.is_changed());
        assert!(plan(Path::new("a.mdl"), &mdl(LOCO), &d).unwrap().is_empty());
    }

    #[test]
    fn writes_only_what_changed() {
        let m = mdl(LOCO);
        let mut d = load(&m, None);
        set(&mut d, "availability.yearTo", "2030");
        set(&mut d, "landVehicle.topSpeed", "144");
        set(&mut d, "cost.price", "2500000");
        d.sections
            .iter_mut()
            .flat_map(|s| &mut s.fields)
            .find(|f| f.label == "Capacity")
            .unwrap()
            .edit = "96".into();
        d.engines.as_mut().unwrap().list[0].power.edit = "6000,5".into();
        d.name.direct = "Class 99 \"MSR\"".into();
        let want = LOCO
            .replace("yearTo = 0", "yearTo = 2030")
            .replace("19.444", "40")
            .replace("price = -1", "price = 2500000")
            .replace("capacity = 80", "capacity = 96")
            .replace("power = 3000", "power = 6000.5")
            .replace("_(\"LOCO_NAME\")", "_(\"Class 99 \\\"MSR\\\"\")");
        assert_eq!(saved(&m, &d), want);
    }

    #[test]
    fn adds_and_removes_values_around_comments() {
        let m = mdl(LOCO);
        let mut d = load(&m, None);
        // New blocks, and a table that ends in a comment.
        set(&mut d, "emissions.noise.score", "15");
        set(&mut d, "emissions.pollution.score", AUTO);
        set(&mut d, "transportVehicle.arrivalDelay", "1.5");
        set(&mut d, "transportVehicle.groupFileName", "menu.mdl");
        set(&mut d, "landVehicle.weightEmpty", "");
        set(&mut d, "landVehicle.topSpeed", "");
        set(&mut d, "transportVehicle.filterTags", "");
        let out = saved(&m, &d);
        let d2 = load(&mdl(&out), None);
        let v = |k: &str| d2.field(k).unwrap().edit.clone();
        assert_eq!(v("emissions.noise.score"), "15");
        assert_eq!(v("emissions.pollution.score"), AUTO);
        assert_eq!(v("transportVehicle.arrivalDelay"), "1.5");
        assert!(out.contains("arrivalDelay = 1500"));
        assert_eq!(v("transportVehicle.groupFileName"), "menu.mdl");
        assert_eq!(v("transportVehicle.loadSpeed"), "5");
        assert!(out.contains("-- the last one, without a comma\n"));
        assert!(!out.contains("weightEmpty") && !out.contains("topSpeed"));
        assert!(out.contains("filterTags = { }"));
        assert!(out.contains("pantographMin = 0.1, pantographMax = 0.9"));
    }

    #[test]
    fn adds_and_removes_engines() {
        let m = mdl(LOCO);
        let mut d = load(&m, None);
        let e = d.engines.as_mut().unwrap();
        e.list.remove(1);
        e.add();
        assert!(plan(Path::new("a.mdl"), &m, &d)
            .unwrap_err()
            .contains("power"));
        let e = d.engines.as_mut().unwrap();
        e.list[0].power.edit = "4000".into();
        e.list[1].power.edit = "700".into();
        e.list[1].effort.edit = "50".into();
        let out = saved(&m, &d);
        assert!(out.contains("engines = { { power = 4000, tractiveEffort = 300, type = \"ELECTRIC\", extra = 1, }, { power = 700, tractiveEffort = 50, type = \"ELECTRIC\", }, }"), "{out}");
        assert!(d.warnings().is_empty());
        d.engines.as_mut().unwrap().list[1].kind.edit = "DIESEL".into();
        assert_eq!(d.warnings().len(), 1);
    }

    #[test]
    fn refuses_nonsense() {
        let m = mdl(LOCO);
        for (key, v) in [
            ("landVehicle.topSpeed", "fast"),
            ("landVehicle.weightEmpty", "80,000"),
            ("landVehicle.weightEmpty", "-5"),
            ("availability.yearFrom", "1995.5"),
            ("cost.price", "10.5"),
        ] {
            let mut d = load(&m, None);
            set(&mut d, key, v);
            assert!(plan(Path::new("a.mdl"), &m, &d).is_err(), "{key} = {v}");
        }
        let mut d = load(&m, None);
        d.name.direct = " ".into();
        assert!(plan(Path::new("a.mdl"), &m, &d).is_err());
        set(&mut d, "availability.yearTo", "1990");
        assert_eq!(d.warnings().len(), 1);
    }

    #[test]
    fn older_layouts() {
        let m = mdl(r#"function data() return { metadata = {
			railVehicle = { engines = { { type = "STEAM", power = 100, tractiveEffort = 20 } }, topSpeed = 10, weight = 14.5 },
			transportVehicle = { carrier = "RAIL", capacities = { { type = "PASSENGERS", capacity = 24 } } },
		} } end"#);
        let mut d = load(&m, None);
        assert_eq!(d.field("railVehicle.weight").unwrap().edit, "14500");
        assert_eq!(d.engines.as_ref().unwrap().list.len(), 1);
        set(&mut d, "railVehicle.weight", "15000");
        set(&mut d, "transportVehicle.capacities[1].capacity", "30");
        let out = saved(&m, &d);
        assert!(out.contains("weight = 15 ") && out.contains("capacity = 30"));
    }

    #[test]
    fn flags_and_ships() {
        let m = mdl(r#"function data() return { metadata = {
			transportVehicle = { carrier = "WATER", reversible = true },
			waterVehicle = { availPower = 600000, topSpeed = 10.5556 },
		} } end"#);
        let mut d = load(&m, None);
        assert!(d.engines.is_none());
        assert_eq!(d.field("waterVehicle.availPower").unwrap().edit, "600");
        assert_eq!(d.field("waterVehicle.topSpeed").unwrap().edit, "38");
        let f = d.field_mut("transportVehicle.multipleUnitOnly").unwrap();
        f.set_on(true);
        f.set_on(false);
        assert!(!f.is_changed());
        d.field_mut("transportVehicle.reversible")
            .unwrap()
            .set_on(false);
        assert!(saved(&m, &d).contains("reversible = false"));
    }

    #[test]
    fn names_in_strings_json() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("content/vehicle/a.mdl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(root.join("mod.json"), "{}").unwrap();
        std::fs::write(&file, LOCO).unwrap();
        std::fs::write(root.join("content/vehicle/b.mdl"), LOCO).unwrap();
        let strings = "{\n\t\"en\": {\n\t\t\"LOCO_NAME\": \"Class 99\",\n\t\t\"OTHER\": \"x\"\n\t},\n\t\"de\": {\n\t\t\"LOCO_NAME\": \"Baureihe 99\"\n\t}\n}\n";
        std::fs::write(root.join("strings.json"), strings).unwrap();
        assert_eq!(mod_root(&file).as_deref(), Some(root));
        assert_eq!(other_users(root, &file, "LOCO_NAME").len(), 1);

        let m = mdl(LOCO);
        let mut d = load(&m, Some(root));
        assert_eq!(d.name.langs[1].1, "Baureihe 99");
        d.name.langs[0].1 = "Class 99 MSR".into();
        let c = plan(&file, &m, &d).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].path, root.join("strings.json"));
        assert_eq!(
            c[0].after,
            strings.replace("\"Class 99\"", "\"Class 99 MSR\"")
        );

        // A name of its own leaves strings.json alone.
        d.name.write_own();
        assert_eq!(d.name.direct, "Class 99 MSR");
        let c = plan(&file, &m, &d).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(
            c[0].after,
            LOCO.replace("_(\"LOCO_NAME\")", "_(\"Class 99 MSR\")")
        );
        d.name.use_key();
        assert!(!d.is_changed());
    }
}
