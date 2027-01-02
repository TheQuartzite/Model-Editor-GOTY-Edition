//! `mod.json` (technical definition) and `_metadata/modinfo.json` (what players see).
//!
//! Unknown fields are kept as they were, so reading and writing a file never drops
//! anything the editor doesn't know about.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModJson {
    pub mod_id: String,
    pub revision: u32,
    /// The shipped mods write `"dependencies": null`; that reads as no dependencies.
    #[serde(
        default,
        deserialize_with = "null_as_empty",
        serialize_with = "empty_as_null"
    )]
    pub dependencies: Vec<Dependency>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn null_as_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Dependency>, D::Error> {
    Ok(Option::<Vec<Dependency>>::deserialize(d)?.unwrap_or_default())
}

fn empty_as_null<S: serde::Serializer>(d: &[Dependency], s: S) -> Result<S::Ok, S::Error> {
    (!d.is_empty()).then_some(d).serialize(s)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    #[serde(rename = "mod")]
    pub target: ModRef,
    /// Shown to the player when the dependency is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mod_info: Option<DependencyInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_before: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Dependency {
    /// Write out every field that published mods do, an unknown `url` as "" like theirs.
    /// What is there stays; the rest gets what leaving it out means.
    pub fn complete(&mut self, name: &str) {
        self.target.revision_min.get_or_insert(1);
        self.target.revision_max.get_or_insert(-1);
        let info = self.mod_info.get_or_insert_with(|| DependencyInfo {
            display_name: None,
            url: None,
            extra: Map::new(),
        });
        info.display_name.get_or_insert_with(|| name.to_string());
        info.url.get_or_insert_with(String::new);
        self.load_before.get_or_insert(true);
        self.optional.get_or_insert(false);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModRef {
    pub mod_id: String,
    /// The lowest and highest revision that will do. Left out or -1 means no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_max: Option<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ModJson {
    /// With every field that the game's own mods have, in their spelling.
    pub fn new(mod_id: impl Into<String>) -> Self {
        let script = || json!({ "fileName": "" });
        let extra = [
            ("incompatibilities", Value::Null),
            ("options", Value::Null),
            ("params", json!([])),
            ("postRunScript", script()),
            ("preRunScript", script()),
            ("runScript", script()),
            ("severityAdd", json!("None")),
            ("severityRemove", json!("Warning")),
        ];
        ModJson {
            mod_id: mod_id.into(),
            revision: 1,
            dependencies: Vec::new(),
            extra: extra.map(|(k, v)| (k.to_string(), v)).into_iter().collect(),
        }
    }

    /// Read a `mod.json`, with or without a byte order mark.
    pub fn read(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text.trim_start_matches('\u{feff}'))
    }

    pub fn depends_on(&self, mod_id: &str) -> bool {
        self.dependencies.iter().any(|d| d.target.mod_id == mod_id)
    }

    /// Add a required dependency, any revision of it, in the form published mods use
    /// (does nothing if it's already listed).
    pub fn add_dependency(&mut self, mod_id: &str, display_name: Option<&str>) {
        if self.depends_on(mod_id) {
            return;
        }
        let mut d = Dependency {
            target: ModRef {
                mod_id: mod_id.to_string(),
                revision_min: None,
                revision_max: None,
                extra: Map::new(),
            },
            mod_info: None,
            load_before: None,
            optional: None,
            extra: Map::new(),
        };
        d.complete(display_name.unwrap_or(mod_id));
        self.dependencies.push(d);
    }

    pub fn to_json(&self) -> String {
        pretty(self)
    }
}

/// What `severityAdd` and `severityRemove` may be, spelt like this (docs: Mod structure).
pub const SEVERITIES: [&str; 3] = ["None", "Warning", "Critical"];
pub const SEVERITY_KEYS: [&str; 2] = ["severityAdd", "severityRemove"];

pub const MAX_NAME_LEN: usize = 32;
pub const MAX_SUMMARY_LEN: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<Author>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Author {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ModInfo {
    pub fn to_json(&self) -> String {
        pretty(self)
    }
}

/// `modinfo.json` with these Mod.io numbers among its dependencies, by which Mod.io
/// links the mods that one needs. `None` if it has them all or can't be read.
pub fn with_modio_ids<'a>(
    modinfo: &str,
    numbers: impl IntoIterator<Item = &'a String>,
) -> Option<String> {
    let mut v: Value = serde_json::from_str(modinfo.trim_start_matches('\u{feff}')).ok()?;
    let list = v
        .as_object_mut()?
        .entry("dependencies")
        .or_insert(json!([]));
    if list.is_null() {
        *list = json!([]);
    }
    let list = list.as_array_mut()?;
    let had = list.len();
    for n in numbers {
        let listed = list.iter().any(|x| match x {
            Value::String(s) => s.trim() == n,
            Value::Number(x) => x.to_string() == *n,
            _ => false,
        });
        if !listed {
            list.push(json!(n));
        }
    }
    (list.len() > had).then(|| pretty(&v))
}

fn pretty<T: Serialize>(v: &T) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("plain data always serializes");
    s.push('\n');
    s
}

/// Field-by-field check of a `mod.json`, reporting every problem rather than the
/// first. Returns plain-language messages.
pub fn check_mod_json(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(obj) = v.as_object() else {
        return vec!["mod.json must be a JSON object `{ ... }`".into()];
    };
    match obj.get("modId") {
        None => out.push("modId is missing".into()),
        Some(Value::String(id)) if !crate::names::is_valid_mod_id(id) => out.push(format!(
            "modId '{id}' may only use a-z, 0-9 and _ (try '{}')",
            suggest_mod_id(id)
        )),
        Some(Value::String(_)) => {}
        Some(_) => out.push("modId must be a string".into()),
    }
    match obj.get("revision") {
        None => out.push("revision is missing (use 1 for a first release)".into()),
        Some(r) if r.as_u64().is_none() => out.push("revision must be a whole number".into()),
        _ => {}
    }
    for k in SEVERITY_KEYS {
        match obj.get(k) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if SEVERITIES.contains(&s.as_str()) => {}
            Some(v) => out.push(format!(
                "{k} is {v}, but the game only knows \"None\", \"Warning\" and \"Critical\", and may not find the mod otherwise"
            )),
        }
    }
    if let Some(deps) = obj.get("dependencies").filter(|d| !d.is_null()) {
        match deps.as_array() {
            None => out.push("dependencies must be a list `[ ... ]`".into()),
            Some(list) => {
                let own = obj.get("modId").and_then(Value::as_str);
                let mut seen = BTreeSet::new();
                for (i, d) in list.iter().enumerate() {
                    let id = d
                        .get("mod")
                        .and_then(|m| m.get("modId"))
                        .and_then(Value::as_str);
                    match id {
                        None => out.push(format!("dependency #{} has no mod.modId", i + 1)),
                        Some(id) if !crate::names::is_valid_mod_id(id) => out.push(format!(
                            "dependency #{} names '{id}', which is not a valid modId",
                            i + 1
                        )),
                        Some(id) if Some(id) == own => out.push(format!(
                            "dependency #{} is on '{id}', which is this mod itself",
                            i + 1
                        )),
                        Some(id) if !seen.insert(id) => {
                            out.push(format!("the dependency on '{id}' is listed twice"))
                        }
                        _ => {}
                    }
                    let fits = [
                        (
                            "/mod/revisionMin",
                            Value::is_i64 as fn(&Value) -> bool,
                            "a whole number",
                        ),
                        ("/mod/revisionMax", Value::is_i64, "a whole number"),
                        ("/loadBefore", Value::is_boolean, "true or false"),
                        ("/optional", Value::is_boolean, "true or false"),
                        ("/modInfo", Value::is_object, "{ ... }"),
                        ("/modInfo/displayName", Value::is_string, "a text in quotes"),
                        ("/modInfo/url", Value::is_string, "a text in quotes"),
                    ];
                    for (at, ok, wanted) in fits {
                        if let Some(v) = d.pointer(at).filter(|v| !ok(v)) {
                            out.push(format!(
                                "{} of dependency #{} is {v}, but must be {wanted}",
                                &at[at.rfind('/').unwrap_or(0) + 1..],
                                i + 1
                            ));
                        }
                    }
                }
            }
        }
    }
    out
}

pub fn check_mod_info(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(obj) = v.as_object() else {
        return vec!["modinfo.json must be a JSON object `{ ... }`".into()];
    };
    match obj.get("name").and_then(Value::as_str) {
        None => out.push("name is missing".into()),
        Some(n) if n.chars().count() > MAX_NAME_LEN => out.push(format!(
            "name is {} characters; the limit is {MAX_NAME_LEN}",
            n.chars().count()
        )),
        _ => {}
    }
    if let Some(s) = obj.get("summary").and_then(Value::as_str) {
        if s.chars().count() > MAX_SUMMARY_LEN {
            out.push(format!(
                "summary is {} characters; the limit is {MAX_SUMMARY_LEN}",
                s.chars().count()
            ));
        }
    }
    out
}

/// Turn any name into a valid modId: lowercase, other characters become `_`.
pub fn suggest_mod_id(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    s.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{
  "modId": "quarter_br218_red",
  "revision": 1,
  "severityAdd": "None",
  "dependencies": [
    { "mod": { "modId": "someone_br218", "revisionMin": 2 }, "modInfo": { "displayName": "BR 218" }, "loadBefore": true }
  ],
  "visible": true
}"#;

    #[test]
    fn round_trips_unknown_fields() {
        let m: ModJson = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(m.mod_id, "quarter_br218_red");
        assert!(m.depends_on("someone_br218"));
        let again: ModJson = serde_json::from_str(&m.to_json()).unwrap();
        assert_eq!(again, m);
        assert!(m.to_json().contains("\"severityAdd\": \"None\""));
    }

    #[test]
    fn null_dependencies_are_fine() {
        let t = r#"{ "modId": "a_b", "revision": 1, "dependencies": null }"#;
        let m: ModJson = serde_json::from_str(t).unwrap();
        assert!(m.dependencies.is_empty());
        let v: Value = serde_json::from_str(t).unwrap();
        assert!(!check_mod_json(&v)
            .iter()
            .any(|p| p.contains("dependencies")));
    }

    #[test]
    fn adds_dependencies_once() {
        let mut m = ModJson::new("quarter_x");
        m.add_dependency("orig", Some("Original"));
        m.add_dependency("orig", None);
        assert_eq!(m.dependencies.len(), 1);
        assert!(m.to_json().contains("\"mod\": {"));
    }

    /// Published mods write -1 for "no limit", as the wiki says.
    #[test]
    fn reads_and_keeps_open_revision_limits() {
        let t = r#"{ "modId": "a_b", "revision": 212, "dependencies": [ {
            "mod": { "modId": "a_base", "revisionMin": 1, "revisionMax": -1 },
            "modInfo": { "displayName": "Base", "url": "" },
            "loadBefore": true, "optional": true } ] }"#;
        let mut m: ModJson = serde_json::from_str(t).unwrap();
        m.add_dependency("other", Some("Other"));
        let v: Value = serde_json::from_str(&m.to_json()).unwrap();
        let was: Value = serde_json::from_str(t).unwrap();
        assert_eq!(v["dependencies"][0], was["dependencies"][0]);
        assert_eq!(
            v["dependencies"][1]["mod"],
            json!({ "modId": "other", "revisionMin": 1, "revisionMax": -1 })
        );
    }

    #[test]
    fn modio_numbers_are_added_once() {
        let t = r#"{ "name": "Mine", "dependencies": ["777", 888], "url": "" }"#;
        let (a, b, new) = ("777".to_string(), "888".to_string(), "999".to_string());
        assert_eq!(with_modio_ids(t, [&a, &b]), None);
        let v: Value = serde_json::from_str(&with_modio_ids(t, [&a, &new]).unwrap()).unwrap();
        let want = json!({ "name": "Mine", "dependencies": ["777", 888, "999"], "url": "" });
        assert_eq!(v, want);
        for t in [r#"{ "name": "M" }"#, r#"{ "dependencies": null }"#] {
            assert!(with_modio_ids(t, [&new]).unwrap().contains("999"));
        }
        assert_eq!(with_modio_ids("broken", [&new]), None);
    }

    #[test]
    fn lists_every_problem() {
        let v: Value = serde_json::from_str(
            r#"{ "modId": "My Mod", "dependencies": [ {}, { "mod": { "modId": "X" } } ] }"#,
        )
        .unwrap();
        let p = check_mod_json(&v);
        assert_eq!(p.len(), 4, "{p:?}");
        assert!(p[0].contains("try 'my_mod'"));
        let v: Value = serde_json::from_str(&format!(
            r#"{{ "name": "{}", "summary": "{}" }}"#,
            "n".repeat(40),
            "s".repeat(120)
        ))
        .unwrap();
        assert_eq!(check_mod_info(&v).len(), 2);
    }
}
