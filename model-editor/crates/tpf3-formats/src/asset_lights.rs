//! Parked copies of a vehicle with chosen lights lit, for the asset menus.
//!
//! In a train, the game shows and hides lights as it goes: a node with the
//! animation `front_forward_parts_on` is lit on the first vehicle while the train
//! runs forwards, `back_forward_parts_on` on the last one, and a door light moves
//! with the doors. Nothing sends those events to a model that is only placed, so a
//! copy is written that has the wanted lights fixed as lit and the others left out.
//! It shares every mesh, material and texture with the original.

use std::collections::BTreeSet;

use crate::anim::{parse_ani, AnimSource, Track};
use crate::lua::{string_tokens, Edits};
use crate::mdl::{mat_mul, Mdl, NodeInfo, IDENTITY};
use crate::mdl_edit::{lod_node_tables, remove_field, set_node_transf};
use crate::mdl_tree::{self, keys};
use crate::parts::{leaf, remove_parts, RemoveOptions, Target};
use crate::path::{rebase_for_copy, ResPath, Resolved};
use crate::workspace::{Location, Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    HeadFront,
    HeadRear,
    TailFront,
    TailRear,
    /// Lit while the doors are open or unlocked (bodyside indicator lights).
    Doors,
    Brake,
    Indicator,
    /// Lit all the time.
    Always,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::HeadFront => "Head light, front end",
            Kind::HeadRear => "Head light, rear end",
            Kind::TailFront => "Tail light, front end",
            Kind::TailRear => "Tail light, rear end",
            Kind::Doors => "Door light (BIL)",
            Kind::Brake => "Brake light",
            Kind::Indicator => "Indicator",
            Kind::Always => "Always lit",
        }
    }

    /// The editor before 0.5.44 gave lamps it copied to a vehicle's other end the
    /// events of the wrong colour: white ones those of tail lights, and the other
    /// way round. The lamp's name and material tell.
    fn corrected(self, words: &str) -> Kind {
        let w = words.to_ascii_lowercase();
        let any = |list: &[&str]| list.iter().any(|k| w.contains(k));
        let white = any(&["headlight", "head_light", "white"]);
        let red = any(&["taillight", "tail_light", "red.", "_red"]);
        match self {
            Kind::TailFront if white && !red => Kind::HeadRear,
            Kind::TailRear if white && !red => Kind::HeadFront,
            Kind::HeadFront if red && !white => Kind::TailRear,
            Kind::HeadRear if red && !white => Kind::TailFront,
            k => k,
        }
    }

    /// The kind that an animation's event stands for.
    fn of_event(event: &str) -> Option<Kind> {
        Some(match event {
            "front_forward_parts_on" => Kind::HeadFront,
            "front_backward_parts_on" => Kind::HeadRear,
            "back_forward_parts_on" => Kind::TailRear,
            "back_backward_parts_on" => Kind::TailFront,
            "brake_lights_on" => Kind::Brake,
            "blink_lights_left_on" | "blink_lights_right_on" => Kind::Indicator,
            _ => return None,
        })
    }
}

/// A light of a vehicle. Nodes of the same name (one per level of detail, say)
/// are one light.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    pub name: String,
    pub kind: Kind,
}

/// A light node: its place among the nodes of its level of detail, and the event
/// that lights it.
struct Spot {
    lod: usize,
    index: usize,
    light: Light,
    event: Option<String>,
}

fn sounds_like_a_light(words: &str) -> bool {
    let w = words.to_ascii_lowercase();
    ["light", "lamp", "indicator", "emissive"]
        .iter()
        .any(|k| w.contains(k))
        || w.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|p| p.trim_end_matches(|c: char| c.is_ascii_digit()) == "bil")
}

fn spots(mdl: &Mdl) -> Vec<Spot> {
    let beams: BTreeSet<&str> = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("lightSourceList")?.get_table("lights"))
        .into_iter()
        .flat_map(|l| l.array())
        .filter_map(|l| l.as_table()?.get_str("meshId"))
        .collect();
    let mut out = Vec::new();
    for lod in 0..mdl.lods().len() {
        let placed = mdl.placed_nodes(lod);
        for (index, n) in mdl.nodes(lod).iter().enumerate() {
            let drawn = placed.iter().find(|p| p.node == index);
            let name = leaf(&n.node_path);
            let words = drawn.map_or(name.to_string(), |p| {
                format!("{name} {} {}", p.mesh, p.materials.join(" "))
            });
            let by_event = n
                .animations
                .iter()
                .find_map(|(e, _)| Some((Kind::of_event(e)?, e.clone())));
            let doors = n
                .animations
                .iter()
                .find(|(e, _)| matches!(e.as_str(), "open_doors_left" | "open_doors_right"));
            let (kind, event) = match (by_event, doors) {
                (Some((k, e)), _) => (k.corrected(&words), Some(e)),
                (None, Some((e, _))) if sounds_like_a_light(&words) => {
                    (Kind::Doors, Some(e.clone()))
                }
                (None, None)
                    if drawn.is_some_and(|p| {
                        // A beam may also hang on the body, which has to stay.
                        (beams.contains(name) && sounds_like_a_light(name))
                            || p.materials.iter().any(|m| {
                                ["emissive", "lamp_white", "lamp_red"]
                                    .iter()
                                    .any(|k| m.contains(k))
                            })
                    }) =>
                {
                    (Kind::Always, None)
                }
                _ => continue,
            };
            out.push(Spot {
                lod,
                index,
                light: Light {
                    name: name.to_string(),
                    kind,
                },
                event,
            });
        }
    }
    out
}

/// The lights of a model that can be lit or left out one by one.
pub fn lights(mdl: &Mdl) -> Vec<Light> {
    let mut out: Vec<Light> = Vec::new();
    for s in spots(mdl) {
        if !out.iter().any(|l| l.name == s.light.name) {
            out.push(s.light);
        }
    }
    out.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
    out
}

/// Names of the lights of any of `kinds`.
pub fn of_kinds(lights: &[Light], kinds: &[Kind]) -> BTreeSet<String> {
    lights
        .iter()
        .filter(|l| kinds.contains(&l.kind))
        .map(|l| l.name.clone())
        .collect()
}

/// Metadata that makes a model a working vehicle. A copy that kept it would be for
/// sale in the Vehicle Store, smoke, and so on.
const WORKING: &[&str] = &[
    "transportVehicle",
    "landVehicle",
    "railVehicle",
    "roadVehicle",
    "waterVehicle",
    "airVehicle",
    "transformatorConfig",
    "seatProvider",
    "soundConfig",
    "particleSystem",
    "loadIndicator",
    "cameraConfig",
    "emissions",
    "maintenance",
    "cost",
];

const FILES: &[&str] = &[
    ".mtl", ".msh", ".mdl", ".ani", ".tga", ".dds", ".trf", ".lua", ".tl",
];

/// The pose that `event` ends in, on top of the node's own place. `None` if the
/// animation can't be read here.
fn end_pose(ws: &Workspace, from: &Resolved, n: &NodeInfo, event: &str) -> Option<[f64; 16]> {
    let (_, a) = n.animations.iter().find(|(e, _)| e == event)?;
    let keys = match a {
        AnimSource::File { id, .. } => {
            let r = ResPath::parse(id)
                .ok()?
                .resolve(&from.content_path, &from.scope);
            let Location::Found(f) = ws.locate(&r) else {
                return None;
            };
            Some(parse_ani(&std::fs::read_to_string(f).ok()?).ok()?)
        }
        _ => None,
    };
    let t = Track::new(a, keys)?;
    Some(t.sample(t.duration()))
}

/// A lit copy of the model at `from`, to be saved in any folder of the open mod,
/// and what the person should know about it.
pub fn lit_copy(
    ws: &Workspace,
    from: &Resolved,
    src: &str,
    lit: &BTreeSet<String>,
) -> Result<(String, Vec<String>), String> {
    // Paths first: the copy lives in another folder.
    let mut e = Edits::new();
    for s in string_tokens(src).map_err(|e| e.to_string())? {
        let lower = s.text.to_ascii_lowercase();
        if !FILES.iter().any(|x| lower.ends_with(x)) {
            continue;
        }
        if s.joined {
            return Err(format!(
                "it puts the path \"{}\" together in code, so a copy wouldn't find its files",
                s.text
            ));
        }
        let new = rebase_for_copy(&s.text, &from.content_path, &from.scope)
            .map_err(|e| format!("the path \"{}\" can't be read: {e}", s.text))?;
        if new != s.text {
            e.replace_string(s.span, &new);
        }
    }
    let mut text = e.apply(src).map_err(|e| e.to_string())?;
    for k in WORKING {
        text = mdl_tree::set_at(&text, &keys(&format!("metadata.{k}")), None)?;
    }

    let parse = |t: &str| Mdl::parse(t).map_err(|e| e.to_string());
    let mdl = parse(&text)?;
    let dark: Vec<Target> = spots(&mdl)
        .iter()
        .filter(|s| !lit.contains(&s.light.name))
        .map(|s| Target {
            lod: s.lod,
            node: s.index,
        })
        .collect();
    if !dark.is_empty() {
        let opts = RemoveOptions {
            with_children: true,
            lights_and_labels: true,
        };
        text = remove_parts(&mdl, &dark, opts)?.text;
    }

    let mdl = parse(&text)?;
    let mut e = Edits::new();
    let mut unread = BTreeSet::new();
    let mut moved = Vec::new();
    for s in spots(&mdl) {
        let Some(event) = &s.event else { continue };
        let nodes = mdl.nodes(s.lod);
        let tables = lod_node_tables(&mdl, s.lod);
        let (n, table) = (&nodes[s.index], tables[s.index]);
        remove_field(&mut e, &text, table, "animations");
        match end_pose(ws, from, n, event) {
            None => {
                unread.insert(s.light.name);
            }
            Some(p) if p.iter().zip(IDENTITY).all(|(a, b)| (a - b).abs() < 1e-6) => {}
            Some(p) => moved.push((s.lod, s.index, mat_mul(&n.local, &p))),
        }
    }
    let mut out = e.apply(&text).map_err(|e| e.to_string())?;
    for (lod, index, m) in moved {
        out = set_node_transf(&parse(&out)?, lod, index, &m).map_err(|e| e.to_string())?;
    }
    parse(&out)?;
    let notes = if unread.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "The animation that switches {} couldn't be read, so it stands where the model puts it",
            unread.into_iter().collect::<Vec<_>>().join(", ")
        )]
    };
    Ok((out, notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::Scope;

    const UNIT: &str = r#"function data()
return {
	version = 2,
	lods = { { node = { name = "RootNode", children = {
		{ name = "body", mesh = "msh/body.msh", materials = { "mat/body.mtl" } },
		{ name = "door", mesh = "msh/door.msh", materials = { "mat/body.mtl" }, animations = { open_doors_left = { type = "FILE_REF", params = { id = "ani/d.ani" } } } },
		{ name = "head_x", mesh = "msh/l.msh", materials = { "mat/headlights.mtl" }, transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 9, 0, 1, 1 },
			animations = { front_forward_parts_on = { type = "FILE_REF", params = { id = "ani/on.ani" } }, front_forward_parts_off = { type = "FILE_REF", params = { id = "ani/off.ani" } } } },
		{ name = "tail_x", mesh = "msh/l.msh", materials = { "mat/red.mtl" }, animations = { back_forward_parts_on = { type = "FILE_REF", params = { id = "ani/on.ani" } } } },
		{ name = "bil_1", mesh = "msh/l.msh", materials = { "mat/orange.mtl" }, animations = { open_doors_left = { type = "KEYFRAME", params = { origin = { 0, 0, 0 }, keyframes = { { time = 0, rot = { 0, 0, 0 }, transl = { 0, 0, 0 } }, { time = 100, rot = { 0, 0, 0 }, transl = { 0, 0.1, 0 } } } } } } },
	}, transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, } }, visibleFrom = 0, visibleTo = 800 } },
	metadata = {
		description = { name = _("Unit") },
		transportVehicle = { carrier = "RAIL" },
		railVehicle = { },
		lightSourceList = { lights = { { meshId = "head_x", type = "SPOT" }, { meshId = "tail_x", type = "SPOT" } } },
	},
}
end
"#;

    #[test]
    fn lamps_with_the_wrong_events_are_known_by_their_colour() {
        let wrong = UNIT
            .replace("front_forward_parts", "back_backward_parts")
            .replace("name = \"tail_x\"", "name = \"taillight\"");
        let all = lights(&Mdl::parse(wrong).unwrap());
        assert_eq!(all[0].kind, Kind::HeadRear);
        assert_eq!(all[1].kind, Kind::TailRear);
    }

    #[test]
    fn makes_dead_and_live_copies() {
        let d = tempfile::tempdir().unwrap();
        let ani = d.path().join("content/vehicle/ani/on.ani");
        std::fs::create_dir_all(ani.parent().unwrap()).unwrap();
        std::fs::write(&ani, "function data() return { times = { 0, 1 }, transfs = { { 0.01,0,0,0, 0,0.01,0,0, 0,0,0.01,0, 0,0,0,1 }, { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0.5,0,0,1 } } } end").unwrap();
        let ws = Workspace::new(d.path());
        let from = Resolved {
            scope: Scope::Current,
            content_path: "vehicle/unit.mdl".into(),
        };
        let all = lights(&Mdl::parse(UNIT).unwrap());
        assert_eq!(
            all.iter()
                .map(|l| (l.name.as_str(), l.kind))
                .collect::<Vec<_>>(),
            [
                ("head_x", Kind::HeadFront),
                ("tail_x", Kind::TailRear),
                ("bil_1", Kind::Doors)
            ],
            "the door itself is no light"
        );

        let (dead, notes) = lit_copy(&ws, &from, UNIT, &of_kinds(&all, &[Kind::TailRear])).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert!(
            !dead.contains("head_x") && !dead.contains("bil_1"),
            "{dead}"
        );
        assert!(!dead.contains("transportVehicle") && !dead.contains("railVehicle"));
        assert!(!dead.contains("back_forward_parts_on") && dead.contains("open_doors_left"));
        assert!(dead.contains("\"/vehicle/msh/body.msh\""));
        assert_eq!(dead.matches("meshId").count(), 1);

        let (live, _) = lit_copy(
            &ws,
            &from,
            UNIT,
            &of_kinds(&all, &[Kind::HeadFront, Kind::Doors]),
        )
        .unwrap();
        assert!(!live.contains("tail_x"));
        let m = Mdl::parse(live).unwrap();
        let at = |name: &str| {
            let n = m.nodes(0);
            n.iter()
                .find(|n| leaf(&n.node_path) == name)
                .map(|n| [n.local[0], n.local[12], n.local[13]])
        };
        assert_eq!(at("head_x"), Some([1.0, 9.5, 0.0]), "as when it's on");
        assert_eq!(at("bil_1"), Some([1.0, 0.0, 0.1]));

        // Without the animation's file, the light stays and the person is told.
        std::fs::remove_file(ani).unwrap();
        let (_, notes) = lit_copy(&ws, &from, UNIT, &of_kinds(&all, &[Kind::TailRear])).unwrap();
        assert_eq!(notes.len(), 1);
    }
}
