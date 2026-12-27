//! Start an empty mod: `mod.json`, `_metadata/modinfo.json` and a `content/` folder to
//! fill, as the TPF3 wiki's Mod Definition page lays them out.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::modjson::{Author, ModInfo, ModJson};
use crate::names::is_valid_mod_id;
use crate::write::{is_protected, CommitOptions, WritePlan};

#[derive(Debug, Clone, Default)]
pub struct NewMod {
    pub id: String,
    pub name: String,
    pub summary: String,
    /// Credited as the creator. Empty: nobody is, yet.
    pub author: String,
}

/// Write it into `root`, a folder that doesn't exist yet.
pub fn create(root: &Path, m: &NewMod, protected: &[PathBuf]) -> Result<(), String> {
    if !is_valid_mod_id(&m.id) {
        return Err(format!("'{}' can't be a mod id", m.id));
    }
    if m.name.trim().is_empty() {
        return Err("a mod needs a name".into());
    }
    if is_protected(root, protected) {
        return Err(format!(
            "{} is in the game or Mod Hub folder, which is never written to",
            root.display()
        ));
    }
    if root.exists() {
        return Err(format!("{} is there already", root.display()));
    }
    let author = m.author.trim();
    let info = ModInfo {
        name: m.name.trim().to_string(),
        summary: Some(m.summary.trim().to_string()),
        description: Some(String::new()),
        authors: (!author.is_empty())
            .then(|| Author {
                name: author.to_string(),
                role: Some("CREATOR".into()),
                extra: Default::default(),
            })
            .into_iter()
            .collect(),
        tags: Vec::new(),
        extra: [("url".to_string(), json!(""))].into_iter().collect(),
    };
    let mut w = WritePlan::new();
    w.add(root.join("mod.json"), ModJson::new(&m.id).to_json());
    w.add(root.join("_metadata/modinfo.json"), info.to_json());
    w.commit(&CommitOptions {
        allow_overwrite: false,
        backup_dir: None,
        protected: protected.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    let content = root.join("content");
    std::fs::create_dir_all(&content).map_err(|e| format!("{}: {e}", content.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::validate;
    use crate::workspace::Workspace;
    use serde_json::Value;

    /// The mod.json and modinfo.json of a correct empty mod.
    const MOD_JSON: &str = r#"{
        "dependencies": null, "incompatibilities": null, "modId": "example_mod_1",
        "params": null,
        "postRunScript": { "fileName": "", "params": null },
        "preRunScript": { "fileName": "", "params": null },
        "revision": 1,
        "runScript": { "fileName": "", "params": null }
    }"#;
    const MOD_INFO: &str = r#"{
        "authors": null, "description": "", "name": "example mod",
        "summary": "example summary", "url": ""
    }"#;

    fn example() -> NewMod {
        NewMod {
            id: "example_mod_1".into(),
            name: "example mod".into(),
            summary: "example summary".into(),
            author: String::new(),
        }
    }

    fn read(p: PathBuf) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    /// Unset, null and an empty list all say that there's nothing.
    fn agrees(ours: &Value, wanted: &Value) -> bool {
        match (ours, wanted) {
            (Value::Array(a), Value::Null) => a.is_empty(),
            (Value::Object(a), Value::Object(b)) => b
                .iter()
                .all(|(k, v)| agrees(a.get(k).unwrap_or(&Value::Null), v)),
            _ => ours == wanted,
        }
    }

    #[test]
    fn says_what_a_correct_empty_mod_says() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("example_mod_1");
        create(&root, &example(), &[]).unwrap();
        for (file, wanted) in [("mod.json", MOD_JSON), ("_metadata/modinfo.json", MOD_INFO)] {
            let (ours, wanted) = (read(root.join(file)), serde_json::from_str(wanted).unwrap());
            assert!(agrees(&ours, &wanted), "{file}: {ours:#}");
        }
        assert!(root.join("content").is_dir());
        let issues = validate(&Workspace::new(&root)).issues;
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn credits_its_creator() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("m");
        let m = NewMod {
            author: " Quarter ".into(),
            ..example()
        };
        create(&root, &m, &[]).unwrap();
        let info = read(root.join("_metadata/modinfo.json"));
        assert_eq!(
            info["authors"],
            json!([{ "name": "Quarter", "role": "CREATOR" }])
        );
    }

    #[test]
    fn leaves_what_is_there_alone() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("m");
        std::fs::create_dir(&root).unwrap();
        assert!(create(&root, &example(), &[]).is_err());
        assert!(std::fs::read_dir(&root).unwrap().next().is_none());

        let other = d.path().join("other");
        assert!(create(&other, &example(), &[d.path().to_path_buf()]).is_err());
        let bad = NewMod {
            id: "Not An Id".into(),
            ..example()
        };
        assert!(create(&other, &bad, &[]).is_err());
        assert!(!other.exists());
    }
}
