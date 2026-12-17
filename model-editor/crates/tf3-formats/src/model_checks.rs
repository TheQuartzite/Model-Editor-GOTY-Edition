//! Checks on one `.mdl` that need nothing but the file itself: the vehicle
//! metadata rules from the official TF3 docs (Model editor → validation
//! messages, Models and assets, Vehicles).
//!
//! Every check skips values it can't read (helper calls, maths), because the
//! game evaluates those and we don't.

use std::collections::{BTreeMap, BTreeSet};

use crate::lua::{line_col, Node, Span, Table, Value};
use crate::mdl::{mat_mul, Mdl, IDENTITY};
use crate::validate::Severity;

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub severity: Severity,
    pub line: Option<usize>,
    pub message: String,
    pub hint: Option<String>,
}

struct Out<'a> {
    src: &'a str,
    list: Vec<Finding>,
}

impl Out<'_> {
    fn push(
        &mut self,
        severity: Severity,
        span: Option<Span>,
        message: String,
        hint: Option<&str>,
    ) {
        self.list.push(Finding {
            severity,
            line: span.map(|s| line_col(self.src, s.start).0),
            message,
            hint: hint.map(str::to_string),
        });
    }
}

/// Run every metadata check on `mdl` (whose text is `src`).
pub fn check_model(mdl: &Mdl, src: &str) -> Vec<Finding> {
    let mut out = Out {
        src,
        list: Vec::new(),
    };
    let lods = mdl.lods().len();
    let names = node_names(mdl);
    check_unique_names(mdl, &mut out);
    let Some(meta) = mdl.table().get_table("metadata") else {
        return out.list;
    };
    check_fake_bogies(meta, lods, &mut out);
    let seats = check_seats(meta, &names, &mut out);
    let indicators = check_load_indicator(meta, &names, &mut out);
    check_transport_vehicle(meta, seats, indicators.as_ref(), &mut out);
    check_labels(meta, &names, &mut out);
    check_lights_in_box(mdl, meta, &mut out);
    out.list
}

/// Every node name written in the file (any LOD). Unnamed nodes are left out.
fn node_names(mdl: &Mdl) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for lod in 0..mdl.lods().len() {
        for n in mdl.nodes(lod) {
            if let Some(name) = n.node_path.rsplit('/').next() {
                if !name.starts_with('#') {
                    set.insert(name.to_string());
                }
            }
        }
    }
    set
}

/// The docs: a node's `name` "must be unique within a LOD".
fn check_unique_names(mdl: &Mdl, out: &mut Out) {
    for lod in mdl.lods() {
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for n in mdl.nodes(lod.index) {
            let name = n.node_path.rsplit('/').next().unwrap_or("");
            if !name.starts_with('#') && !name.is_empty() {
                *seen.entry(name.to_string()).or_default() += 1;
            }
        }
        for (name, count) in seen.into_iter().filter(|(_, c)| *c > 1) {
            out.push(
                Severity::Warning,
                Some(lod.span),
                format!("LOD {} has {count} nodes named \"{name}\"", lod.index),
                Some("node names must be unique within a LOD: seats, labels, lights and cargo bays find their node by name"),
            );
        }
    }
}

/// `roadVehicle/railVehicle/airVehicle.config.fakeBogies`: one list per LOD
/// (empty lists allowed) or none at all.
fn check_fake_bogies(meta: &Table, lods: usize, out: &mut Out) {
    for block in ["roadVehicle", "railVehicle", "airVehicle", "waterVehicle"] {
        let Some(node) = meta
            .get_table(block)
            .and_then(|b| b.get_table("config"))
            .and_then(|c| c.get("fakeBogies"))
        else {
            continue;
        };
        let Some(t) = node.as_table() else { continue };
        let entries: Vec<&Node> = t.array().collect();
        if entries.is_empty() {
            continue;
        }
        if entries.iter().any(|e| e.as_table().is_none()) {
            if entries
                .iter()
                .all(|e| matches!(e.value, Value::Raw | Value::Call { .. }))
            {
                continue;
            }
            out.push(
                Severity::Error,
                Some(node.span),
                format!("{block}.config.fakeBogies must be a list of lists, one per LOD"),
                Some("e.g. fakeBogies = { { { group = \"RootNode\", offset = 0, position = 0 } }, -- LOD 0 ... }"),
            );
            continue;
        }
        // A single flat list of bogie entries (group = ...) instead of one list per LOD.
        let flat = entries
            .iter()
            .any(|e| e.as_table().is_some_and(|t| t.get("group").is_some()));
        if flat {
            out.push(
                Severity::Error,
                Some(node.span),
                format!("{block}.config.fakeBogies lists bogies directly; it needs one list per LOD"),
                Some("wrap the bogies in { ... } once per LOD, using an empty { } for LODs without fake bogies"),
            );
        } else if entries.len() != lods {
            out.push(
                Severity::Error,
                Some(node.span),
                format!(
                    "{block}.config.fakeBogies has {} list(s) but the model has {lods} LOD(s)",
                    entries.len()
                ),
                Some("fakeBogies needs one list per LOD (empty lists allowed) or must be empty"),
            );
        }
        for e in entries.iter().filter_map(|e| e.as_table()) {
            if e.array().count() > 2 {
                // Per the docs a node can have at most two fake bogies; only
                // worth a note since several groups can share one list.
                let mut per_group: BTreeMap<&str, usize> = BTreeMap::new();
                for b in e.array().filter_map(|b| b.as_table()) {
                    if let Some(g) = b.get_str("group") {
                        *per_group.entry(g).or_default() += 1;
                    }
                }
                for (g, n) in per_group.into_iter().filter(|(_, n)| *n > 2) {
                    out.push(
                        Severity::Warning,
                        Some(node.span),
                        format!("node \"{g}\" has {n} fake bogies in one LOD; a node can have at most two"),
                        None,
                    );
                }
            }
        }
    }
}

/// The seat lists (`seatProvider.seats`, `transportVehicle.seats`): each seat's
/// `group` must name a node. Returns how many seats the model has, if known.
fn check_seats(meta: &Table, names: &BTreeSet<String>, out: &mut Out) -> Option<usize> {
    let mut count = None;
    for (block, list) in [
        (
            "seatProvider",
            meta.get_table("seatProvider")
                .and_then(|s| s.get_table("seats")),
        ),
        (
            "transportVehicle",
            meta.get_table("transportVehicle")
                .and_then(|s| s.get_table("seats")),
        ),
    ] {
        let Some(list) = list else { continue };
        let seats: Vec<&Node> = list.array().collect();
        count = Some(count.unwrap_or(0).max(seats.len()));
        for (i, s) in seats.iter().enumerate() {
            let Some(group) = s.as_table().and_then(|t| t.get("group")) else {
                continue;
            };
            let Some(g) = group.as_str() else { continue };
            if !g.is_empty() && !names.contains(g) {
                out.push(
                    Severity::Error,
                    Some(group.span),
                    format!(
                        "{block} seat {} sits on node \"{g}\", which the model doesn't have",
                        i + 1
                    ),
                    Some("seat groups must name a node of the model (its `name`)"),
                );
            }
        }
    }
    count
}

/// The names of `loadIndicator.configs`, after checking cargo bays and slots.
/// `None` when the model has no readable `loadIndicator` block.
fn check_load_indicator(
    meta: &Table,
    names: &BTreeSet<String>,
    out: &mut Out,
) -> Option<BTreeSet<String>> {
    let li = meta.get_table("loadIndicator")?;
    let slots = li.get_table("slots").map(|s| s.array().count());
    if let Some(slots_t) = li.get_table("slots") {
        for (i, s) in slots_t.array().enumerate() {
            if let Some(g) = s.as_table().and_then(|t| t.get("group")) {
                if let Some(name) = g.as_str().filter(|n| !n.is_empty() && !names.contains(*n)) {
                    out.push(
                        Severity::Error,
                        Some(g.span),
                        format!("loadIndicator slot {} is on node \"{name}\", which the model doesn't have", i + 1),
                        None,
                    );
                }
            }
        }
    }
    let configs = li.get_table("configs")?;
    let mut keys = BTreeSet::new();
    for (key, cfg) in configs.named() {
        keys.insert(key.to_string());
        let Some(cfg) = cfg.as_table() else { continue };
        if let Some(bay) = cfg.get_table("cargoBay") {
            match bay.get("childId") {
                Some(c) => {
                    if let Some(name) = c.as_str().filter(|n| !names.contains(*n)) {
                        out.push(
                            Severity::Error,
                            Some(c.span),
                            format!("loadIndicator \"{key}\": the cargo bay's node \"{name}\" doesn't exist"),
                            Some("cargoBay.childId must name a node of the model"),
                        );
                    }
                }
                None => {}
            }
            let read = |k: &str| -> Option<Vec<f64>> {
                bay.get_table(k)?.array().map(Node::as_number).collect()
            };
            if let (Some(a), Some(b)) = (read("bbMin"), read("bbMax")) {
                if a.len() == 3 && b.len() == 3 && (0..3).any(|i| b[i] <= a[i]) {
                    out.push(
                        Severity::Error,
                        bay.get("bbMax").map(|n| n.span),
                        format!("loadIndicator \"{key}\": the cargo bay box is empty (bbMax must be larger than bbMin on every axis)"),
                        None,
                    );
                }
            }
        }
        if let (Some(cs), Some(n_slots)) = (cfg.get_table("cargoSlots"), slots) {
            for conf in cs
                .get_table("configurations")
                .into_iter()
                .flat_map(|c| c.array())
                .filter_map(Node::as_table)
            {
                for level in conf.array().filter_map(Node::as_table) {
                    for idx in level.array() {
                        let Some(v) = idx.as_number() else { continue };
                        // Indices may be counted from 0 or 1; flag only what
                        // is wrong either way.
                        if v < 0.0 || v > n_slots as f64 {
                            out.push(
                                Severity::Error,
                                Some(idx.span),
                                format!("loadIndicator \"{key}\" uses slot {v}, but loadIndicator.slots has {n_slots}"),
                                None,
                            );
                        }
                    }
                }
            }
        }
    }
    Some(keys)
}

/// `transportVehicle.compartments[].loadConfigs[]`.
fn check_transport_vehicle(
    meta: &Table,
    seats: Option<usize>,
    indicators: Option<&BTreeSet<String>>,
    out: &mut Out,
) {
    let Some(comps) = meta
        .get_table("transportVehicle")
        .and_then(|t| t.get_table("compartments"))
    else {
        return;
    };
    for (ci, comp) in comps.array().enumerate() {
        let Some(comp) = comp.as_table() else {
            continue;
        };
        let Some(lc) = comp.get("loadConfigs") else {
            continue;
        };
        let Some(configs) = lc.as_table() else {
            continue;
        };
        if configs.entries.is_empty() {
            out.push(
                Severity::Error,
                Some(lc.span),
                format!("compartment {} has no loadConfigs", ci + 1),
                Some("each compartment needs at least one load config with a cargoEntry"),
            );
            continue;
        }
        for (li, cfg) in configs.array().enumerate() {
            let Some(entry) = cfg.as_table().and_then(|c| c.get_table("cargoEntry")) else {
                continue;
            };
            let at = format!("compartment {}, load config {}", ci + 1, li + 1);
            if let Some(c) = entry.get("capacity") {
                if c.as_number().is_some_and(|v| v < 0.0) {
                    out.push(
                        Severity::Error,
                        Some(c.span),
                        format!("{at}: capacity is negative"),
                        Some("capacity must be 0 or more"),
                    );
                }
            }
            if let Some(n) = entry.get("loadIndicator") {
                if let Some(name) = n.as_str().filter(|s| !s.is_empty()) {
                    let known = indicators.is_some_and(|k| k.contains(name));
                    if !known {
                        out.push(
                            Severity::Error,
                            Some(n.span),
                            format!(
                                "{at}: load indicator \"{name}\" isn't in loadIndicator.configs"
                            ),
                            None,
                        );
                    }
                }
            }
            if let (Some(list), Some(n_seats)) = (entry.get_table("seats"), seats) {
                for s in list.array() {
                    if let Some(v) = s.as_number() {
                        if v < 0.0 || v > n_seats as f64 {
                            out.push(
                                Severity::Error,
                                Some(s.span),
                                format!(
                                    "{at}: seat {v} doesn't exist (the model has {n_seats} seats)"
                                ),
                                None,
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Label nodes, and fonts: only the built-in Lato and Noto fonts work;
/// "others crash the game".
fn check_labels(meta: &Table, names: &BTreeSet<String>, out: &mut Out) {
    let Some(labels) = meta
        .get_table("labelList")
        .and_then(|l| l.get_table("labels"))
    else {
        return;
    };
    for (i, l) in labels.array().enumerate() {
        let Some(t) = l.as_table() else { continue };
        if let Some(f) = t.get("font") {
            if let Some(font) = f.as_str() {
                let lower = font.to_ascii_lowercase();
                if !font.is_empty() && !lower.contains("lato") && !lower.contains("noto") {
                    out.push(
                        Severity::Error,
                        Some(f.span),
                        format!("label {} uses font \"{font}\"; only the built-in Lato and Noto fonts work, others crash the game", i + 1),
                        Some("remove `font` or use a Lato/Noto font"),
                    );
                }
            }
        }
        if let Some(c) = t.get("childId") {
            if let Some(name) = c.as_str().filter(|n| !n.is_empty() && !names.contains(*n)) {
                out.push(
                    Severity::Warning,
                    Some(c.span),
                    format!(
                        "label {} is on node \"{name}\", which the model doesn't have",
                        i + 1
                    ),
                    None,
                );
            }
        }
    }
}

/// Where each light sits at rest, in model space (node + light `transf`).
pub fn light_positions(mdl: &Mdl) -> Vec<[f64; 3]> {
    let Some(ls) = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("lightSourceList"))
    else {
        return Vec::new();
    };
    let nodes = mdl.nodes(0);
    let mut worlds: Vec<[f64; 16]> = Vec::with_capacity(nodes.len());
    for n in &nodes {
        let w = match n.parent {
            Some(p) => mat_mul(&worlds[p], &n.local),
            None => n.local,
        };
        worlds.push(w);
    }
    let world_of = |name: Option<&str>| -> [f64; 16] {
        name.filter(|n| !n.is_empty())
            .and_then(|n| {
                nodes
                    .iter()
                    .position(|x| x.node_path.rsplit('/').next() == Some(n))
            })
            .map_or(IDENTITY, |i| worlds[i])
    };
    let list_mesh = ls.get_str("meshId");
    ls.get_table("lights")
        .into_iter()
        .flat_map(|t| t.array())
        .filter_map(Node::as_table)
        .map(|l| {
            let local: [f64; 16] = l
                .get_table("transf")
                .and_then(|t| t.array().map(Node::as_number).collect::<Option<Vec<_>>>())
                .and_then(|v| v.try_into().ok())
                .unwrap_or(IDENTITY);
            let w = mat_mul(
                &world_of(l.get_str("meshId").filter(|s| !s.is_empty()).or(list_mesh)),
                &local,
            );
            [w[12], w[13], w[14]]
        })
        .collect()
}

/// The wiki: the bounding box should enclose the lights, or they pop in at the
/// screen edge.
fn check_lights_in_box(mdl: &Mdl, meta: &Table, out: &mut Out) {
    let Some((lo, hi)) = mdl.bounding_box() else {
        return;
    };
    let outside = light_positions(mdl)
        .into_iter()
        .filter(|p| (0..3).any(|i| p[i] < lo[i] - 0.01 || p[i] > hi[i] + 0.01))
        .count();
    if outside > 0 {
        let s = if outside == 1 { "" } else { "s" };
        out.push(
            Severity::Warning,
            meta.get("lightSourceList").map(|n| n.span),
            format!("{outside} light{s} sit outside the bounding box"),
            Some("the box should enclose the lights or they pop in at the screen edge; use Recalculate bounding box"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(meta: &str, lods: usize) -> Vec<Finding> {
        let lod = r#"{ node = { name = "root", children = {
            { name = "body", mesh = "a.msh", materials = { "a.mtl" } },
            { name = "bay", transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1 } } } },
            visibleFrom = 0, visibleTo = 100 },"#;
        let src = format!(
            "function data() return {{ version = 2, boundingInfo = {{ bbMax = {{ 5, 1, 3 }}, bbMin = {{ -5, -1, 0 }} }}, lods = {{ {} }}, metadata = {{ {meta} }} }} end",
            lod.repeat(lods)
        );
        let m = Mdl::parse(src.clone()).unwrap();
        check_model(&m, &src)
    }

    fn messages(f: &[Finding]) -> Vec<&str> {
        f.iter().map(|f| f.message.as_str()).collect()
    }

    #[test]
    fn a_good_vehicle_passes() {
        let f = run(
            r#"railVehicle = { config = { fakeBogies = { { { group = "root", offset = 0, position = 1 } }, { } } } },
               seatProvider = { seats = { { group = "body" }, { group = "body", crew = true } } },
               loadIndicator = { configs = { bay_0 = { cargoBay = { childId = "bay", bbMin = { 0, 0, 0 }, bbMax = { 1, 1, 1 } } } } },
               transportVehicle = { compartments = { { loadConfigs = { { cargoEntry = { capacity = 10, loadIndicator = "bay_0", seats = { 0, 1 } } } } } } },
               labelList = { labels = { { childId = "body", font = "lato_bold" } } },
               lightSourceList = { lights = { { transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 4,0,1,1 } } } },"#,
            2,
        );
        assert!(f.is_empty(), "{f:#?}");
    }

    #[test]
    fn reports_each_rule() {
        let f = run(
            r#"railVehicle = { config = { fakeBogies = { { { group = "root" } } } } },
               seatProvider = { seats = { { group = "nope" } } },
               loadIndicator = { configs = { bay_0 = { cargoBay = { childId = "gone", bbMin = { 0, 0, 0 }, bbMax = { 1, 0, 1 } } } } },
               transportVehicle = { compartments = { { loadConfigs = { { cargoEntry = { capacity = -1, loadIndicator = "bay_9", seats = { 5 } } } } }, { loadConfigs = { } } } },
               labelList = { labels = { { childId = "body", font = "Comic Sans" } } },
               lightSourceList = { lights = { { transf = { 1,0,0,0, 0,1,0,0, 0,0,1,0, 9,0,1,1 } } } },"#,
            2,
        );
        let m = messages(&f);
        let has = |s: &str| m.iter().any(|x| x.contains(s));
        assert!(
            has("fakeBogies has 1 list(s) but the model has 2"),
            "{m:#?}"
        );
        assert!(has("node \"nope\""));
        assert!(has("cargo bay's node \"gone\""));
        assert!(has("cargo bay box is empty"));
        assert!(has("capacity is negative"));
        assert!(has("\"bay_9\" isn't in loadIndicator.configs"));
        assert!(has("seat 5 doesn't exist"));
        assert!(has("compartment 2 has no loadConfigs"));
        assert!(has("Comic Sans"));
        assert!(has("outside the bounding box"));
        assert!(f.iter().all(|f| f.line.is_some()));
    }

    #[test]
    fn flat_fake_bogie_list_and_duplicate_names() {
        let src = r#"function data() return { lods = { { node = { name = "root", children = {
            { name = "a" }, { name = "a" } } } } },
            metadata = { roadVehicle = { config = { fakeBogies = { { group = "root", offset = 0, position = 0 } } } } } } end"#;
        let m = Mdl::parse(src).unwrap();
        let f = check_model(&m, src);
        let msgs = messages(&f);
        assert!(
            msgs.iter().any(|x| x.contains("lists bogies directly")),
            "{msgs:#?}"
        );
        assert!(msgs.iter().any(|x| x.contains("2 nodes named \"a\"")));
    }

    #[test]
    fn empty_fake_bogies_are_fine() {
        let f = run("roadVehicle = { config = { fakeBogies = { } } },", 3);
        assert!(f.is_empty(), "{f:#?}");
    }
}
