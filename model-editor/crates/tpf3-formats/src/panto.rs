//! Pantographs: finding them in other models, and what a model needs besides the
//! parts themselves for one to rise and fall.
//!
//! The parts carry an animation called `pantograph`. The model's transformator
//! script plays it by the height of the overhead line: the first frame at
//! `pantographMin` metres, the last at `pantographMax`, both listed in
//! `metadata.transformatorConfig.params`. Those heights belong to where the
//! pantograph sat on its own vehicle, so they move up or down with it.
//!
//! [`crate::parts::add_parts`] brings the parts over and calls [`settings_for`].

use crate::archive;
use crate::lua::{quote, Edits, Node};
use crate::mdl::{Mdl, NodeInfo};
use crate::mdl_edit::{num, set_field};
use crate::parts::{self, leaf, SourceModel};
use crate::path::{Resolved, Scope};
use crate::workspace::Workspace;

/// The animation the game plays by the overhead line's height.
pub const ANIMATION: &str = "pantograph";

/// Trains' own script, for a model that names none.
pub(crate) const TRAIN_SCRIPT: &str = "::/vehicle/train/shared/default_train.trf";

/// LOD 0's pantographs: the topmost parts that are named so or carry its
/// animation.
pub fn find(mdl: &Mdl) -> Vec<usize> {
    find_in(mdl, 0)
}

/// The same for any LOD.
pub fn find_in(mdl: &Mdl, lod: usize) -> Vec<usize> {
    let nodes = mdl.nodes(lod);
    // The Pantographs tool writes down which part each of its own is.
    let told: Vec<String> = config(mdl)
        .and_then(|c| c.as_table()?.get_table("params"))
        .into_iter()
        .flat_map(|p| {
            (1..=crate::rise::script::MOST).filter_map(|n| p.get_str(&format!("pantograph{n}Node")))
        })
        .map(parts::without_lod)
        .collect();
    let is = |i: usize| {
        let name = leaf(&nodes[i].node_path).to_lowercase();
        told.contains(&parts::without_lod(&name))
            || name.contains("panto")
            || name.contains("stromabnehmer")
            || moves(&nodes[i])
    };
    let under = |mut i: usize| {
        while let Some(p) = nodes[i].parent {
            if nodes[p].parent.is_some() && is(p) {
                return true;
            }
            i = p;
        }
        false
    };
    let drawn: Vec<usize> = mdl.placed_nodes(lod).iter().map(|n| n.node).collect();
    (0..nodes.len())
        .filter(|i| nodes[*i].parent.is_some() && is(*i) && !under(*i))
        // Something to see, not an empty marker.
        .filter(|i| parts::subtree(&nodes, *i).iter().any(|k| drawn.contains(k)))
        .collect()
}

/// The parts of each whole pantograph of the model, front to back. A base, arms
/// and head can be separate parts beside each other: those that overlap along the
/// vehicle are one pantograph.
pub fn each(ws: &Workspace, from: &SourceModel) -> Vec<Vec<usize>> {
    let mut found: Vec<(usize, f64, f64)> = find(from.mdl)
        .into_iter()
        .filter_map(|i| {
            let g = parts::geometry(ws, from, 0, &[i], true);
            (!g.triangles.is_empty()).then_some((i, g.lo[0], g.hi[0]))
        })
        .collect();
    found.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut back = f64::NEG_INFINITY;
    for (i, lo, hi) in found {
        match out.last_mut() {
            Some(p) if hi >= back => {
                p.push(i);
                back = back.min(lo);
            }
            _ => {
                out.push(vec![i]);
                back = lo;
            }
        }
    }
    for p in &mut out {
        p.sort_unstable();
    }
    out
}

/// An event by which the game shows or hides a part, by the direction of travel and
/// its place in the train.
pub(crate) fn by_direction(event: &str) -> bool {
    ["forward_parts_on", "forward_parts_off"]
        .iter()
        .chain(&["backward_parts_on", "backward_parts_off"])
        .any(|e| event.ends_with(e))
}

/// Some vehicles have fixed pantographs, one up and one down, and show one or the
/// other by the direction of travel. For such a one: the parts of it to take so that
/// it's up at all times, without the copies of it that take turns.
pub fn always_up(ws: &Workspace, from: &SourceModel, parts: &[usize]) -> Option<Vec<usize>> {
    let nodes = from.mdl.nodes(0);
    let (turns, mut keep): (Vec<usize>, Vec<usize>) = parts
        .iter()
        .partition(|i| nodes[**i].animations.iter().any(|(e, _)| by_direction(e)));
    let top = |i: usize| parts::geometry(ws, from, 0, &[i], true).hi[2];
    let tops: Vec<(usize, f64)> = turns.into_iter().map(|i| (i, top(i))).collect();
    let highest = tops.iter().map(|t| t.1).reduce(f64::max)?;
    // The first of them: the same mesh is there once for each case.
    keep.push(tops.iter().find(|t| t.1 > highest - 0.01)?.0);
    keep.sort_unstable();
    Some(keep)
}

/// True if the model at `at` has a pantograph. Reads it straight from the game's
/// archive, without unpacking that.
pub fn has_one(ws: &Workspace, at: &Resolved) -> bool {
    let Ok(root) = ws.content_root(&at.scope) else {
        return false;
    };
    let text = std::fs::read(root.join(&at.content_path))
        .ok()
        .or_else(|| archive::read_entry(&root, &at.content_path))
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    text.is_some_and(|t| {
        let l = t.to_lowercase();
        (l.contains("panto") || l.contains("stromabnehmer"))
            && Mdl::parse(t).is_ok_and(|m| !find(&m).is_empty())
    })
}

/// The part carries the pantograph animation.
pub(crate) fn moves(n: &NodeInfo) -> bool {
    n.animations.iter().any(|(e, _)| e == ANIMATION)
}

pub(crate) fn config(mdl: &Mdl) -> Option<&Node> {
    mdl.table()
        .get_table("metadata")?
        .get("transformatorConfig")
        .filter(|n| n.as_table().is_some())
}

fn number(c: Option<&Node>, key: &str) -> Option<f64> {
    c?.as_table()?.get_table("params")?.get(key)?.as_number()
}

/// The script a model's animations are played by.
pub(crate) fn script(mdl: &Mdl) -> Option<&str> {
    config(mdl)?
        .as_table()?
        .get_table("transformator")?
        .get_str("name")
}

/// The edits that give `mdl` the settings its new pantograph needs, or `None` if
/// there is nothing to change. `lift` is how much higher it sits than on its own vehicle,
/// `shift` how much further forward; `script_ref` writes a path of the source
/// model the way this one has to.
pub(crate) fn settings_for(
    mdl: &Mdl,
    from: &Mdl,
    lift: f64,
    shift: f64,
    script_ref: &mut dyn FnMut(&str) -> Result<String, String>,
    notes: &mut dyn FnMut(String),
) -> Result<Option<Edits>, String> {
    let theirs = config(from);
    let (Some(min), Some(max)) = (
        number(theirs, "pantographMin"),
        number(theirs, "pantographMax"),
    ) else {
        notes("The other model doesn't say between which wire heights its pantograph moves, so it may stay still.".into());
        return Ok(None);
    };
    let ours = config(mdl);
    if number(ours, "pantographMin").is_some() || number(ours, "pantographMax").is_some() {
        notes("This model already had pantograph heights (pantographMin and pantographMax), which were kept.".into());
        return Ok(None);
    }
    let r3 = |v: f64| num((v * 1000.0).round() / 1000.0);
    let mut values = vec![
        ("pantographMin", r3(min + lift)),
        ("pantographMax", r3(max + lift)),
    ];
    if let Some(o) = number(theirs, "pantographOffsetFromCenter") {
        values.push(("pantographOffsetFromCenter", r3(o + shift)));
    }
    let list = values
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let src = &mdl.file.src;
    let mut e = Edits::new();
    match ours {
        Some(c) => match c.as_table().and_then(|t| t.get("params")) {
            Some(p) if p.as_table().is_some() => {
                for (k, v) in &values {
                    set_field(&mut e, src, p, k, v);
                }
            }
            _ => set_field(&mut e, src, c, "params", &format!("{{ {list} }}")),
        },
        None => {
            let name = match script(from) {
                Some(s) => script_ref(s)?,
                None => TRAIN_SCRIPT.to_string(),
            };
            let value = format!(
                "{{ transformator = {{ name = {} }}, params = {{ {list} }}, skipFromLod = 2 }}",
                quote(&name)
            );
            let root = &mdl.file.root;
            match mdl.table().get("metadata") {
                Some(m) if m.as_table().is_some() => {
                    set_field(&mut e, src, m, "transformatorConfig", &value)
                }
                _ => set_field(
                    &mut e,
                    src,
                    root,
                    "metadata",
                    &format!("{{ transformatorConfig = {value} }}"),
                ),
            }
        }
    }
    let file = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
    if let (Some(a), Some(b)) = (script(mdl), script(from)) {
        if file(a) != file(b) {
            notes(format!(
                "This model is animated by {} and the pantograph's own one by {}, so it may stay still.",
                file(a),
                file(b)
            ));
        }
    }
    notes(format!(
        "The pantograph follows the overhead line between {} and {} m.",
        r3(min + lift),
        r3(max + lift)
    ));
    Ok(Some(e))
}

/// Where vehicles with pantographs are worth looking for: everywhere in mods, and
/// among the game's trains and trams.
pub fn worth_a_look(at: &Resolved) -> bool {
    at.scope != Scope::BaseGame
        || ["/train/", "/tram/", "/waggon/"]
            .iter()
            .any(|d| at.content_path.contains(d))
}
