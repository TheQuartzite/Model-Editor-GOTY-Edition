//! What a vehicle carries, and how its load shows.

use super::value::V;

/// One way to load a compartment.
#[derive(Debug, Clone, Default)]
pub struct Load {
    pub entries: Vec<V>,
    /// Numbers of the nodes hidden with it.
    pub hidden: Vec<usize>,
}

/// The compartments of a vehicle, each with the ways it can be loaded. The old games
/// wrote them in three layouts.
pub fn loads(transport: &V) -> Vec<Vec<Load>> {
    let one = |v: &V| -> Load {
        match v.get("cargoEntries") {
            Some(e) => Load {
                entries: e.list().to_vec(),
                hidden: v
                    .get("toHide")
                    .map(V::list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(V::index)
                    .collect(),
            },
            None => Load {
                entries: v
                    .list()
                    .iter()
                    .filter(|e| matches!(e, V::Map(_)))
                    .cloned()
                    .collect(),
                hidden: Vec::new(),
            },
        }
    };
    let list = |key: &str| transport.get(key).map(V::list).unwrap_or_default();
    let newest = list("compartmentsList");
    if !newest.is_empty() {
        return newest
            .iter()
            .map(|c| {
                let configs = c.get("loadConfigs").map(V::list).unwrap_or_default();
                configs.iter().map(one).collect()
            })
            .collect();
    }
    let older = list("compartments");
    if !older.is_empty() {
        return older
            .iter()
            .map(|c| c.list().iter().map(one).collect())
            .collect();
    }
    // TPF1: the vehicle carries any one of these.
    let oldest = list("capacities");
    if oldest.is_empty() {
        return Vec::new();
    }
    vec![oldest
        .iter()
        .map(|e| Load {
            entries: vec![e.clone()],
            hidden: Vec::new(),
        })
        .collect()]
}

/// Cargo types that have another name in TPF3.
const RENAMED: &[(&str, &[&str])] = &[
    ("CRUDE", &["crude_oil"]),
    ("OIL", &["crude_oil"]),
    ("CONSTRUCTION_MATERIALS", &["bricks", "cement"]),
    ("FOOD", &["tinned_food"]),
    ("ALCOHOL", &["beverages"]),
    ("LIMESTONE", &["stone"]),
    ("FERTILIZERS", &["fertilizer"]),
    ("CHEMICAL", &["chemicals"]),
    ("CARS", &["vehicles"]),
];

/// The cargo types of TPF3. (The names are from the TpF2-TpF3-Vehicle-Converter,
/// github.com/kozutti, MIT.)
const CARGOS: &[&str] = &[
    "beverages",
    "books",
    "bricks",
    "cement",
    "chemicals",
    "clay",
    "clothes",
    "coal",
    "crude_oil",
    "dyes",
    "fabric",
    "fertilizer",
    "fish",
    "fuel",
    "furniture",
    "glass",
    "grain",
    "iron_ore",
    "logs",
    "machines",
    "meat",
    "paper",
    "planks",
    "plastic",
    "rubber",
    "sand",
    "sawdust",
    "sheet_metal",
    "steel",
    "stone",
    "tinned_food",
    "tires",
    "tools",
    "vegetables",
    "vehicles",
    "wool",
];

/// `cargoTypeSet` for an old cargo type, and whether TPF3 has that cargo.
pub fn type_set(old: &str) -> (V, bool) {
    let class = |c: &str| (V::List(vec![]), V::List(vec![V::s(c)]), true);
    let name = old.to_uppercase();
    let types = |names: &[&str]| {
        let v = names
            .iter()
            .map(|n| V::Str(format!("::/cargos/{n}/{n}.cargo")))
            .collect();
        (V::List(v), V::List(vec![]), true)
    };
    let lower = name.to_lowercase();
    let (types, classes, known) = match name.as_str() {
        "PASSENGERS" => class("PASSENGERS"),
        "GOODS" => class("GOODS"),
        n => match RENAMED.iter().find(|(old, _)| *old == n) {
            Some((_, new)) => types(new),
            None if CARGOS.contains(&lower.as_str()) => types(&[&lower]),
            None => {
                let (t, c, _) = class("UNIVERSAL");
                (t, c, false)
            }
        },
    };
    let set = V::map([
        ("cargoClassesExcluded", V::List(vec![])),
        ("cargoClassesIncluded", classes),
        ("cargoTypesExcluded", V::List(vec![])),
        ("cargoTypesIncluded", types),
    ]);
    (set, known)
}

/// TPF3's pictures of heaps, with their length and width in metres. (From the wiki.)
const HEAPS: &[(&str, f64, f64)] = &[
    ("RECT_3x2_2", 3.0, 2.2),
    ("RECT_5x1_8", 5.0, 1.8),
    ("RECT_5x2_5", 5.0, 2.5),
    ("RECT_6x2_2", 6.0, 2.2),
    ("RECT_7_45x1_35", 7.45, 1.35),
    ("RECT_7x1_8", 7.0, 1.8),
    ("RECT_9_5x3_6", 9.5, 3.6),
    ("RECT_11x2_5", 11.0, 2.5),
    ("RECT_12_4x1_75", 12.4, 1.75),
    ("RECT_15x5", 15.0, 5.0),
];

/// The heap that has to be stretched the least to fill `length` by `width`.
pub fn heap_for(length: f64, width: f64) -> &'static str {
    let off = |have: f64, want: f64| (have / want.max(0.01)).ln().abs();
    HEAPS
        .iter()
        .min_by(|a, b| {
            let by = |h: &(&str, f64, f64)| off(h.1, length) + off(h.2, width);
            by(a).total_cmp(&by(b))
        })
        .map_or("RECT_7x1_8", |h| h.0)
}

/// An old `cargoBay` for TPF3's `loadIndicator`. `node` names a node by its number.
pub fn bay(old: &V, node: impl Fn(usize) -> Option<String>) -> Option<V> {
    let corner = |k: &str| Some(old.get(k)?.numbers()).filter(|n| n.len() == 3);
    let (lo, hi) = (corner("bbMin")?, corner("bbMax")?);
    let level = old.get("type").and_then(V::text) == Some("LEVEL");
    let format = match old.get("cargoFormat").and_then(V::text) {
        Some(f) if !f.is_empty() => f.to_string(),
        _ if level => heap_for(hi[0] - lo[0], hi[1] - lo[1]).to_string(),
        _ => "SMALL".to_string(),
    };
    let on = match old.get("childId") {
        Some(v) => v
            .index()
            .and_then(node)
            .or_else(|| v.text().filter(|t| !t.is_empty()).map(String::from)),
        None => None,
    };
    let policy = old.get("sizePolicy").and_then(V::text).unwrap_or(if level {
        "STRETCH"
    } else {
        "BEST_FIT"
    });
    Some(V::map([
        ("bbMin", V::nums(&lo)),
        ("bbMax", V::nums(&hi)),
        ("cargoFormats", V::List(vec![V::Str(format)])),
        ("childId", V::Str(on.unwrap_or_else(|| "RootNode".into()))),
        (
            "gridSize",
            old.get("gridSize").cloned().unwrap_or(V::List(vec![])),
        ),
        ("sizePolicy", V::s(policy)),
        ("type", V::s(if level { "LEVEL" } else { "DISCRETE" })),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_layouts() {
        let e = |t: &str| V::map([("type", V::s(t)), ("capacity", V::Num(8.0))]);
        let old = V::map([("capacities", V::List(vec![e("COAL"), e("STONE")]))]);
        assert_eq!((loads(&old).len(), loads(&old)[0].len()), (1, 2));
        let nested = V::map([(
            "compartments",
            V::List(vec![V::List(vec![
                V::List(vec![e("COAL")]),
                V::List(vec![e("GRAIN")]),
            ])]),
        )]);
        assert_eq!(
            loads(&nested)[0][1].entries[0].get("type"),
            Some(&V::s("GRAIN"))
        );
        let new = V::map([(
            "compartmentsList",
            V::List(vec![V::map([(
                "loadConfigs",
                V::List(vec![V::map([
                    ("cargoEntries", V::List(vec![e("PASSENGERS")])),
                    ("toHide", V::nums(&[3.0])),
                ])]),
            )])]),
        )]);
        assert_eq!(loads(&new)[0][0].hidden, [3]);
        assert!(loads(&V::Nil).is_empty());
    }

    #[test]
    fn cargo_names() {
        let first = |t: &str| {
            let (s, known) = type_set(t);
            let types = s.get("cargoTypesIncluded").unwrap().list().to_vec();
            (
                types,
                s.get("cargoClassesIncluded").unwrap().list().to_vec(),
                known,
            )
        };
        assert_eq!(first("COAL").0, [V::s("::/cargos/coal/coal.cargo")]);
        assert_eq!(first("CONSTRUCTION_MATERIALS").0.len(), 2);
        assert_eq!(first("PASSENGERS").1, [V::s("PASSENGERS")]);
        assert_eq!(first("SLAG").1, [V::s("UNIVERSAL")]);
        assert!(!first("SLAG").2);
        for (_, new) in RENAMED {
            assert!(new.iter().all(|n| CARGOS.contains(n)));
        }
    }

    #[test]
    fn a_bay_without_a_format_gets_the_nearest_heap() {
        let old = V::map([
            ("bbMin", V::nums(&[-2.4, -1.2, 1.18])),
            ("bbMax", V::nums(&[2.4, 1.2, 1.62])),
            ("cargoFormat", V::s("")),
            ("childId", V::Num(0.0)),
            ("type", V::s("LEVEL")),
        ]);
        let new = bay(&old, |i| (i == 0).then(|| "RootNode".to_string())).unwrap();
        assert_eq!(
            new.get("cargoFormats"),
            Some(&V::List(vec![V::s("RECT_5x2_5")]))
        );
        assert_eq!(new.get("childId"), Some(&V::s("RootNode")));
        assert!(bay(&V::Nil, |_| None).is_none());
    }
}
