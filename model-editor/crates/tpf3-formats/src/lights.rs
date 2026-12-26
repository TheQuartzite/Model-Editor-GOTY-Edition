//! The lights of a model: adding one on its own, changing the ones it has, and lighting
//! the inside.
//!
//! What the game knows as a light is up to three things, which [`Light`] holds together:
//!
//! - a **face**: a mesh with an `EMISSIVE` material, which glows but lights nothing;
//! - a **beam**: an entry of `metadata.lightSourceList`, which lights what it reaches but
//!   can't be seen itself. It sits on a node (`meshId`) and goes out when that is hidden;
//! - **when** it's lit: a pair of `…_on` / `…_off` animations on the node.
//!
//! The inside of a vehicle is lit by beams with `mask = 32`, which shine only on
//! materials whose `lightMask` has that bit. [`surfaces`] lists those materials.

mod face;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use face::{rows, Shell};

use crate::decal::art::to_dds;
use crate::fileops::Done;
use crate::lua::{quote, Edits, Table, Value};
use crate::material::{self, Catalog};
use crate::mdl::{mat_mul, Mdl, NodeInfo, IDENTITY};
use crate::mdl_edit::{
    lod_node_tables, num, remove_entry, remove_field, set_bounding_box, set_field, world_of,
};
use crate::msh::{self, RawMesh};
use crate::mtl::Mtl;
use crate::panto::by_direction;
use crate::parts::{
    self, apply, checked, insert_children, insert_lights, leaf, loose_pieces, mat_lua, twin,
    RemoveOptions, SourceModel, Target,
};
use crate::path::{ResPath, Resolved, Scope};
use crate::scene::{find_ref, invert, LightKind, LightShape, LightSource};
use crate::texture::Rgba;
use crate::workspace::Workspace;
use crate::write::{CommitOptions, WritePlan};

/// Which way something points, in degrees. 0 and 0 is towards the vehicle's front (+X);
/// `turn` goes to the left from there and `tilt` upwards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Aim {
    pub turn: f64,
    pub tilt: f64,
}

impl Aim {
    pub const FRONT: Aim = Aim {
        turn: 0.0,
        tilt: 0.0,
    };

    pub fn of(d: [f64; 3]) -> Aim {
        let round = |v: f64| (v.to_degrees() * 10.0).round() / 10.0 + 0.0;
        let flat = d[0].hypot(d[1]);
        Aim {
            turn: if flat < 1e-6 {
                0.0
            } else {
                round(d[1].atan2(d[0]))
            },
            tilt: round(d[2].atan2(flat)),
        }
    }

    pub fn way(self) -> [f64; 3] {
        let ((st, ct), (sp, cp)) = (
            self.turn.to_radians().sin_cos(),
            self.tilt.to_radians().sin_cos(),
        );
        [ct * cp, st * cp, sp]
    }

    /// Mirrored to the other side of the vehicle, or its other end.
    fn across(self, end: bool, side: bool) -> Aim {
        let mut t = self.turn;
        if side {
            t = -t;
        }
        if end {
            t = 180.0 - t;
        }
        Aim {
            turn: (t + 180.0).rem_euclid(360.0) - 180.0,
            tilt: self.tilt,
        }
    }
}

/// A space at `at` whose +X is the way `aim` points and whose +Y is level.
pub fn frame(at: [f64; 3], aim: Aim) -> [f64; 16] {
    let x = aim.way();
    let (s, c) = aim.turn.to_radians().sin_cos();
    let y = [-s, c, 0.0];
    let z = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    [
        x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, at[0], at[1], at[2],
        1.0,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// The picture the model has already.
    Own,
    /// A bulb in a faceted reflector.
    Halogen,
    /// A grid of small points.
    Led,
    /// Evenly lit, like a tube behind a cover.
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Round,
    Square,
}

/// The part of a lamp that can be seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub style: Style,
    pub shape: Shape,
    /// Width and height in metres. A round one uses the width.
    pub size: [f64; 2],
    /// How many LEDs there are across it.
    pub leds: u32,
    /// `emissiveScale`: how brightly it glows.
    pub glow: f64,
    /// A lens and housing round it, which can be seen when it's off.
    pub housing: bool,
}

impl Face {
    pub fn across(&self) -> [f64; 2] {
        match self.shape {
            Shape::Round => [self.size[0]; 2],
            Shape::Square => self.size,
        }
    }
}

/// Shape of what a beam lights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeamKind {
    /// `SPOT`: a cone.
    Cone,
    /// `POINT`: all round.
    Ball,
    /// `CYLINDRICAL`: out from a line, for the length of a saloon.
    Tube,
    /// Another type the model has; it stays as it is.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beam {
    pub kind: BeamKind,
    pub strength: f64,
    /// How far it reaches, in metres.
    pub reach: f64,
    /// Half the width of a cone, in degrees: full strength inside the first, nothing
    /// outside the second.
    pub cone: [f64; 2],
    /// Length of a tube, in metres.
    pub length: f64,
    /// It lights only materials for the inside.
    pub inside: bool,
    pub aim: Aim,
    /// Where it starts, from the light's place, along the vehicle's own axes.
    pub from: [f64; 3],
}

/// When a light is on, apart from the time of day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Always,
    /// At the end of the train that leads.
    Leading,
    /// At the end that trails.
    Trailing,
    /// While the vehicle runs forwards or backwards, wherever it is in the train.
    Forward,
    Backward,
    Braking,
    BlinkLeft,
    BlinkRight,
    /// Another pair of events the model has, without `_on` and `_off`.
    Other(String),
}

impl When {
    pub const TRAIN: [When; 5] = [
        When::Always,
        When::Leading,
        When::Trailing,
        When::Forward,
        When::Backward,
    ];
    pub const ROAD: [When; 4] = [
        When::Always,
        When::Braking,
        When::BlinkLeft,
        When::BlinkRight,
    ];

    pub fn label(&self) -> &str {
        match self {
            When::Always => "Always",
            When::Leading => "At the leading end",
            When::Trailing => "At the last end",
            When::Forward => "Running forwards",
            When::Backward => "Running backwards",
            When::Braking => "Braking",
            When::BlinkLeft => "Left indicator",
            When::BlinkRight => "Right indicator",
            When::Other(e) => e,
        }
    }

    /// The pair of events, without `_on` and `_off`, for a light at the end of the
    /// vehicle that `ahead` says: its front or its back.
    ///
    /// The game names them by the direction of travel: `front_` is the end that leads.
    pub fn event(&self, ahead: bool) -> Option<&str> {
        Some(match (self, ahead) {
            (When::Always, _) => return None,
            (When::Leading, true) => "front_forward_parts",
            (When::Leading, false) => "front_backward_parts",
            (When::Trailing, true) => "back_backward_parts",
            (When::Trailing, false) => "back_forward_parts",
            (When::Forward, _) => "forward_parts",
            (When::Backward, _) => "backward_parts",
            (When::Braking, _) => "brake_lights",
            (When::BlinkLeft, _) => "blink_lights_left",
            (When::BlinkRight, _) => "blink_lights_right",
            (When::Other(e), _) => e,
        })
    }

    fn read(events: &[String], ahead: bool) -> When {
        let base = events
            .iter()
            .filter_map(|e| e.strip_suffix("_on"))
            .find(|e| is_switch(&format!("{e}_on")));
        let Some(base) = base else {
            return When::Always;
        };
        When::TRAIN
            .iter()
            .chain(&When::ROAD)
            .find(|w| w.event(ahead) == Some(base))
            .cloned()
            .unwrap_or_else(|| When::Other(base.to_string()))
    }

    fn across(&self, end: bool, side: bool) -> When {
        match self {
            When::BlinkLeft if side => When::BlinkRight,
            When::BlinkRight if side => When::BlinkLeft,
            When::Forward if end => When::Backward,
            When::Backward if end => When::Forward,
            w => w.clone(),
        }
    }
}

/// An event by which the game switches a light.
fn is_switch(event: &str) -> bool {
    by_direction(event)
        || ["brake_lights_", "blink_lights_"]
            .iter()
            .any(|e| event.starts_with(e))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub name: String,
    /// The middle of its face, or where its beam starts. Metres, in the model.
    pub at: [f64; 3],
    pub aim: Aim,
    /// 0 to 1.
    pub color: [f64; 3],
    pub face: Option<Face>,
    pub beam: Option<Beam>,
    pub when: When,
    /// `fromTime` and `toTime`. -1 and -1 leave it to the game: at night and in rain.
    pub hours: [f64; 2],
    /// Also put one on the other side, and at the other end. Only for a new light.
    pub other_side: bool,
    pub other_end: bool,
}

pub const WHEN_DARK: [f64; 2] = [-1.0, -1.0];
pub const ALL_DAY: [f64; 2] = [0.0, 24.0];
/// Yellowish white like a bulb, white like an LED, and a taillight's red.
pub const WARM: [f64; 3] = [1.0, 0.86, 0.62];
pub const COOL: [f64; 3] = [0.88, 0.94, 1.0];
pub const RED: [f64; 3] = [1.0, 0.06, 0.03];

/// A light to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Headlight,
    Marker,
    Taillight,
    Saloon,
    Cab,
}

impl Preset {
    pub fn label(self) -> &'static str {
        match self {
            Preset::Headlight => "Headlight",
            Preset::Marker => "Marker light",
            Preset::Taillight => "Taillight",
            Preset::Saloon => "Saloon light",
            Preset::Cab => "Cab light",
        }
    }

    /// One in a sensible place on a vehicle that fills `lo` to `hi`.
    pub fn light(self, lo: [f64; 3], hi: [f64; 3], train: bool) -> Light {
        let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let size = [0, 1, 2].map(|k| (hi[k] - lo[k]).max(0.1));
        let cm = |v: f64| (v * 100.0).round() / 100.0;
        let end = |when: When, color, across: f64, beam| Light {
            name: String::new(),
            at: [hi[0], cm(mid[1] + size[1] * 0.3), cm(lo[2] + size[2] * 0.3)],
            aim: Aim::FRONT,
            color,
            face: Some(Face {
                style: Style::Halogen,
                shape: Shape::Round,
                size: [across; 2],
                leds: 12,
                glow: 1.0,
                housing: true,
            }),
            beam,
            when: if train { when } else { When::Always },
            hours: WHEN_DARK,
            other_side: true,
            other_end: false,
        };
        let inside = |kind, at, reach, length| Light {
            name: String::new(),
            at,
            aim: Aim::FRONT,
            color: [1.0, 0.93, 0.8],
            face: None,
            beam: Some(Beam {
                kind,
                strength: 3.0,
                reach,
                cone: [5.0, 60.0],
                length,
                inside: true,
                aim: Aim::FRONT,
                from: [0.0; 3],
            }),
            when: When::Always,
            hours: WHEN_DARK,
            other_side: false,
            other_end: false,
        };
        let mut l = match self {
            Preset::Headlight => end(When::Leading, WARM, 0.18, Some(Beam::headlight())),
            Preset::Marker => end(When::Leading, WARM, 0.1, None),
            Preset::Taillight => end(When::Trailing, RED, 0.12, None),
            Preset::Saloon => inside(
                BeamKind::Tube,
                [cm(mid[0]), 0.0, cm(lo[2] + size[2] * 0.72)],
                cm((size[1] * 1.1).max(1.0)),
                cm(size[0] * 0.8),
            ),
            Preset::Cab => inside(
                BeamKind::Ball,
                [
                    cm(hi[0] - (size[0] * 0.08).min(1.2)),
                    0.0,
                    cm(lo[2] + size[2] * 0.72),
                ],
                2.5,
                1.0,
            ),
        };
        l.name = match self {
            Preset::Headlight => "headlight",
            Preset::Marker => "position_light",
            Preset::Taillight => "taillight",
            Preset::Saloon => "interior_light",
            Preset::Cab => "interior_cab_light",
        }
        .into();
        l
    }
}

impl Beam {
    /// The strength of the docs' example headlight, pointing a little down.
    pub fn headlight() -> Beam {
        Beam {
            kind: BeamKind::Cone,
            strength: 3.0,
            reach: 30.0,
            cone: [5.0, 25.0],
            length: 2.0,
            inside: false,
            aim: Aim {
                turn: 0.0,
                tilt: -5.0,
            },
            from: [0.0; 3],
        }
    }
}

impl Light {
    /// Whether it belongs to the front end of the vehicle: by the way it shines, or for
    /// one that shines sideways by where it is.
    fn ahead(&self) -> bool {
        let x = if self.face.is_some() {
            self.aim.way()[0]
        } else {
            self.beam.map_or(0.0, |b| b.aim.way()[0])
        };
        if x.abs() > 0.3 {
            x > 0.0
        } else {
            self.at[0] >= 0.0
        }
    }

    /// The light and its copies across the vehicle.
    pub fn copies(&self) -> Vec<Light> {
        let mut out = Vec::new();
        for (end, side) in [(false, false), (false, true), (true, false), (true, true)] {
            if (end && !self.other_end) || (side && !self.other_side) {
                continue;
            }
            let flip = |p: [f64; 3]| {
                let s = |on: bool, v: f64| if on { -v + 0.0 } else { v };
                [s(end, p[0]), s(side, p[1]), p[2]]
            };
            out.push(Light {
                at: flip(self.at),
                aim: self.aim.across(end, side),
                beam: self.beam.map(|b| Beam {
                    aim: b.aim.across(end, side),
                    from: flip(b.from),
                    ..b
                }),
                when: self.when.across(end, side),
                other_end: false,
                other_side: false,
                ..self.clone()
            });
        }
        out
    }

    fn beam_frame(&self, b: &Beam) -> [f64; 16] {
        frame([0, 1, 2].map(|k| self.at[k] + b.from[k]), b.aim)
    }

    /// Which of the preview's switches it belongs to.
    pub fn kind(&self) -> LightKind {
        if self.beam.is_some_and(|b| b.inside) {
            return LightKind::Interior;
        }
        match &self.when {
            When::Leading => LightKind::Head,
            When::Trailing => LightKind::Tail,
            When::Braking => LightKind::Brake,
            When::BlinkLeft | When::BlinkRight => LightKind::Blink,
            w => {
                let k = LightKind::guess(&[&self.name, w.event(true).unwrap_or("")]);
                let red = self.color[0] > 0.5 && self.color[1] < self.color[0] * 0.6;
                match k {
                    LightKind::Other if red => LightKind::Tail,
                    LightKind::Other if self.beam.is_some_and(|b| b.kind == BeamKind::Cone) => {
                        LightKind::Head
                    }
                    k => k,
                }
            }
        }
    }
}

/// A light in the list: one the model has, or a new one.
#[derive(Debug, Clone)]
pub struct Item {
    pub light: Light,
    /// As it is in the model; `None` for a new one.
    was: Option<Light>,
    /// The node that glows, by its name in LOD 0.
    glow: Option<String>,
    /// Its place in `lightSourceList.lights`.
    source: Option<usize>,
    /// The node its beam sits on.
    on: Option<String>,
    /// What glows, in the model.
    pub triangles: Vec<[f32; 3]>,
    /// Its face was made here, flat, so its size can be changed.
    ours: bool,
    /// A node above it switches it, so that can't be changed here.
    pub switched_above: bool,
    /// For a new light: the node of LOD 0 it goes with, such as the one clicked. The
    /// body without one.
    pub hang: Option<String>,
}

impl Item {
    pub fn new(light: Light) -> Item {
        Item {
            light,
            was: None,
            glow: None,
            source: None,
            on: None,
            triangles: Vec::new(),
            ours: true,
            switched_above: false,
            hang: None,
        }
    }

    pub fn is_new(&self) -> bool {
        self.was.is_none()
    }

    pub fn changed(&self) -> bool {
        self.was.as_ref() != Some(&self.light)
    }

    pub fn put_back(&mut self) {
        if let Some(w) = &self.was {
            self.light = w.clone();
        }
    }

    /// The size and shape of its face can be chosen.
    pub fn sizable(&self) -> bool {
        self.ours || self.glow.is_none()
    }

    /// The node that glows, in the model as it is.
    pub fn node(&self) -> Option<&str> {
        self.glow.as_deref()
    }

    /// The node its beam sits on, when that isn't its own face.
    pub fn sits_on(&self) -> Option<&str> {
        self.on
            .as_deref()
            .filter(|n| Some(*n) != self.glow.as_deref())
    }

    /// A copy of its settings for a new light. One with a picture of its own gets a
    /// plain face of about its size, since its mesh stays where it is.
    pub fn duplicate(&self) -> Item {
        let mut light = self.light.clone();
        if let Some(f) = light.face.as_mut().filter(|f| f.style == Style::Own) {
            f.style = Style::Halogen;
        }
        light.at[1] += light.face.map_or(0.2, |f| f.across()[0] * 1.2);
        Item::new(light)
    }

    /// How the glowing part moves from where it is in the model.
    fn moved(&self) -> Option<[f64; 16]> {
        let was = self.was.as_ref()?;
        if was.at == self.light.at && was.aim == self.light.aim {
            return None;
        }
        let back = invert(&frame(was.at, was.aim))?;
        Some(mat_mul(&frame(self.light.at, self.light.aim), &back))
    }

    fn restyled(&self) -> bool {
        let (Some(was), Some(f)) = (&self.was, &self.light.face) else {
            return false;
        };
        f.style != Style::Own
            && (was.face != self.light.face
                || was.color != self.light.color
                || was.hours != self.light.hours)
    }
}

fn numbers(t: Option<&Table>) -> Option<Vec<f64>> {
    let v: Vec<f64> = t?.array().filter_map(|n| n.as_number()).collect();
    (!v.is_empty()).then_some(v)
}

fn is_true(t: &Table, k: &str) -> bool {
    matches!(t.get(k).map(|n| &n.value), Some(Value::Bool(true)))
}

fn light_entries(mdl: &Mdl) -> (Option<&str>, Vec<&crate::lua::Node>) {
    let block = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("lightSourceList"));
    (
        block.and_then(|b| b.get_str("meshId")),
        block
            .and_then(|b| b.get_table("lights"))
            .into_iter()
            .flat_map(|l| l.array())
            .collect(),
    )
}

fn local_of(t: &Table) -> [f64; 16] {
    numbers(t.get_table("transf"))
        .and_then(|v| <[f64; 16]>::try_from(v).ok())
        .unwrap_or(IDENTITY)
}

/// What a glowing material says about the lamp.
struct Glow {
    color: [f64; 3],
    glow: f64,
    hours: [f64; 2],
    style: Style,
    leds: u32,
}

fn read_glow(m: &Mtl) -> Glow {
    let list = |key: &str| {
        material::value(m, "emissive_scale", key)
            .and_then(|n| material::number_list(&m.file.src, n))
            .unwrap_or_default()
    };
    let scale = match list("emissiveScale")[..] {
        [r, g, b, ..] => [r, g, b],
        [v] => [v; 3],
        _ => [1.0; 3],
    };
    let one = |key| list(key).first().copied().unwrap_or(-1.0);
    let most = scale.iter().copied().fold(0.0, f64::max);
    let texture = m
        .textures()
        .into_iter()
        .map(|t| t.path)
        .find_map(|p| Some(p.rsplit('/').next()?.strip_prefix("lamp_")?.to_string()))
        .unwrap_or_default();
    let style = if texture.starts_with("halogen") {
        Style::Halogen
    } else if texture.starts_with("led_") {
        Style::Led
    } else if texture.starts_with("plain") {
        Style::Plain
    } else {
        Style::Own
    };
    let leds = texture
        .strip_prefix("led_")
        .and_then(|t| t.split('x').next()?.parse().ok());
    Glow {
        color: scale.map(|v| if most > 0.0 { v / most } else { 1.0 }),
        glow: most,
        hours: [one("fromTime"), one("toTime")],
        style,
        leds: leds.unwrap_or(12),
    }
}

/// Whether the model is a train, whose ends the game tells apart.
pub fn is_train(mdl: &Mdl) -> bool {
    let meta = mdl.table().get_table("metadata");
    meta.and_then(|m| m.get_table("transportVehicle"))
        .and_then(|v| v.get_str("carrier"))
        .map_or(meta.is_some_and(|m| m.get("railVehicle").is_some()), |c| {
            c == "RAIL"
        })
}

/// The lights the model has: every part that only glows, with the beam that sits on it,
/// and every other beam. Reads their meshes and materials.
pub fn survey(ws: &Workspace, file: &Path, at: &Resolved, mdl: &Mdl) -> Vec<Item> {
    let from = SourceModel { file, at, mdl };
    let nodes = mdl.nodes(0);
    let mut glows: HashMap<String, Option<Glow>> = HashMap::new();
    let (list_mesh, entries) = light_entries(mdl);
    let on = |t: &Table| {
        t.get_str("meshId")
            .filter(|s| !s.is_empty())
            .or(list_mesh)
            .map(String::from)
    };
    let sources: Vec<(usize, &Table, Option<String>)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some((i, n.as_table()?)))
        .filter(|(_, t)| t.get_str("mode").is_none_or(|m| m == "LIGHT"))
        .map(|(i, t)| (i, t, on(t)))
        .collect();
    let above = |i: usize| {
        let mut up = nodes[i].parent;
        while let Some(p) = up {
            if nodes[p].animations.iter().any(|(e, _)| is_switch(e)) {
                return Some(p);
            }
            up = nodes[p].parent;
        }
        None
    };
    let when = |i: usize, ahead: bool| {
        let events = |i: usize| -> Vec<String> {
            let a = nodes[i].animations.iter();
            a.map(|(e, _)| e.clone()).collect()
        };
        match (When::read(&events(i), ahead), above(i)) {
            (When::Always, Some(p)) => (When::read(&events(p), ahead), true),
            (w, _) => (w, false),
        }
    };
    let mut out = Vec::new();
    let mut used = BTreeSet::new();
    for p in mdl.placed_nodes(0) {
        // Read each material once. All of a part's must glow, or moving it would
        // move more than the lamp.
        let mut first = None;
        let glowing = !p.materials.is_empty()
            && p.materials.iter().all(|m| {
                let g = glows.entry(m.clone()).or_insert_with(|| {
                    let text = find_ref(ws, file, Some(at), m).and_then(|f| read_text(&f));
                    match text.map(|t| Mtl::parse(t).ok()) {
                        Ok(Some(m)) => m
                            .material_type()
                            .is_some_and(|t| t.contains("EMISSIVE"))
                            .then(|| read_glow(&m)),
                        // One of the game's that can't be looked up goes by its name.
                        _ => m.contains("/emissive/").then_some(Glow {
                            color: [1.0; 3],
                            glow: 1.0,
                            hours: WHEN_DARK,
                            style: Style::Own,
                            leds: 12,
                        }),
                    }
                });
                first = first.or(g.is_some().then_some(m));
                g.is_some()
            });
        let name = leaf(&p.node_path).to_string();
        // The meshes that make lamps flicker on and off can't be told apart by name.
        if !glowing || name.starts_with('#') || p.node == 0 {
            continue;
        }
        let Some(g) = first.and_then(|m| glows[m].as_ref()) else {
            continue;
        };
        let geo = parts::geometry(ws, &from, 0, &[p.node], false);
        let ours = face::size_in_name(&p.mesh);
        let (centre, aim) = if ours.is_some() {
            let w = &p.world;
            ([w[12], w[13], w[14]], Aim::of([w[0], w[1], w[2]]))
        } else {
            (geo.center().map(tidy), facing(&geo.triangles, geo.center()))
        };
        let (shape, size) = ours.unwrap_or_else(|| {
            let [w, h] = extent(&geo.triangles, centre, aim);
            (Shape::Round, [w.max(0.01), h.max(0.01)])
        });
        let housing = nodes
            .iter()
            .any(|n| leaf(&n.node_path) == housing_name(&name));
        let mut light = Light {
            name: name.clone(),
            at: centre,
            aim,
            color: g.color,
            face: Some(Face {
                style: g.style,
                shape,
                size,
                leds: g.leds,
                glow: g.glow,
                housing,
            }),
            beam: None,
            when: When::Always,
            hours: g.hours,
            other_side: false,
            other_end: false,
        };
        let (w, switched_above) = when(p.node, light.ahead());
        light.when = w;
        // With just one beam on it the two are one lamp.
        let mine: Vec<_> = sources
            .iter()
            .filter(|s| s.2.as_ref() == Some(&name))
            .collect();
        let source = match mine[..] {
            [(i, t, _)] if used.insert(*i) => {
                let own = light.hours;
                read_beam(&mut light, &mat_mul(&p.world, &local_of(t)), t);
                light.hours = own;
                Some(*i)
            }
            _ => None,
        };
        out.push(Item {
            was: Some(light.clone()),
            light,
            glow: Some(name.clone()),
            source,
            on: source.map(|_| name),
            triangles: geo.triangles,
            ours: ours.is_some(),
            switched_above,
            hang: None,
        });
    }
    for (i, t, on) in sources {
        if used.contains(&i) {
            continue;
        }
        let node = on
            .as_ref()
            .and_then(|n| nodes.iter().position(|x| leaf(&x.node_path) == n));
        let world = node.map_or(IDENTITY, |i| world_of(mdl, 0, i));
        let own = t.get_str("lightId").filter(|s| !s.is_empty());
        let mut light = Light {
            name: own.map_or(format!("light_source_{}", i + 1), String::from),
            at: [0.0; 3],
            aim: Aim::FRONT,
            color: [1.0; 3],
            face: None,
            beam: None,
            when: When::Always,
            hours: WHEN_DARK,
            other_side: false,
            other_end: false,
        };
        read_beam(&mut light, &mat_mul(&world, &local_of(t)), t);
        let from = light.beam.as_mut().map(|b| std::mem::take(&mut b.from));
        light.at = from.unwrap_or_default();
        light.aim = light.beam.map_or(Aim::FRONT, |b| b.aim);
        let (when, switched_above) = node.map_or((When::Always, false), |n| when(n, light.ahead()));
        light.when = when;
        out.push(Item {
            was: Some(light.clone()),
            light,
            glow: None,
            source: Some(i),
            on: node.and(on),
            triangles: Vec::new(),
            ours: false,
            switched_above,
            hang: None,
        });
    }
    out
}

fn read_text(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// To the tenth of a millimetre.
fn tidy(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn read_beam(light: &mut Light, world: &[f64; 16], t: &Table) {
    let n = |k: &str, d: f64| t.get_number(k).unwrap_or(d);
    let kind = match t.get_str("type").unwrap_or("POINT") {
        "SPOT" => BeamKind::Cone,
        "POINT" => BeamKind::Ball,
        "CYLINDRICAL" | "CHEAP_CYLINDRICAL" => BeamKind::Tube,
        _ => BeamKind::Other,
    };
    let mask = n("mask", 0.0) as i64;
    let color = numbers(t.get_table("color")).unwrap_or_default();
    if let [r, g, b, ..] = color[..] {
        light.color = [r, g, b];
    }
    light.hours = [n("fromTime", -1.0), n("toTime", -1.0)];
    light.beam = Some(Beam {
        kind,
        strength: n("strength", 1.0),
        reach: n("radius", if kind == BeamKind::Cone { 25.0 } else { 5.0 }),
        cone: [n("angleMin", 0.0), n("angleMax", 45.0)],
        length: n("length", 1.0),
        inside: !is_true(t, "invertMask") && mask & 32 != 0 && mask & 2 == 0,
        aim: Aim::of([world[0], world[1], world[2]]),
        from: [0, 1, 2].map(|k| tidy(world[12 + k] - light.at[k])),
    });
}

fn cross_of(t: &[[f32; 3]; 3]) -> [f64; 3] {
    let e = |k: usize| [0, 1, 2].map(|i| f64::from(t[k][i] - t[0][i]));
    let (a, b) = (e(1), e(2));
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Which way a part faces: the way most of its surface does.
fn facing(triangles: &[[f32; 3]], centre: [f64; 3]) -> Aim {
    let mut sum = [0.0; 3];
    let mut area = 0.0;
    for t in triangles.as_chunks::<3>().0 {
        let n = cross_of(t);
        area += n.iter().map(|v| v * v).sum::<f64>().sqrt();
        (0..3).for_each(|k| sum[k] += n[k]);
    }
    let long = sum.iter().map(|v| v * v).sum::<f64>().sqrt();
    let ahead = if centre[0] < 0.0 { -1.0 } else { 1.0 };
    if long < area * 0.2 || area == 0.0 {
        return Aim::of([ahead, 0.0, 0.0]);
    }
    // Turned inside out, it would face into the vehicle.
    let inwards = centre[0].abs() > 2.0 && sum[0] * ahead < -0.5 * long;
    Aim::of(if inwards { sum.map(|v| -v) } else { sum })
}

/// How wide and high something is, seen along `aim`.
fn extent(triangles: &[[f32; 3]], centre: [f64; 3], aim: Aim) -> [f64; 2] {
    let Some(inv) = invert(&frame(centre, aim)) else {
        return [0.1; 2];
    };
    let mut most = [0.0f64; 2];
    for p in triangles {
        let q = apply(&inv, p.map(f64::from));
        most = [most[0].max(q[1].abs()), most[1].max(q[2].abs())];
    }
    most.map(|v| v * 2.0)
}

/// Where on a lamp's picture each corner is, when the picture is laid on every loose
/// piece of a mesh, seen along `inv`'s X axis. One mesh often holds several lenses.
fn laid(positions: &[[f32; 3]], inv: &[f64; 16]) -> Vec<[f32; 2]> {
    let flat: Vec<[f64; 2]> = positions
        .iter()
        .map(|p| {
            let q = apply(inv, p.map(f64::from));
            [q[1], q[2]]
        })
        .collect();
    let piece = loose_pieces(positions);
    let mut boxes: BTreeMap<u32, [[f64; 2]; 2]> = BTreeMap::new();
    for (i, q) in flat.iter().enumerate() {
        let b = boxes
            .entry(piece[i / 3])
            .or_insert([[f64::MAX; 2], [f64::MIN; 2]]);
        for k in 0..2 {
            b[0][k] = b[0][k].min(q[k]);
            b[1][k] = b[1][k].max(q[k]);
        }
    }
    flat.iter()
        .enumerate()
        .map(|(i, q)| {
            let [lo, hi] = boxes[&piece[i / 3]];
            let at = |k: usize| ((q[k] - lo[k]) / (hi[k] - lo[k]).max(1e-6)) as f32;
            [at(0), 1.0 - at(1)]
        })
        .collect()
}

fn housing_name(node: &str) -> String {
    format!("{node}_housing")
}

// ---- Showing ----

/// A lamp's face as it will be.
#[derive(Debug, Clone)]
pub struct ShownFace {
    pub shell: Shell,
    /// The same picture has the same name.
    pub picture: String,
    pub image: Arc<Rgba>,
    pub color: [f32; 3],
    /// `None` for the housing, which doesn't glow.
    pub glows: Option<LightKind>,
}

/// What the 3D view needs to show the lights as they will be.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub faces: Vec<ShownFace>,
    pub sources: Vec<LightSource>,
    /// Nodes of LOD 0 that sit somewhere else now; scaled to nothing when they go.
    pub moved: Vec<(String, [f64; 16])>,
}

const GONE: [f64; 16] = [
    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Pictures already drawn, by name. Drawing one takes a moment.
#[derive(Default)]
pub struct Pictures(HashMap<String, Arc<Rgba>>);

impl Pictures {
    fn get(&mut self, f: &Face, on: bool) -> (String, Arc<Rgba>) {
        let name = format!("{}{}", face::stem(f), if on { "" } else { "_off" });
        let image = self.0.entry(name.clone()).or_insert_with(|| {
            let i = if on { face::lit(f) } else { face::unlit(f).0 };
            Arc::new(Rgba {
                width: i.width(),
                height: i.height(),
                pixels: i.into_raw(),
            })
        });
        (name, image.clone())
    }
}

pub fn shown(items: &[Item], removed: &[Item], pictures: &mut Pictures) -> Shown {
    let mut out = Shown::default();
    let gone = |out: &mut Shown, n: &str| {
        out.moved.push((n.to_string(), GONE));
        out.moved.push((housing_name(n), GONE));
    };
    for i in removed {
        if let Some(n) = &i.glow {
            gone(&mut out, n);
        }
    }
    for i in items {
        let restyled = i.restyled();
        if let Some(n) = &i.glow {
            if restyled {
                gone(&mut out, n);
            } else if let Some(m) = i.moved() {
                out.moved.push((n.clone(), m));
                out.moved.push((housing_name(n), m));
            }
        }
        for l in i.light.copies() {
            if let Some(f) = l
                .face
                .filter(|f| f.style != Style::Own && (restyled || i.glow.is_none()))
            {
                let place = frame(l.at, l.aim);
                let shell = if i.sizable() {
                    face::glowing(&f).placed(&place)
                } else {
                    let was = i.was.as_ref().map_or((l.at, l.aim), |w| (w.at, w.aim));
                    let inv = invert(&frame(was.0, was.1)).unwrap_or(IDENTITY);
                    Shell {
                        uvs: laid(&i.triangles, &inv),
                        normals: vec![l.aim.way().map(|v| v as f32); i.triangles.len()],
                        positions: match i.moved() {
                            Some(m) => i
                                .triangles
                                .iter()
                                .map(|p| apply(&m, p.map(f64::from)).map(|v| v as f32))
                                .collect(),
                            None => i.triangles.clone(),
                        },
                    }
                };
                let (picture, image) = pictures.get(&f, true);
                out.faces.push(ShownFace {
                    shell,
                    picture,
                    image,
                    color: l.color.map(|v| v as f32),
                    glows: Some(l.kind()),
                });
                if f.housing && i.sizable() {
                    let (picture, image) = pictures.get(&f, false);
                    out.faces.push(ShownFace {
                        shell: face::housing(&f).placed(&place),
                        picture,
                        image,
                        color: lens_tint(l.color).map(|v| v as f32),
                        glows: None,
                    });
                }
            }
            if let Some(b) = &l.beam {
                out.sources.push(LightSource {
                    node: None,
                    transf: l.beam_frame(b).map(|v| v as f32),
                    shape: match b.kind {
                        BeamKind::Cone => LightShape::Spot,
                        BeamKind::Ball => LightShape::Point,
                        BeamKind::Tube => LightShape::Tube,
                        BeamKind::Other => LightShape::Other,
                    },
                    kind: l.kind(),
                    color: l.color.map(|v| v as f32),
                    strength: b.strength as f32,
                    radius: b.reach.max(0.1) as f32,
                    length: b.length as f32,
                    angle_min: b.cone[0].min(b.cone[1]) as f32,
                    angle_max: b.cone[1].clamp(1.0, 89.0) as f32,
                    interior_only: b.inside,
                    back_face_lit: false,
                });
            }
        }
    }
    out
}

/// A lens takes a little of its light's colour, so that a red one is red by day.
fn lens_tint(color: [f64; 3]) -> [f64; 3] {
    let low = color.iter().copied().fold(1.0, f64::min);
    let much = if low < 0.5 { 0.85 } else { 0.25 };
    color.map(|c| 1.0 - much * (1.0 - c))
}

// ---- Materials for the inside ----

/// Which lights a material takes, by its `lightMask`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// 2: the sun's world, headlights and lamps.
    Outside,
    /// 32: a vehicle's interior lights.
    Inside,
    /// 34.
    Both,
}

impl Takes {
    pub const ALL: [Takes; 3] = [Takes::Outside, Takes::Inside, Takes::Both];

    fn mask(self) -> i64 {
        match self {
            Takes::Outside => 2,
            Takes::Inside => 32,
            Takes::Both => 34,
        }
    }
}

/// A material of the model that light can fall on.
#[derive(Debug, Clone)]
pub struct Surface {
    /// As the model writes it.
    pub path: String,
    pub file: PathBuf,
    src: String,
    was: Takes,
    pub takes: Takes,
    /// Its name, or that of the parts it's on, says that it's inside.
    pub looks_inside: bool,
}

/// The model's own materials that take light. Those of the game or of other mods can't
/// be changed here and are left out.
pub fn surfaces(ws: &Workspace, file: &Path, at: &Resolved, mdl: &Mdl) -> Vec<Surface> {
    let mut parts: BTreeMap<String, String> = BTreeMap::new();
    for p in mdl.placed_nodes(0) {
        for m in &p.materials {
            let names = parts.entry(m.clone()).or_default();
            names.push(' ');
            names.push_str(&format!("{} {}", leaf(&p.node_path), p.mesh).to_lowercase());
        }
    }
    parts
        .into_iter()
        .filter_map(|(path, names)| {
            let own = ResPath::parse(&path)
                .ok()?
                .resolve(&at.content_path, &at.scope);
            if own.scope != Scope::Current && own.scope != at.scope {
                return None;
            }
            let f = find_ref(ws, file, Some(at), &path).ok()?;
            let src = read_text(&f).ok()?;
            let m = Mtl::parse(src.clone()).ok()?;
            if m.material_type().is_none_or(|t| t.contains("EMISSIVE")) {
                return None;
            }
            let mask = material::value(&m, "light_receiver", "lightMask")
                .and_then(|n| n.as_number())
                .unwrap_or(2.0) as i64;
            let takes = match (mask & 32 != 0, mask & 2 != 0) {
                (true, true) => Takes::Both,
                (true, false) => Takes::Inside,
                _ => Takes::Outside,
            };
            let all = format!("{names} {}", path.to_lowercase());
            let inside = [
                "interior", "inside", "saloon", "seat", "cab_", "_cab", "floor",
            ];
            Some(Surface {
                looks_inside: inside.iter().any(|w| all.contains(w)),
                path,
                file: f,
                src,
                was: takes,
                takes,
            })
        })
        .collect()
}

impl Surface {
    pub fn changed(&self) -> bool {
        self.takes != self.was
    }

    fn text(&self) -> Result<String, String> {
        let s = material::setting("light_receiver").ok_or("no light_receiver setting")?;
        material::set_value(
            &self.src,
            s,
            "lightMask",
            Some(&self.takes.mask().to_string()),
        )
    }
}

// ---- Saving ----

/// Everything saving the lights changes, worked out but not written.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// The `.mdl`'s new text.
    pub text: String,
    pub files: Vec<(PathBuf, Vec<u8>)>,
    /// Materials: file, text before, text after.
    pub materials: Vec<(PathBuf, String, String)>,
    pub what: String,
    pub notes: Vec<String>,
}

impl Plan {
    /// Write it, backing up what it replaces.
    pub fn commit(
        self,
        mdl_file: &Path,
        before: &str,
        backup_dir: &Path,
        protected: Vec<PathBuf>,
    ) -> Result<Done, String> {
        let mut changed = self.materials;
        if self.text != before {
            changed.push((mdl_file.to_path_buf(), before.to_string(), self.text));
        }
        let mut w = WritePlan::new();
        for (p, was, new) in &changed {
            if std::fs::read_to_string(p).ok().as_deref() != Some(was) {
                return Err(format!(
                    "{} changed on disk since it was opened; reload the model first",
                    p.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            w.add(p.clone(), new.clone().into_bytes());
        }
        if let Some((p, _)) = self.files.iter().find(|(p, _)| p.exists()) {
            return Err(format!("{} already exists", p.display()));
        }
        for (p, b) in &self.files {
            w.add(p.clone(), b.clone());
        }
        w.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backup_dir.to_path_buf()),
            protected,
        })
        .map_err(|e| e.to_string())?;
        let changed = changed
            .into_iter()
            .map(|(p, a, b)| (p, Some(a), b))
            .collect();
        Ok(Done::written(self.what, changed).with_created(self.files))
    }
}

/// Files that are written beside the model.
struct Files {
    dir: PathBuf,
    new: Vec<(PathBuf, Vec<u8>)>,
    emissive: String,
}

impl Files {
    fn same(&self, p: &Path, bytes: &[u8]) -> Option<bool> {
        if let Some((_, b)) = self.new.iter().find(|(q, _)| q == p) {
            return Some(b == bytes);
        }
        p.exists()
            .then(|| std::fs::read(p).is_ok_and(|b| b == bytes))
    }

    /// Put `bytes` at `<stem>.<ext>`, or use the file that's there if it's the same.
    /// One that differs, perhaps changed by hand, is left alone and a number added.
    fn put(&mut self, stem: &str, ext: &str, bytes: Vec<u8>) -> String {
        for n in 1.. {
            let name = match n {
                1 => format!("{stem}.{ext}"),
                n => format!("{stem}_{n}.{ext}"),
            };
            let p = self.dir.join(&name);
            match self.same(&p, &bytes) {
                Some(true) => return name,
                Some(false) => continue,
                None => {}
            }
            self.new.push((p, bytes));
            return name;
        }
        unreachable!("there is always a free number")
    }

    fn mesh(&mut self, stem: &str, mesh: &RawMesh) -> String {
        let (text, blob) = mesh.write();
        let name = self.put(&format!("msh/lamp_{stem}"), "msh", text.into_bytes());
        let blob_file = self.dir.join(msh::blob_path(&name));
        match self.same(&blob_file, &blob) {
            Some(true) => name,
            None => {
                self.new.push((blob_file, blob));
                name
            }
            // The same index with other corners.
            Some(false) => {
                self.new.retain(|(p, _)| *p != self.dir.join(&name));
                self.mesh(&format!("{stem}_{}", self.new.len() + 2), mesh)
            }
        }
    }

    /// The glowing material of a face.
    fn glowing(&mut self, l: &Light, f: &Face) -> Result<String, String> {
        let stem = face::stem(f);
        let picture = to_dds(&face::lit(f));
        let tex = self.put(&format!("mat/tex/lamp_{stem}_emi"), "dds", picture);
        let mut cat = Catalog::default();
        cat.samplers
            .insert("map_emissive".into(), self.emissive.clone());
        let text = material::blank("EMISSIVE");
        let text = material::remove_param(&text, "light_receiver")?;
        let text =
            material::set_texture(&text, "map_emissive", tex.trim_start_matches("mat/"), &cat)?;
        let s = material::setting("emissive_scale").ok_or("no emissive_scale setting")?;
        let scale = l.color.map(|c| num(c * f.glow)).join(", ");
        let text = material::set_value(&text, s, "emissiveScale", Some(&format!("{{ {scale} }}")))?;
        let text = material::set_value(&text, s, "fromTime", Some(&num(l.hours[0])))?;
        let text = material::set_value(&text, s, "toTime", Some(&num(l.hours[1])))?;
        let hex: String = l
            .color
            .map(|c| format!("{:02x}", (c.clamp(0.0, 1.0) * 255.0).round() as u8))
            .concat();
        Ok(self.put(&format!("mat/lamp_{stem}_{hex}"), "mtl", text.into_bytes()))
    }

    /// The solid material of its housing.
    fn housing(&mut self, l: &Light, f: &Face) -> Result<String, String> {
        let stem = format!(
            "{}_{}",
            face::stem(f),
            match f.shape {
                Shape::Round => "lens",
                Shape::Square => "square_lens",
            }
        );
        let (colour, finish) = face::unlit(f);
        let alb = self.put(&format!("mat/tex/lamp_{stem}_alb"), "dds", to_dds(&colour));
        let mga = self.put(&format!("mat/tex/lamp_{stem}_mga"), "dds", to_dds(&finish));
        let cat = Catalog::default();
        let mut text = material::blank("PHYSICAL");
        for (map, tex) in [("map_albedo", &alb), ("map_metal_gloss_ao", &mga)] {
            text = material::set_texture(&text, map, tex.trim_start_matches("mat/"), &cat)?;
        }
        let tint = lens_tint(l.color);
        let s = material::setting("albedo_scale").ok_or("no albedo_scale setting")?;
        let scale = tint.map(num).join(", ");
        text = material::set_value(&text, s, "albedoScale", Some(&format!("{{ {scale} }}")))?;
        let red = tint[1] < 0.5;
        let stem = format!("mat/lamp_{stem}{}", if red { "_red" } else { "" });
        Ok(self.put(&stem, "mtl", text.into_bytes()))
    }
}

fn source_lua(node: &str, transf: &[f64; 16], l: &Light, b: &Beam) -> String {
    let (kind, size) = match b.kind {
        BeamKind::Cone => (
            "SPOT",
            format!(
                "angleMin = {}, angleMax = {}, ",
                num(b.cone[0]),
                num(b.cone[1])
            ),
        ),
        BeamKind::Tube => ("CYLINDRICAL", format!("length = {}, ", num(b.length))),
        _ => ("POINT", String::new()),
    };
    // Lights inside are too small to matter from far away.
    let (to, fade) = if b.inside { (400, 300) } else { (1600, 1400) };
    format!(
        "{{ lightId = {}, meshId = {}, transf = {}, {}, backFaceLit = false, mode = \"LIGHT\", \
         color = {{ {} }}, strength = {}, type = \"{kind}\", {size}radius = {}, \
         fromTime = {}, toTime = {}, visibleFrom = -1, visibleTo = {to}, fadeOutStart = {fade} }}",
        quote(if l.name.starts_with("light_source_") {
            ""
        } else {
            &l.name
        }),
        quote(node),
        mat_lua(transf),
        mask_lua(b.inside),
        l.color.map(num).join(", "),
        num(b.strength),
        num(b.reach),
        num(l.hours[0]),
        num(l.hours[1]),
    )
}

fn mask_lua(inside: bool) -> String {
    let mask = if inside { 32 } else { 0 };
    format!("mask = {mask}, invertMask = {}", !inside)
}

fn animations_lua(event: &str) -> [String; 2] {
    ["off", "on"].map(|s| {
        format!(
            "{event}_{s} = {{ params = {{ id = \"::/vehicle/shared/ani/{event}_{s}.ani\" }}, type = \"FILE_REF\" }}"
        )
    })
}

/// The node itself, or the one above it if it's switched by an event or belongs to a
/// door: a new light on it would go along.
fn steady(nodes: &[NodeInfo], mut i: usize) -> usize {
    let moves = |e: &str| is_switch(e) || e.contains("door");
    let mut found = i;
    loop {
        if nodes[i].animations.iter().any(|(e, _)| moves(e)) {
            found = nodes[i].parent.unwrap_or(0);
        }
        match nodes[i].parent {
            Some(p) => i = p,
            None => return found,
        }
    }
}

/// Every text in the lists called `key`, wherever they are.
fn named_in(t: &Table, keys: &[&str], out: &mut BTreeSet<String>) {
    for (k, v) in t.named() {
        match (&v.value, v.as_table()) {
            (Value::Str(s), _) if keys.contains(&k) => {
                out.insert(s.clone());
            }
            (_, Some(l)) => {
                if keys.contains(&k) {
                    out.extend(l.array().filter_map(|n| n.as_str()).map(String::from));
                }
                named_in(l, keys, out);
            }
            _ => {}
        }
    }
    for l in t.array().filter_map(|n| n.as_table()) {
        named_in(l, keys, out);
    }
}

/// The node a vehicle's body hangs on. The game sets a node with two bogies on the
/// track by itself, so something on the root node beside it would stay behind in
/// curves. The root when the bogies hang there.
fn body(mdl: &Mdl, lod: usize) -> usize {
    let nodes = mdl.nodes(lod);
    let Some(meta) = mdl.table().get_table("metadata") else {
        return 0;
    };
    let (mut axles, mut groups) = (BTreeSet::new(), BTreeSet::new());
    named_in(meta, &["axles", "wheels"], &mut axles);
    for (_, v) in meta.named().filter(|(k, _)| k.ends_with("Vehicle")) {
        if let Some(t) = v.as_table() {
            named_in(t, &["group"], &mut groups);
        }
    }
    let bogies: BTreeSet<usize> = nodes
        .iter()
        .filter(|n| axles.contains(leaf(&n.node_path)))
        .filter_map(|n| n.parent)
        .collect();
    let holds = |i: usize| {
        let below = parts::subtree(&nodes, i);
        below
            .iter()
            .filter(|k| **k != i && bogies.contains(k))
            .count()
            > 1
            || (groups.contains(leaf(&nodes[i].node_path)) && !bogies.contains(&i))
    };
    let top: Vec<usize> = (1..nodes.len())
        .filter(|i| nodes[*i].parent == Some(0) && holds(*i))
        .collect();
    match top[..] {
        [one] => one,
        _ => 0,
    }
}

/// The largest part that goes with the node `on`, for a beam to sit on: the docs have a
/// beam sit on a mesh, not on a group.
fn mesh_on(ws: &Workspace, from: &SourceModel, on: usize) -> Option<usize> {
    let nodes = from.mdl.nodes(0);
    let placed = from.mdl.placed_nodes(0);
    if placed.iter().any(|p| p.node == on) && on != 0 {
        return Some(on);
    }
    let inside = parts::subtree(&nodes, on);
    placed
        .iter()
        .filter(|p| inside.contains(&p.node) && steady(&nodes, p.node) == p.node)
        .map(|p| {
            let g = parts::geometry(ws, from, 0, &[p.node], false);
            ((0..3).map(|k| g.hi[k] - g.lo[k]).sum::<f64>(), p.node)
        })
        .filter(|(size, _)| *size > 0.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, n)| n)
}

/// Work out what saving `items` changes. `removed` are lights of the model that go.
pub fn plan(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mdl: &Mdl,
    items: &[Item],
    removed: &[Item],
    surfaces: &[Surface],
) -> Result<Plan, String> {
    let src = &mdl.file.src;
    let dir = file.parent().ok_or("the model has no folder")?;
    let mut files = Files {
        dir: dir.to_path_buf(),
        new: Vec::new(),
        emissive: Catalog::load(ws).sampler("map_emissive").0,
    };
    let lods = mdl.lods().len();
    let nodes: Vec<Vec<NodeInfo>> = (0..lods).map(|l| mdl.nodes(l)).collect();
    if nodes.first().is_none_or(Vec::is_empty) {
        return Err("the model has no nodes to put a light on".into());
    }
    let find = |lod: usize, name: &str| {
        let i = nodes[0].iter().position(|n| leaf(&n.node_path) == name)?;
        twin(mdl, 0, i, lod)
    };
    let mut taken: BTreeSet<String> = nodes
        .iter()
        .flatten()
        .map(|n| leaf(&n.node_path).to_string())
        .collect();
    let mut free = |base: &str| {
        let base = if base.is_empty() { "light" } else { base };
        let n = (1..)
            .map(|i| match i {
                1 => base.to_string(),
                i => format!("{base}_{i}"),
            })
            .find(|n| !taken.contains(n))
            .expect("there is always a free number");
        taken.insert(n.clone());
        n
    };
    let (_, entries) = light_entries(mdl);
    let mut e = Edits::new();
    let mut notes: Vec<String> = Vec::new();
    // New nodes by LOD and parent, and new light sources.
    let mut children: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    let mut sources: Vec<String> = Vec::new();
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut backwards = false;
    let (mut added, mut changed) = (0, 0);

    for r in removed {
        if let Some(n) = r.source.and_then(|i| entries.get(i)) {
            remove_entry(&mut e, src, n.span.start, n.span.end);
        }
    }

    for item in items.iter().filter(|i| i.changed()) {
        let was = item.was.as_ref();
        if was.is_some() {
            changed += 1;
        }
        for l in &item.light.copies() {
            points.push(l.at);
            if let Some(b) = &l.beam {
                points.push([0, 1, 2].map(|k| l.at[k] + b.from[k]));
            }
            let ahead = l.ahead();
            let when_changed = was.is_none_or(|w| w.when != l.when);
            let event = l.when.event(ahead);
            backwards |= when_changed && event.is_some_and(|e| e.contains("backward"));

            // A light with a glowing part of its own is changed where it is.
            let mut on: Option<(String, [f64; 16])> = None;
            if let (Some(glow), Some(was)) = (&item.glow, was) {
                let moved = item.moved();
                let restyled = item.restyled();
                let face = l.face.as_ref().ok_or("its face can't be taken off here")?;
                let mut meshes: HashMap<String, String> = HashMap::new();
                for (lod, infos) in nodes.iter().enumerate() {
                    for (name, is_glow) in [(glow.clone(), true), (housing_name(glow), false)] {
                        let Some(i) = find(lod, &name) else { continue };
                        let table = lod_node_tables(mdl, lod)[i];
                        let world = world_of(mdl, lod, i);
                        let up = infos[i].parent.map_or(IDENTITY, |p| world_of(mdl, lod, p));
                        let new = moved.map_or(world, |m| mat_mul(&m, &world));
                        if moved.is_some() {
                            let inv =
                                invert(&up).ok_or("the part it sits on is scaled to nothing")?;
                            set_field(&mut e, src, table, "transf", &mat_lua(&mat_mul(&inv, &new)));
                        }
                        if lod == 0 && is_glow {
                            on = Some((name.clone(), new));
                        }
                        if is_glow && when_changed {
                            set_events(&mut e, mdl, table, event);
                        }
                        if !restyled {
                            continue;
                        }
                        let t = table.as_table().ok_or("a light's node isn't readable")?;
                        let (mesh, material) = if is_glow {
                            let mesh = if item.ours {
                                files.mesh(&face::mesh_stem(face), &face::glowing(face).mesh())
                            } else if was.face.is_some_and(|f| f.style == Style::Own) {
                                let old = t.get_str("mesh").unwrap_or_default().to_string();
                                match meshes.get(&old) {
                                    Some(m) => m.clone(),
                                    None => {
                                        let inv = invert(&frame(was.at, was.aim))
                                            .ok_or("the light has no direction")?;
                                        let seen = mat_mul(&inv, &world);
                                        let m = relaid(ws, file, at, &old, &seen)?;
                                        let stem = Path::new(&old)
                                            .file_stem()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .to_lowercase();
                                        let stem = stem.trim_start_matches("lamp_");
                                        let m = files.mesh(&format!("on_{stem}"), &m);
                                        meshes.insert(old, m.clone());
                                        m
                                    }
                                }
                            } else {
                                t.get_str("mesh").unwrap_or_default().to_string()
                            };
                            (mesh, files.glowing(l, face)?)
                        } else {
                            let stem = format!("housing_{}", face::mesh_stem(face));
                            let mesh = files.mesh(&stem, &face::housing(face).mesh());
                            (mesh, files.housing(l, face)?)
                        };
                        let n = t
                            .get_table("materials")
                            .map_or(1, |m| m.array().count())
                            .max(1);
                        let list = vec![quote(&material); n].join(", ");
                        set_field(&mut e, src, table, "mesh", &quote(&mesh));
                        set_field(&mut e, src, table, "materials", &format!("{{ {list} }}"));
                    }
                }
            }

            // A new one needs a node when it has a face, and also when it follows an
            // event, because the game switches a beam off with the part it sits on.
            let old_entry = item
                .source
                .and_then(|i| entries.get(i))
                .and_then(|n| Some((*n, n.as_table()?)));
            let face = l.face.filter(|_| item.glow.is_none());
            let new_node =
                item.glow.is_none() && (face.is_some() || (when_changed && event.is_some()));
            let old_on = item.on.as_ref().and_then(|n| find(0, n).map(|i| (n, i)));
            if new_node {
                let name = free(&l.name);
                let place = frame(l.at, l.aim);
                // Without a face it's a dot of 4 mm that nobody sees.
                let dot = Face {
                    style: Style::Plain,
                    shape: Shape::Square,
                    size: [0.004; 2],
                    leds: 1,
                    glow: 1.0,
                    housing: false,
                };
                let f = face.unwrap_or(dot);
                let mesh = files.mesh(&face::mesh_stem(&f), &face::glowing(&f).mesh());
                let material = files.glowing(l, &f)?;
                let animations = event.map_or(String::new(), |e| {
                    format!("animations = {{ {} }}, ", animations_lua(e).join(", "))
                });
                let mut new = vec![(name.clone(), mesh, material, animations)];
                if f.housing {
                    let stem = format!("housing_{}", face::mesh_stem(&f));
                    let mesh = files.mesh(&stem, &face::housing(&f).mesh());
                    let material = files.housing(l, &f)?;
                    new.push((housing_name(&name), mesh, material, String::new()));
                }
                for (lod, infos) in nodes.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
                    let on = old_on.as_ref().map(|(n, _)| *n).or(item.hang.as_ref());
                    let hang = on.and_then(|n| find(lod, n));
                    let hang = hang.map_or_else(|| body(mdl, lod), |i| steady(infos, i));
                    let inv = invert(&world_of(mdl, lod, hang))
                        .ok_or("the part it sits on is scaled to nothing")?;
                    for (name, mesh, material, animations) in &new {
                        children.entry((lod, hang)).or_default().push(format!(
                            "{{ name = {}, mesh = {}, materials = {{ {} }}, {animations}transf = {} }}",
                            quote(name),
                            quote(mesh),
                            quote(material),
                            mat_lua(&mat_mul(&inv, &place))
                        ));
                    }
                }
                on = Some((name, place));
            }
            if was.is_none() {
                added += 1;
            }

            // Its beam.
            match (&l.beam, old_entry) {
                (None, Some((n, _))) => remove_entry(&mut e, src, n.span.start, n.span.end),
                (None, None) => {}
                (Some(b), Some((n, t))) => {
                    let w = was.ok_or("a light of the model is missing")?;
                    let wb = w.beam.as_ref().ok_or("a light of the model has no beam")?;
                    let old_world = old_on.map_or(IDENTITY, |(_, i)| world_of(mdl, 0, i));
                    let old_local = local_of(t);
                    let mut world = mat_mul(&old_world, &old_local);
                    if w.at != l.at || wb.from != b.from || wb.aim != b.aim {
                        let back = invert(&w.beam_frame(wb)).ok_or("the light has no direction")?;
                        world = mat_mul(&mat_mul(&l.beam_frame(b), &back), &world);
                    }
                    let base = on.as_ref().map_or(old_world, |(_, m)| *m);
                    let inv = invert(&base).ok_or("the part it sits on is scaled to nothing")?;
                    let local = mat_mul(&inv, &world);
                    if local
                        .iter()
                        .zip(&old_local)
                        .any(|(a, b)| (a - b).abs() > 1e-6)
                    {
                        set_field(&mut e, src, n, "transf", &mat_lua(&local));
                    }
                    if let Some((name, _)) = on.as_ref().filter(|_| new_node) {
                        set_field(&mut e, src, n, "meshId", &quote(name));
                    }
                    let mut set = |changed: bool, k: &str, v: String| {
                        if changed {
                            set_field(&mut e, src, n, k, &v);
                        }
                    };
                    let list = format!("{{ {} }}", l.color.map(num).join(", "));
                    set(w.color != l.color, "color", list);
                    set(wb.strength != b.strength, "strength", num(b.strength));
                    set(wb.reach != b.reach, "radius", num(b.reach));
                    set(wb.cone[0] != b.cone[0], "angleMin", num(b.cone[0]));
                    set(wb.cone[1] != b.cone[1], "angleMax", num(b.cone[1]));
                    set(w.hours[0] != l.hours[0], "fromTime", num(l.hours[0]));
                    set(w.hours[1] != l.hours[1], "toTime", num(l.hours[1]));
                    if wb.inside != b.inside {
                        set(true, "mask", if b.inside { "32" } else { "0" }.into());
                        set(true, "invertMask", (!b.inside).to_string());
                    }
                    let kind = wb.kind != b.kind;
                    match b.kind {
                        BeamKind::Cone => {
                            set(kind, "type", "\"SPOT\"".into());
                            for (i, k) in ["angleMin", "angleMax"].into_iter().enumerate() {
                                let here = t.get(k).is_none() && wb.cone[i] == b.cone[i];
                                set(kind && here, k, num(b.cone[i]));
                            }
                        }
                        BeamKind::Ball => set(kind, "type", "\"POINT\"".into()),
                        BeamKind::Tube => {
                            set(kind, "type", "\"CYLINDRICAL\"".into());
                            set(kind || wb.length != b.length, "length", num(b.length));
                        }
                        BeamKind::Other => {}
                    }
                }
                (Some(b), None) => {
                    // Without a node of its own it sits on a part of the body.
                    let (name, base) = match on.clone() {
                        Some(on) => on,
                        None => {
                            let hang = item.hang.as_ref().and_then(|n| find(0, n));
                            let hang = hang.map_or_else(|| body(mdl, 0), |i| steady(&nodes[0], i));
                            let from = SourceModel { file, at, mdl };
                            let i = mesh_on(ws, &from, hang).unwrap_or(hang);
                            let name = leaf(&nodes[0][i].node_path).to_string();
                            (name, world_of(mdl, 0, i))
                        }
                    };
                    let inv = invert(&base).ok_or("the part it sits on is scaled to nothing")?;
                    let local = mat_mul(&inv, &l.beam_frame(b));
                    let node = if name.starts_with('#') { "" } else { &name };
                    sources.push(source_lua(node, &local, l, b));
                }
            }
        }
    }
    insert_children(&mut e, mdl, children)?;
    insert_lights(&mut e, mdl, &sources);
    let mut text = checked(e, src)?;

    // Take the glowing parts of removed lights out.
    let names: Vec<String> = removed
        .iter()
        .filter_map(|r| r.glow.clone())
        .flat_map(|n| [housing_name(&n), n])
        .collect();
    let m = Mdl::parse(text.clone()).map_err(|e| e.to_string())?;
    let targets: Vec<Target> = (0..lods)
        .flat_map(|lod| {
            let infos = m.nodes(lod);
            let of = |n: &String| {
                let i = m.nodes(0).iter().position(|x| leaf(&x.node_path) == n)?;
                twin(&m, 0, i, lod).filter(|i| *i < infos.len())
            };
            names
                .iter()
                .filter_map(of)
                .map(|node| Target { lod, node })
                .collect::<Vec<_>>()
        })
        .collect();
    if !targets.is_empty() {
        let c = parts::remove_parts(
            &m,
            &targets,
            RemoveOptions {
                with_children: false,
                lights_and_labels: true,
            },
        )?;
        text = c.text;
        notes.extend(c.notes);
    }

    // Lights belong in the bounding box, or they pop in at the edge of the screen.
    if let Some((mut lo, mut hi)) = mdl.bounding_box() {
        let was = (lo, hi);
        for p in points {
            for k in 0..3 {
                lo[k] = lo[k].min(((p[k] - 0.05) * 1000.0).floor() / 1000.0);
                hi[k] = hi[k].max(((p[k] + 0.05) * 1000.0).ceil() / 1000.0);
            }
        }
        if was != (lo, hi) {
            let m = Mdl::parse(text).map_err(|e| e.to_string())?;
            text = set_bounding_box(&m, lo, hi).map_err(|e| e.to_string())?;
        }
    }

    let materials: Vec<(PathBuf, String, String)> = surfaces
        .iter()
        .filter(|s| s.changed())
        .map(|s| Ok((s.file.clone(), s.src.clone(), s.text()?)))
        .collect::<Result<_, String>>()?;
    let reversible = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("transportVehicle"))
        .is_some_and(|v| is_true(v, "reversible"));
    if backwards && !reversible {
        notes.push("Some of these lights shine only when the train runs backwards, and this vehicle isn't set as reversible (Tools › Model details).".into());
    }
    let mut done = Vec::new();
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    for (n, verb) in [
        (added, "Added"),
        (changed, "Changed"),
        (removed.len(), "Removed"),
    ] {
        if n > 0 {
            done.push(format!("{verb} {}", count(n, "light")));
        }
    }
    if !materials.is_empty() {
        done.push(format!(
            "Changed what lights {}",
            count(materials.len(), "material")
        ));
    }
    Ok(Plan {
        text,
        files: files.new,
        materials,
        what: done.join(". "),
        notes,
    })
}

/// Give a node this pair of events instead of the ones that switch it now.
fn set_events(e: &mut Edits, mdl: &Mdl, node: &crate::lua::Node, event: Option<&str>) {
    let src = &mdl.file.src;
    let mut all: Vec<String> = node
        .as_table()
        .and_then(|t| t.get_table("animations"))
        .into_iter()
        .flat_map(|a| a.named())
        .filter(|(k, _)| !is_switch(k))
        .map(|(k, v)| format!("{k} = {}", mdl.file.text(v.span)))
        .collect();
    all.extend(event.into_iter().flat_map(animations_lua));
    if all.is_empty() {
        remove_field(e, src, node, "animations");
    } else {
        set_field(
            e,
            src,
            node,
            "animations",
            &format!("{{ {} }}", all.join(", ")),
        );
    }
}

/// The mesh with a lamp's picture laid on each loose piece of it. `seen` takes its
/// corners to a space where the lamp shines along +X.
fn relaid(
    ws: &Workspace,
    file: &Path,
    at: &Resolved,
    mesh: &str,
    seen: &[f64; 16],
) -> Result<RawMesh, String> {
    let p = find_ref(ws, file, Some(at), mesh)?;
    let blob = std::fs::read(msh::blob_path(&p.to_string_lossy())).map_err(|e| e.to_string())?;
    let mut m = RawMesh::read(&read_text(&p)?, &blob)?;
    let pos = m
        .attr("position")
        .ok_or("the light's mesh has no corners")?;
    let corners: Vec<Vec<[f32; 3]>> = m
        .submeshes
        .iter()
        .map(|s| {
            let ix = s.indices.iter().find(|(n, _)| n == "position");
            ix.into_iter()
                .flat_map(|(_, ix)| ix)
                .map(|i| {
                    let i = *i as usize * pos.num_comp;
                    [pos.data[i], pos.data[i + 1], pos.data[i + 2]]
                })
                .collect()
        })
        .collect();
    // All at once, so that a lens split between two materials keeps one picture.
    let uvs = laid(&corners.concat(), seen);
    if m.attr("uv0").is_none() {
        m.attrs.push(crate::msh::RawAttr::new("uv0", 2));
    }
    let mut lists = Vec::new();
    let uv = m.attr_mut("uv0").ok_or("the light's mesh has no uv0")?;
    uv.data.clear();
    let mut next = uvs.iter();
    for c in &corners {
        lists.push(
            next.by_ref()
                .take(c.len())
                .map(|q| uv.push(q))
                .collect::<Vec<u32>>(),
        );
    }
    for (s, list) in m.submeshes.iter_mut().zip(lists) {
        match s.indices.iter_mut().find(|(n, _)| n == "uv0") {
            Some((_, l)) => *l = list,
            None => s.indices.push(("uv0".into(), list)),
        }
    }
    m.check()?;
    Ok(m)
}
