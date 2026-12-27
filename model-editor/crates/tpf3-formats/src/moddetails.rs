//! What players see of a mod: its name, summary, description and creators, from
//! `_metadata/modinfo.json` (and `_metadata/description.html`, which replaces the
//! description when it exists).
//!
//! Saving re-reads the file and sets only the fields that were changed, so tags,
//! mod.io ids and anything else in it stay, also when something else wrote to the
//! file in the meantime.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::workspace::ModFolder;

/// Name, summary and description in one language.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Texts {
    pub name: String,
    pub summary: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Creator {
    pub name: String,
    pub role: String,
    /// The entry as it was read, so fields the editor doesn't know stay.
    entry: Map<String, Value>,
}

impl Creator {
    pub fn new(name: impl Into<String>, role: impl Into<String>) -> Self {
        Creator {
            name: name.into(),
            role: role.into(),
            entry: Map::new(),
        }
    }

    fn to_value(&self) -> Value {
        let mut e = self.entry.clone();
        set_text(&mut e, "name", self.name.trim());
        set_text(&mut e, "role", self.role.trim());
        Value::Object(e)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub texts: Texts,
    pub creators: Vec<Creator>,
    /// The Mod Hub's categories it is listed in. See [`crate::publish::TAGS`].
    pub tags: Vec<String>,
    /// Language code (e.g. `de`) → the texts players with that language see.
    pub translations: Vec<(String, Texts)>,
    /// `description.html`, if the mod has one. The game then ignores `description`.
    pub html: Option<String>,
}

/// One file a save writes: its text before (`None`: a new file) and after.
#[derive(Debug, Clone, PartialEq)]
pub struct FileChange {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: String,
}

pub fn html_path(root: &Path) -> PathBuf {
    root.join("_metadata").join("description.html")
}

pub(crate) fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read {}: {e}", path.display())),
    }
}

fn parse(text: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("modinfo.json isn't a JSON object `{ ... }`".into()),
        Err(e) => Err(format!("modinfo.json isn't valid JSON: {e}")),
    }
}

fn text_of(m: &Map<String, Value>, key: &str) -> String {
    m.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn texts_of(m: &Map<String, Value>) -> Texts {
    Texts {
        name: text_of(m, "name"),
        summary: text_of(m, "summary"),
        description: text_of(m, "description"),
    }
}

/// Set a text field in place. An empty text doesn't add a field that wasn't there.
fn set_text(m: &mut Map<String, Value>, key: &str, value: &str) {
    if !value.is_empty() || m.contains_key(key) {
        m.insert(key.into(), Value::String(value.into()));
    }
}

fn set_texts(m: &mut Map<String, Value>, old: &Texts, new: &Texts) {
    for (key, a, b) in [
        ("name", &old.name, &new.name),
        ("summary", &old.summary, &new.summary),
        ("description", &old.description, &new.description),
    ] {
        if a != b {
            set_text(m, key, b);
        }
    }
}

/// Read a mod's details. A mod without a modinfo.json reads as empty details.
pub fn load(root: &Path) -> Result<Details, String> {
    let info = match read_optional(&ModFolder::new(root).mod_info_path())? {
        Some(t) => parse(&t)?,
        None => Map::new(),
    };
    let creators = info
        .get("authors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|a| match a {
            Value::Object(m) => Creator {
                name: text_of(m, "name"),
                role: text_of(m, "role"),
                entry: m.clone(),
            },
            other => Creator::new(other.as_str().unwrap_or_default(), ""),
        })
        .collect();
    let translations = info
        .get("localization")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(lang, v)| Some((lang.clone(), texts_of(v.as_object()?))))
        .collect();
    let tags = (info.get("tags").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_string))
        .collect();
    Ok(Details {
        texts: texts_of(&info),
        creators,
        tags,
        translations,
        html: read_optional(&html_path(root))?,
    })
}

/// The files to write to turn `old` (as loaded) into `new`. Reads the files again,
/// so only the fields that differ between the two are touched.
pub fn plan(root: &Path, old: &Details, new: &Details) -> Result<Vec<FileChange>, String> {
    let mut out = Vec::new();
    let path = ModFolder::new(root).mod_info_path();
    let before = read_optional(&path)?;
    let mut info = match &before {
        Some(t) => parse(t)?,
        None => Map::new(),
    };
    let original = info.clone();
    set_texts(&mut info, &old.texts, &new.texts);
    if old.creators != new.creators {
        let list = new
            .creators
            .iter()
            .filter(|c| !c.name.trim().is_empty())
            .map(Creator::to_value)
            .collect();
        info.insert("authors".into(), Value::Array(list));
    }
    if old.tags != new.tags {
        let list = new.tags.iter().cloned().map(Value::String).collect();
        info.insert("tags".into(), Value::Array(list));
    }
    for (lang, texts) in &new.translations {
        let Some((_, was)) = old.translations.iter().find(|(l, _)| l == lang) else {
            continue;
        };
        if was == texts {
            continue;
        }
        let entry = info
            .get_mut("localization")
            .and_then(|l| l.get_mut(lang))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| {
                format!("the '{lang}' translation is no longer in modinfo.json; reload it first")
            })?;
        set_texts(entry, was, texts);
    }
    if info != original {
        let after = write_like(before.as_deref(), &info);
        out.push(FileChange {
            path,
            before,
            after,
        });
    }
    if let (true, Some(html)) = (old.html != new.html, &new.html) {
        let path = html_path(root);
        out.push(FileChange {
            before: read_optional(&path)?,
            path,
            after: html.clone(),
        });
    }
    Ok(out)
}

/// JSON text with the indentation and line endings of the file it replaces.
pub(crate) fn write_like(before: Option<&str>, m: &Map<String, Value>) -> String {
    let indent = before
        .into_iter()
        .flat_map(str::lines)
        .map(|l| &l[..l.len() - l.trim_start_matches([' ', '\t']).len()])
        .find(|i| !i.is_empty())
        .unwrap_or("  ");
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(
        &mut buf,
        serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes()),
    );
    m.serialize(&mut ser).expect("plain data always serializes");
    let mut s = String::from_utf8(buf).expect("JSON is UTF-8");
    if before.is_none_or(|b| b.ends_with('\n')) {
        s.push('\n');
    }
    if before.is_some_and(|b| b.contains("\r\n")) {
        s = s.replace('\n', "\r\n");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "{\n\t\"name\": \"Class 99\",\n\t\"description\": \"Old\\ntext\",\n\t\"authors\": [\n\t\t{\n\t\t\t\"name\": \"jdoe\",\n\t\t\t\"role\": \"CREATOR\",\n\t\t\t\"steamId\": 76561198000000001\n\t\t}\n\t],\n\t\"tags\": [\n\t\t\"Train\"\n\t],\n\t\"modioId\": 12345,\n\t\"localization\": {\n\t\t\"de\": {\n\t\t\t\"name\": \"Baureihe 99\"\n\t\t}\n\t}\n}";

    fn setup(info: Option<&str>) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("_metadata")).unwrap();
        if let Some(t) = info {
            fs::write(d.path().join("_metadata/modinfo.json"), t).unwrap();
        }
        d
    }

    #[test]
    fn changes_only_what_was_edited() {
        let d = setup(Some(INFO));
        let old = load(d.path()).unwrap();
        assert!(plan(d.path(), &old, &old).unwrap().is_empty());

        let mut new = old.clone();
        new.texts.name = "Class 99 MSR".into();
        new.creators.push(Creator::new("Quarter", "CREATOR"));
        new.creators.push(Creator::new("  ", "CREATOR"));
        assert_eq!(old.tags, ["Train"]);
        new.tags = vec!["Locomotive".into()];
        let c = plan(d.path(), &old, &new).unwrap();
        assert_eq!(c.len(), 1);
        let want = INFO
            .replace("\"Class 99\"", "\"Class 99 MSR\"")
            .replace("\"Train\"", "\"Locomotive\"")
            .replace(
                "\n\t\t}\n\t],\n\t\"tags\"",
                "\n\t\t},\n\t\t{\n\t\t\t\"name\": \"Quarter\",\n\t\t\t\"role\": \"CREATOR\"\n\t\t}\n\t],\n\t\"tags\"",
            );
        assert_eq!(c[0].after, want);
    }

    #[test]
    fn keeps_what_something_else_wrote_meanwhile() {
        let d = setup(Some(INFO));
        let old = load(d.path()).unwrap();
        fs::write(
            d.path().join("_metadata/modinfo.json"),
            INFO.replace("12345", "999").replace("Old", "Newer"),
        )
        .unwrap();
        let mut new = old.clone();
        new.texts.name = "X".into();
        let after = &plan(d.path(), &old, &new).unwrap()[0].after;
        assert!(after.contains("999") && after.contains("Newer") && after.contains("\"X\""));
    }

    #[test]
    fn translations_and_html() {
        let d = setup(Some(INFO));
        fs::write(d.path().join("_metadata/description.html"), "<p>a</p>").unwrap();
        let old = load(d.path()).unwrap();
        assert_eq!(old.html.as_deref(), Some("<p>a</p>"));
        let mut new = old.clone();
        new.translations[0].1.name = "BR 99".into();
        new.html = Some("<p>b</p>".into());
        let c = plan(d.path(), &old, &new).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].after, INFO.replace("Baureihe 99", "BR 99"));
        assert_eq!(c[1].after, "<p>b</p>");
    }

    #[test]
    fn makes_a_missing_file_and_refuses_a_broken_one() {
        let d = setup(None);
        let old = load(d.path()).unwrap();
        let mut new = old.clone();
        new.texts.name = "New".into();
        let c = plan(d.path(), &old, &new).unwrap();
        assert_eq!(c[0].before, None);
        assert_eq!(c[0].after, "{\n  \"name\": \"New\"\n}\n");

        let d = setup(Some("{ \"name\": "));
        assert!(load(d.path()).unwrap_err().contains("valid JSON"));
    }
}
