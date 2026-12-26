//! What a part of a vehicle is, in plain words, so that a long list of node and
//! material names can be shown in groups.
//!
//! There is nothing in the format that says so. Bogies and wheels are known from the
//! metadata, and doors from the events they open with. The others go by the words in the part's name, then in the names of what
//! it is attached to, then in its material's name. What is left and runs along most of
//! the vehicle is the body.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Body,
    Cab,
    Doors,
    Windows,
    Roof,
    Underframe,
    Bogies,
    Couplers,
    Lamps,
    Signs,
    Interior,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Body => "Body",
            Kind::Cab => "Cab",
            Kind::Doors => "Doors",
            Kind::Windows => "Windows",
            Kind::Roof => "Roof",
            Kind::Underframe => "Underframe",
            Kind::Bogies => "Bogies and wheels",
            Kind::Couplers => "Couplers and gangways",
            Kind::Lamps => "Lamps",
            Kind::Signs => "Signs and decals",
            Kind::Interior => "Interior",
            Kind::Other => "Everything else",
        }
    }
}

const FURNITURE: &[&str] = &[
    "seat",
    "seats",
    "sit",
    "sits",
    "leg",
    "legs",
    "floor",
    "ceiling",
    "rack",
    "racks",
    "handrail",
    "handrails",
    "vestibule",
    "controls",
    "desk",
    "dashboard",
    "table",
    "tables",
    "luggage",
    "driver",
    "crew",
    "passenger",
    "stopper",
];

/// Words that tell a part's kind. The first line with a word of the name decides, so
/// that a cab door is a door and an interior lamp belongs to the interior.
const WORDS: &[(Kind, &[&str])] = &[
    (Kind::Interior, &["interior", "inside", "inner", "int"]),
    (Kind::Doors, &["door", "doors", "tuer", "tueren", "porte"]),
    (Kind::Interior, FURNITURE),
    (
        Kind::Lamps,
        &[
            "light",
            "lights",
            "lamp",
            "lamps",
            "headlight",
            "headlights",
            "taillight",
            "taillights",
            "headlamp",
            "headlamps",
            "marker",
            "led",
            "bulb",
        ],
    ),
    (
        Kind::Windows,
        &[
            "window",
            "windows",
            "windscreen",
            "windshield",
            "glass",
            "glas",
            "glazing",
            "fenster",
            "pane",
            "wd",
            "wiper",
            "wipers",
        ],
    ),
    (
        Kind::Signs,
        &[
            "decal",
            "decals",
            "sign",
            "signs",
            "destination",
            "logo",
            "number",
            "numbers",
            "label",
            "labels",
            "plate",
            "nameplate",
            "lettering",
            "sticker",
        ],
    ),
    (
        Kind::Couplers,
        &[
            "coupler",
            "couplers",
            "coupling",
            "couplings",
            "buffer",
            "buffers",
            "gangway",
            "gangways",
            "hose",
            "hoses",
            "kupplung",
            "puffer",
            "corridor",
            "bellows",
            "hook",
            "drawgear",
        ],
    ),
    (
        Kind::Roof,
        &[
            "roof",
            "vent",
            "vents",
            "gutter",
            "gutters",
            "pantograph",
            "panto",
            "horn",
            "horns",
            "aerial",
            "exhaust",
            "chimney",
            "dach",
        ],
    ),
    (
        Kind::Underframe,
        &[
            "under",
            "underframe",
            "undercarriage",
            "bottom",
            "frame",
            "chassis",
            "pipe",
            "pipes",
            "battery",
            "batteries",
            "tank",
            "tanks",
            "container",
            "containers",
            "barrel",
            "barrels",
            "brake",
            "brakes",
            "step",
            "steps",
            "ladder",
            "ladders",
            "bracket",
            "brackets",
        ],
    ),
    (Kind::Cab, &["cab", "cabin", "nose", "front"]),
    (
        Kind::Body,
        &[
            "body",
            "shell",
            "carbody",
            "bodyshell",
            "side",
            "sides",
            "livery",
            "hull",
            "kasten",
            "wall",
        ],
    ),
];

/// The words of a name: divided at anything but letters, and where a capital follows
/// a small letter.
fn words(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut small = false;
    for c in name.chars() {
        if !c.is_alphabetic() || (small && c.is_uppercase()) {
            out.push(String::new());
        }
        if c.is_alphabetic() {
            out.last_mut().expect("one").extend(c.to_lowercase());
        }
        small = c.is_lowercase();
    }
    out.retain(|w| !w.is_empty());
    out
}

fn by_words(name: &str) -> Option<Kind> {
    let have = words(name);
    WORDS
        .iter()
        .find(|(_, w)| have.iter().any(|h| w.contains(&h.as_str())))
        .map(|(k, _)| *k)
}

/// Something loose in the passenger space, such as a seat, rather than its lining.
pub(crate) fn is_furniture(name: &str) -> bool {
    words(name).iter().any(|h| FURNITURE.contains(&h.as_str()))
}

/// Named after a window, whatever else its name says.
pub(crate) fn is_window(name: &str) -> bool {
    let named = |w: &String| {
        let mut all = WORDS.iter().filter(|(k, _)| *k == Kind::Windows);
        all.any(|(_, l)| l.contains(&w.as_str()) && !w.starts_with("wiper"))
    };
    words(name).iter().any(named) && !is_furniture(name)
}

/// A part's name in plain words: without its number and what kind of node it is.
/// Parts of the same make come out the same.
pub fn plain(name: &str) -> String {
    let mut w: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect();
    let is = |w: &String, all: &[&str]| all.contains(&w.to_ascii_lowercase().as_str());
    while w.len() > 1 && is(&w[0], &["msh", "grp", "mesh", "node", "obj", "lod"]) {
        w.remove(0);
    }
    while w.len() > 1 && w.last().is_some_and(|l| is(l, &["lod", "msh", "mesh"])) {
        w.pop();
    }
    let s = w.join(" ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => name.to_string(),
    }
}

/// What every node of a LOD is, for those that draw something and those that only
/// hold others.
pub fn of_nodes(mdl: &Mdl, lod: usize, list: &[NodeMesh]) -> Vec<Kind> {
    let gear = running_gear(mdl, lod, list);
    let nodes = mdl.nodes(lod);
    let mut out = vec![Kind::Other; nodes.len()];
    let bounds = Region::round(list.iter().flat_map(|m| m.corners()).flatten());
    let long = bounds.map_or(0.0, |b| b.hi[0] - b.lo[0]);
    for i in 0..nodes.len() {
        if gear[i] {
            out[i] = Kind::Bogies;
            continue;
        }
        let mut at = nodes[i].parent.map(|_| i);
        let mut found = None;
        while let Some(n) = at.filter(|_| found.is_none()) {
            // The one at the top stands for the whole vehicle.
            at = nodes[n].parent.filter(|p| nodes[*p].parent.is_some());
            // What opens and closes with the doors is one, whatever it's called.
            let opens = |(event, _): &(String, _)| event.contains("_doors");
            found = by_words(leaf(&nodes[n].node_path));
            if nodes[n].animations.iter().any(opens) {
                found = Some(Kind::Doors);
            }
        }
        out[i] = found.unwrap_or(Kind::Other);
    }
    for m in list.iter().filter(|_| long > 0.0) {
        if out[m.node] != Kind::Other {
            continue;
        }
        let of_material = m.materials.iter().find_map(|m| {
            by_words(leaf(m)).filter(|k| matches!(k, Kind::Windows | Kind::Signs | Kind::Lamps))
        });
        let along = Region::round(m.corners().iter().flatten()).map_or(0.0, |r| r.hi[0] - r.lo[0]);
        out[m.node] = match of_material {
            Some(k) => k,
            None if along > long * 0.6 => Kind::Body,
            None => Kind::Other,
        };
    }
    out
}

/// What each part is, for the lists of a [`CutModel`].
pub fn of_parts(mdl: &Mdl, model: &CutModel) -> BTreeMap<PartKey, Kind> {
    let mut out = BTreeMap::new();
    for (lod, list) in model.lods.iter().enumerate() {
        let kinds = of_nodes(mdl, lod, list);
        for m in list {
            for s in 0..m.raw.submeshes.len() {
                // The closest view knows best.
                out.entry(m.key(s)).or_insert(kinds[m.node]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_what_a_part_is() {
        for (name, kind) in [
            ("MSH_cab_door_handle_001_1", Kind::Doors),
            ("MSH_old_seat_small_38", Kind::Interior),
            ("MSH_interior_lights_2", Kind::Interior),
            ("MSH_front_lights_1", Kind::Lamps),
            ("MSH_dms_body_1", Kind::Body),
            ("frontWindow", Kind::Windows),
            ("MSH_under_containers_1", Kind::Underframe),
            ("MSH_front_details_1", Kind::Cab),
            ("gangway_rubber", Kind::Couplers),
        ] {
            assert_eq!(by_words(name), Some(kind), "{name}");
        }
        assert_eq!(by_words("MSH_rod_1"), None);
        assert_eq!(plain("MSH_old_seat_small_38"), "Old seat small");
        assert_eq!(plain("MSH_p_door_lsrd_f_009_1"), "P door lsrd f");
        assert_eq!(plain("12"), "12");
    }
}
