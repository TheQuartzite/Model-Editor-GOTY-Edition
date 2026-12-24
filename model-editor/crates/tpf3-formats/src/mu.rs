//! Multiple units: `.mu.lua` files that sell a fixed train set as one vehicle.
//!
//! From the TPF3 modding docs (tf3-docs.transportfever.net, "Vehicles"): the file
//! sits next to its models and returns a table such as
//!
//! ```lua
//! function data()
//! return {
//!     vehicles = {
//!         { name = "emd_fa.mdl", forward = true },
//!         { name = "emd_fb.mdl", forward = true },
//!     },
//!     name = _("EMD F7 A-B"),
//!     desc = _("..."),
//!     filterTags = { "default" },
//! }
//! end
//! ```
//!
//! - `vehicles[].name` is a model, relative to the `.mu.lua` file. The first one
//!   is the front of the train.
//! - `forward = false` turns that car round (the ICE 1's rear power car).
//! - `name`/`desc` show in the vehicle store; `filterTags` and `groupFileName`
//!   work as on a single vehicle.
//! - Cars that are only sold inside a unit set `multipleUnitOnly = true` (and an
//!   empty `filterTags`) in their `.mdl`'s `metadata.transportVehicle`.
//!
//! Editing keeps the rest of the file as it was: only the values that changed are
//! rewritten, and fields this module doesn't know are left alone.

use std::path::{Path, PathBuf};

use crate::lua::{self, Edits, Key, LuaFile, Node, ParseError, Span, Value};
use crate::mdl::Mdl;
use crate::path::reference_to;
use crate::workspace::Workspace;

/// True for a file name ending in `.mu.lua` (any case).
pub fn is_mu_file(p: &Path) -> bool {
    p.file_name()
        .map(|n| {
            n.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".mu.lua")
        })
        .unwrap_or(false)
}

/// One car of the train.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitPart {
    /// The model, as written (relative to the `.mu.lua`).
    pub name: String,
    /// `false` turns the car round.
    pub forward: bool,
    /// Other fields of this entry, kept as written: (key text, value text).
    pub extra: Vec<(String, String)>,
}

impl UnitPart {
    pub fn new(name: impl Into<String>) -> Self {
        UnitPart {
            name: name.into(),
            forward: true,
            extra: Vec::new(),
        }
    }
}

/// What a `.mu.lua` says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MultipleUnit {
    pub parts: Vec<UnitPart>,
    pub name: String,
    pub desc: String,
    pub filter_tags: Vec<String>,
    /// `groupFileName`, if set.
    pub group_file_name: Option<String>,
}

impl MultipleUnit {
    /// A new unit, sold in the default depots.
    pub fn new(name: impl Into<String>) -> Self {
        MultipleUnit {
            name: name.into(),
            filter_tags: vec!["default".into()],
            ..Default::default()
        }
    }

    /// Read a `.mu.lua`. Things it can't read are listed as warnings; the rest
    /// is still returned.
    pub fn parse(src: &str) -> Result<(MultipleUnit, Vec<String>), ParseError> {
        let f = LuaFile::parse(src)?;
        Ok(Self::from_file(&f))
    }

    fn from_file(f: &LuaFile) -> (MultipleUnit, Vec<String>) {
        let t = f.table();
        let mut warnings = Vec::new();
        let mut mu = MultipleUnit::default();
        match t.get("vehicles") {
            Some(Node {
                value: Value::Table(v),
                ..
            }) => {
                for (i, n) in v.array().enumerate() {
                    let Some(e) = n.as_table() else {
                        warnings.push(format!("vehicles[{}] isn't a table", i + 1));
                        continue;
                    };
                    let name = match e.get("name").map(|n| &n.value) {
                        Some(Value::Str(s)) => s.clone(),
                        _ => {
                            warnings.push(format!("vehicles[{}] has no readable name", i + 1));
                            String::new()
                        }
                    };
                    let forward = match e.get("forward").map(|n| &n.value) {
                        Some(Value::Bool(b)) => *b,
                        None => true,
                        Some(_) => {
                            warnings.push(format!(
                                "vehicles[{}]: forward isn't true or false, shown as true",
                                i + 1
                            ));
                            true
                        }
                    };
                    let extra = e
                        .entries
                        .iter()
                        .filter(
                            |en| !matches!(&en.key, Key::Name(k) if k == "name" || k == "forward"),
                        )
                        .map(|en| {
                            let key = match &en.key {
                                Key::Name(k) => k.clone(),
                                Key::Index(_) => String::new(),
                                Key::Expr(k) => format!("[{}]", f.text(k.span)),
                            };
                            (key, f.text(en.value.span).to_string())
                        })
                        .collect();
                    mu.parts.push(UnitPart {
                        name,
                        forward,
                        extra,
                    });
                }
            }
            Some(_) => warnings.push("vehicles isn't a plain list, so it can't be edited".into()),
            None => warnings.push("the file has no vehicles list".into()),
        }
        mu.name = t
            .get("name")
            .and_then(Node::as_text)
            .unwrap_or("")
            .to_string();
        mu.desc = t
            .get("desc")
            .and_then(Node::as_text)
            .unwrap_or("")
            .to_string();
        if let Some(ft) = t.get_table("filterTags") {
            mu.filter_tags = ft
                .array()
                .filter_map(|n| n.as_str().map(String::from))
                .collect();
        }
        mu.group_file_name = t.get_str("groupFileName").map(String::from);
        (mu, warnings)
    }

    /// A whole new `.mu.lua`.
    pub fn to_new_file(&self) -> String {
        let mut s = String::from("function data()\nreturn {\n");
        s.push_str(&format!(
            "\tvehicles = {},\n",
            vehicles_text(&self.parts, "\t")
        ));
        s.push_str(&format!("\tname = _({}),\n", lua::quote(&self.name)));
        s.push_str(&format!("\tdesc = _({}),\n", lua::quote(&self.desc)));
        s.push_str(&format!(
            "\tfilterTags = {},\n",
            tags_text(&self.filter_tags)
        ));
        if let Some(g) = &self.group_file_name {
            s.push_str(&format!("\tgroupFileName = {},\n", lua::quote(g)));
        }
        s.push_str("}\nend\n");
        s
    }

    /// `src` (an existing `.mu.lua`) with this unit's values written in. Values
    /// that didn't change keep their exact text; everything else in the file stays.
    pub fn apply_to(&self, src: &str) -> Result<String, ParseError> {
        let f = LuaFile::parse(src)?;
        let (old, _) = Self::from_file(&f);
        let t = f.table();
        let mut edits = Edits::new();
        // New fields go straight after the opening brace, which is always valid.
        let open = Span {
            start: f.root.span.start + 1,
            end: f.root.span.start + 1,
        };
        let mut added = String::new();

        if old.parts != self.parts || t.get("vehicles").is_none() {
            match t.get("vehicles") {
                Some(n) => {
                    let indent = line_indent(src, n.span.start);
                    edits.replace(n.span, vehicles_text(&self.parts, &indent));
                }
                None => added.push_str(&format!(
                    "\n\tvehicles = {},",
                    vehicles_text(&self.parts, "\t")
                )),
            }
        }
        for (key, new, was) in [
            ("name", &self.name, &old.name),
            ("desc", &self.desc, &old.desc),
        ] {
            if new == was && t.get(key).is_some() {
                continue;
            }
            match t.get(key) {
                Some(n) => match &n.value {
                    Value::Call { func, args } if func == "_" && args.len() == 1 => {
                        edits.replace_string(args[0].span, new)
                    }
                    Value::Str(_) => edits.replace_string(n.span, new),
                    _ => edits.replace(n.span, format!("_({})", lua::quote(new))),
                },
                None if new.is_empty() => {}
                None => added.push_str(&format!("\n\t{key} = _({}),", lua::quote(new))),
            }
        }
        if old.filter_tags != self.filter_tags {
            match t.get("filterTags") {
                Some(n) => edits.replace(n.span, tags_text(&self.filter_tags)),
                None => added.push_str(&format!(
                    "\n\tfilterTags = {},",
                    tags_text(&self.filter_tags)
                )),
            }
        }
        if old.group_file_name != self.group_file_name {
            let v = match &self.group_file_name {
                Some(g) => lua::quote(g),
                None => "nil".into(),
            };
            match t.get("groupFileName") {
                Some(n) => edits.replace(n.span, v),
                None if self.group_file_name.is_some() => {
                    added.push_str(&format!("\n\tgroupFileName = {v},"))
                }
                None => {}
            }
        }
        if !added.is_empty() {
            edits.replace(open, added);
        }
        edits.apply(src)
    }
}

fn tags_text(tags: &[String]) -> String {
    if tags.is_empty() {
        return "{ }".into();
    }
    let inner: Vec<String> = tags.iter().map(|t| lua::quote(t)).collect();
    format!("{{ {} }}", inner.join(", "))
}

fn vehicles_text(parts: &[UnitPart], indent: &str) -> String {
    if parts.is_empty() {
        return "{ }".into();
    }
    let mut s = String::from("{\n");
    for p in parts {
        let mut fields = vec![
            format!("name = {}", lua::quote(&p.name)),
            format!("forward = {}", p.forward),
        ];
        for (k, v) in &p.extra {
            fields.push(if k.is_empty() {
                v.clone()
            } else {
                format!("{k} = {v}")
            });
        }
        s.push_str(&format!("{indent}\t{{ {} }},\n", fields.join(", ")));
    }
    s.push_str(indent);
    s.push('}');
    s
}

/// The whitespace at the start of the line holding `at`.
fn line_indent(src: &str, at: usize) -> String {
    let start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    src[start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// Find the model a part names, seen from the `.mu.lua` at `mu_file`.
pub fn locate_part(ws: &Workspace, mu_file: &Path, name: &str) -> Result<PathBuf, String> {
    if name.trim().is_empty() {
        return Err("no model named".into());
    }
    let at = ws.resolve_file(mu_file);
    match crate::scene::find_ref(ws, mu_file, at.as_ref(), name) {
        Ok(p) => Ok(p),
        Err(e) => {
            // Fall back to the plain file system, for a loose unit outside any mod.
            let p = mu_file.parent().unwrap_or(Path::new(".")).join(name);
            if p.is_file() {
                Ok(p)
            } else {
                Err(e)
            }
        }
    }
}

/// How the `.mu.lua` at `mu_file` should name the model at `mdl_file`: relative
/// when the model is in the same folder or below (the only way the TPF3 docs
/// show), otherwise a path from the content root.
pub fn part_name_for(ws: &Workspace, mu_file: &Path, mdl_file: &Path) -> String {
    if let Some(rel) = mu_file.parent().and_then(|d| mdl_file.strip_prefix(d).ok()) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    match (ws.resolve_file(mu_file), ws.resolve_file(mdl_file)) {
        (Some(from), Some(to)) => reference_to(&from, &to),
        _ => mdl_file.to_string_lossy().into_owned(),
    }
}

/// True when a part name is written relative to the `.mu.lua` with no prefix,
/// the only form the TPF3 docs show.
pub fn is_plain_relative(name: &str) -> bool {
    !name.starts_with('/') && !name.contains("::")
}

/// What a car's `.mdl` says about being part of a unit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CarFlags {
    /// `metadata.transportVehicle.multipleUnitOnly`
    pub multiple_unit_only: Option<bool>,
    /// `metadata.transportVehicle.reversible`
    pub reversible: Option<bool>,
    /// `metadata.transportVehicle.filterTags` (None when not written).
    pub filter_tags: Option<Vec<String>>,
}

impl CarFlags {
    pub fn read(mdl: &Mdl) -> CarFlags {
        let tv = mdl
            .table()
            .get_table("metadata")
            .and_then(|m| m.get_table("transportVehicle"));
        let flag = |k: &str| {
            tv.and_then(|t| t.get(k)).and_then(|n| match n.value {
                Value::Bool(b) => Some(b),
                _ => None,
            })
        };
        CarFlags {
            multiple_unit_only: flag("multipleUnitOnly"),
            reversible: flag("reversible"),
            filter_tags: tv.and_then(|t| t.get_table("filterTags")).map(|ft| {
                ft.array()
                    .filter_map(|n| n.as_str().map(String::from))
                    .collect()
            }),
        }
    }
}

/// A car's `.mdl` text with `metadata.transportVehicle.multipleUnitOnly` set to
/// `value`. Only that value changes; fails if the model has no
/// `transportVehicle` table (it isn't a vehicle).
pub fn set_multiple_unit_only(src: &str, value: bool) -> Result<String, String> {
    let f = LuaFile::parse(src).map_err(|e| e.to_string())?;
    let tv = f
        .table()
        .get_table("metadata")
        .and_then(|m| m.get("transportVehicle"))
        .filter(|n| n.as_table().is_some())
        .ok_or("the model has no metadata.transportVehicle, so it isn't a vehicle")?;
    let t = tv.as_table().expect("checked above");
    let mut edits = Edits::new();
    match t.get("multipleUnitOnly") {
        Some(n) => edits.replace(n.span, value.to_string()),
        None => {
            let indent = line_indent(src, tv.span.start);
            let at = tv.span.start + 1;
            edits.replace(
                Span { start: at, end: at },
                format!("\n{indent}\tmultipleUnitOnly = {value},"),
            );
        }
    }
    edits.apply(src).map_err(|e| e.to_string())
}

/// Where each car sits along the train: the front car's front at x = 0, the rest
/// behind it (towards -x), each `gap` metres apart, using the models' bounding
/// boxes (x extent). Returns, per car, the offset to add along x and whether it
/// is turned round. Cars without a size take `fallback_len`.
pub fn layout(
    lengths: &[Option<(f64, f64)>],
    forward: &[bool],
    gap: f64,
    fallback_len: f64,
) -> Vec<f64> {
    let mut out = Vec::with_capacity(lengths.len());
    let mut front = 0.0f64; // where the next car's front goes
    for (i, len) in lengths.iter().enumerate() {
        let (min_x, max_x) = len.unwrap_or((-fallback_len / 2.0, fallback_len / 2.0));
        let fwd = forward.get(i).copied().unwrap_or(true);
        // A turned car (rotated 180° about z) spans [-max_x, -min_x].
        let car_front = if fwd { max_x } else { -min_x };
        let car_len = max_x - min_x;
        out.push(front - car_front);
        front -= car_len + gap;
    }
    out
}

/// Placement matrix (column-major) for a car at `offset_x`, turned round when
/// `!forward`.
pub fn placement(offset_x: f64, forward: bool) -> [f64; 16] {
    let s = if forward { 1.0 } else { -1.0 };
    [
        s, 0.0, 0.0, 0.0, //
        0.0, s, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        offset_x, 0.0, 0.0, 1.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICE: &str = r#"-- the ICE 1
function data()
return {
	vehicles = {
		{ name = "ice1_front.mdl", forward = true },
		{ name = "ice1_coach.mdl", forward = true, custom = 3 },
		{ name = "ice1_front.mdl", forward = false },
	},
	name = _("ICE 1"),
	desc = _("Fast."),
	filterTags = { "default" },
}
end
"#;

    #[test]
    fn reads_a_unit() {
        let (mu, w) = MultipleUnit::parse(ICE).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(mu.parts.len(), 3);
        assert_eq!(mu.parts[0].name, "ice1_front.mdl");
        assert!(!mu.parts[2].forward);
        assert_eq!(mu.parts[1].extra, vec![("custom".into(), "3".into())]);
        assert_eq!(mu.name, "ICE 1");
        assert_eq!(mu.desc, "Fast.");
        assert_eq!(mu.filter_tags, vec!["default"]);
        assert_eq!(mu.group_file_name, None);
    }

    #[test]
    fn unchanged_unit_writes_the_same_file() {
        let (mu, _) = MultipleUnit::parse(ICE).unwrap();
        assert_eq!(mu.apply_to(ICE).unwrap(), ICE);
    }

    #[test]
    fn edits_keep_the_rest_of_the_file() {
        let (mut mu, _) = MultipleUnit::parse(ICE).unwrap();
        mu.parts.swap(0, 1);
        mu.parts[2].forward = true;
        mu.name = "ICE 1 \"long\"".into();
        mu.group_file_name = Some("ice.group".into());
        let out = mu.apply_to(ICE).unwrap();
        assert!(out.starts_with("-- the ICE 1\n"));
        assert!(out.contains("name = _(\"ICE 1 \\\"long\\\"\")"));
        assert!(out.contains("desc = _(\"Fast.\")"));
        assert!(out.contains("groupFileName = \"ice.group\""));
        let (back, w) = MultipleUnit::parse(&out).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back, mu);
        // Indented like the original.
        assert!(out.contains("\n\t\t{ name = \"ice1_coach.mdl\", forward = true, custom = 3 },\n"));
    }

    #[test]
    fn new_file_reads_back() {
        let mut mu = MultipleUnit::new("Test set");
        mu.parts.push(UnitPart::new("a.mdl"));
        let mut b = UnitPart::new("b.mdl");
        b.forward = false;
        mu.parts.push(b);
        let text = mu.to_new_file();
        let (back, w) = MultipleUnit::parse(&text).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back, mu);
        // Removing the group writes nil, which Lua reads as absent.
        let mut g = back.clone();
        g.group_file_name = Some("x".into());
        let with = g.apply_to(&text).unwrap();
        g.group_file_name = None;
        let without = g.apply_to(&with).unwrap();
        assert_eq!(
            MultipleUnit::parse(&without).unwrap().0.group_file_name,
            None
        );
    }

    #[test]
    fn cars_line_up_behind_each_other() {
        // Two 20 m cars centred on 0, the second turned round, 1 m apart.
        let off = layout(
            &[Some((-10.0, 10.0)), Some((-8.0, 12.0))],
            &[true, false],
            1.0,
            10.0,
        );
        assert_eq!(off[0], -10.0); // front at 0
                                   // Turned: spans [-12, 8]; its front (8) must sit at -21.
        assert_eq!(off[1], -29.0);
    }

    #[test]
    fn sets_multiple_unit_only() {
        let src = "function data()\nreturn {\n\tmetadata = {\n\t\ttransportVehicle = {\n\t\t\treversible = true,\n\t\t},\n\t},\n}\nend\n";
        let on = set_multiple_unit_only(src, true).unwrap();
        let m = Mdl::parse(on.clone()).unwrap();
        assert_eq!(CarFlags::read(&m).multiple_unit_only, Some(true));
        assert_eq!(CarFlags::read(&m).reversible, Some(true));
        let off = set_multiple_unit_only(&on, false).unwrap();
        assert_eq!(
            off,
            on.replace("multipleUnitOnly = true", "multipleUnitOnly = false")
        );
        assert!(set_multiple_unit_only("function data() return { } end", true).is_err());
    }

    #[test]
    fn mu_file_names() {
        assert!(is_mu_file(Path::new("/a/ice1.mu.lua")));
        assert!(is_mu_file(Path::new("/a/ICE1.MU.LUA")));
        assert!(!is_mu_file(Path::new("/a/ice1.lua")));
    }
}
