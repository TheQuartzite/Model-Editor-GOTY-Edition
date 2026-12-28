//! The `.lua` files that describe something other than a vehicle: stations, scenery,
//! tracks, bridges, ground, menu tabs. Only what they point to is read here.
//!
//! Such a file names another one without its `.lua`: `::/a/b.street` is
//! `a/b.street.lua`, and `a/b.script@updateFn` is a function in `a/b.script.lua` or
//! `a/b.script.tl`. Models, materials, animations and textures are named in full.

use std::collections::BTreeSet;

use crate::lua::{string_tokens, ParseError, Span};

/// Definition files by what comes before their `.lua`, and what each describes.
const KINDS: [(&str, &str); 14] = [
    ("bridge", "bridge"),
    ("con", "construction"),
    ("edge", "trackside object"),
    ("grass", "grass"),
    ("gtex", "ground texture"),
    ("metacon", "construction"),
    ("module", "module"),
    ("res", "resource"),
    ("snd", "sound set"),
    ("street", "track or street style"),
    ("street_template", "track or street"),
    ("tmat", "ground material"),
    ("trf", "transformator"),
    ("tunnel", "tunnel"),
];

/// How a file is named in a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    /// In full: `a/b.mdl`.
    InFull,
    /// Without the `.lua` or `.tl` it has on disk.
    WithoutLua,
    /// A picture, which the game keeps as `b@2x.tga` for `b.tga`.
    Picture,
}

/// A file that a definition points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// As written, without the function of a script.
    pub path: String,
    pub span: Span,
    /// What it is, in plain words.
    pub what: &'static str,
    pub named: Named,
}

/// What comes before `.lua` in the name of a definition file. Sound sets aren't
/// counted: [`crate::soundset`] reads those.
pub fn kind(content_path: &str) -> Option<&'static str> {
    let lower = content_path.to_ascii_lowercase();
    let (_, kind) = lower.strip_suffix(".lua")?.rsplit_once('.')?;
    KINDS
        .iter()
        .map(|k| k.0)
        .find(|k| *k == kind && *k != "snd")
}

/// The files that `src` points to, each once. Names that the code puts together
/// from pieces can't be followed and are left out.
pub fn references(src: &str) -> Result<Vec<Reference>, ParseError> {
    let mut seen = BTreeSet::new();
    Ok(string_tokens(src)?
        .into_iter()
        .filter(|t| !t.joined)
        .filter_map(|t| {
            let (path, what, named) = classify(&t.text)?;
            seen.insert(path.to_string()).then(|| Reference {
                path: path.to_string(),
                span: t.span,
                what,
                named,
            })
        })
        .collect())
}

fn classify(text: &str) -> Option<(&str, &'static str, Named)> {
    // Sentences, and patterns for the code to fill in.
    if text.contains([' ', '\n', '%', '{', '*', '$']) {
        return None;
    }
    // A picture may have an @ in its name too: `a@2x.tga`.
    if let Some((path, _)) = text.split_once(".script@") {
        return Some((&text[..path.len() + 7], "script", Named::WithoutLua));
    }
    let name = text.rsplit(['/', ':']).next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    // ".mdl" on its own is something to add to a name.
    if stem.is_empty() {
        return None;
    }
    let ext = ext.to_ascii_lowercase();
    let (what, named) = match ext.as_str() {
        "mdl" => ("model", Named::InFull),
        "mtl" => ("material", Named::InFull),
        "msh" => ("mesh", Named::InFull),
        "ani" => ("animation", Named::InFull),
        "dds" => ("texture", Named::InFull),
        "wav" | "ogg" => ("sound", Named::InFull),
        "lua" | "tl" => ("script", Named::InFull),
        "tga" | "png" => ("picture", Named::Picture),
        "script" => ("script", Named::WithoutLua),
        e => (KINDS.iter().find(|k| k.0 == e)?.1, Named::WithoutLua),
    };
    Some((text, what, named))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_definition_files() {
        assert_eq!(kind("a/b.con.lua"), Some("con"));
        assert_eq!(kind("a/b.Street_Template.lua"), Some("street_template"));
        for other in [
            "a/b.lua",
            "a/b.script.lua",
            "a/b.snd.lua",
            "a/con.lua",
            "b.mdl",
        ] {
            assert_eq!(kind(other), None, "{other}");
        }
    }

    #[test]
    fn finds_what_a_definition_points_to() {
        let src = r#"local dir = "::/bridge/steel/"
function data() return {
    -- "old.mdl"
    name = _("See the model a.mdl"), icon = "ui/a@2x.tga",
    a = dir .. "joined.mdl", b = "none.mdl", c = "none.mdl",
    updateScript = { fileName = "::/bridge/bridge.script@steel.updateFn" },
    style = "my_mod::/track/x.street", climate = { "all.clima" }, ext = ".mdl",
    price = "2.50", pattern = "part_%d.mdl",
} end"#;
        let got: Vec<_> = (references(src).unwrap().into_iter())
            .map(|r| (r.path, r.what, r.named))
            .collect();
        let want = [
            ("ui/a@2x.tga", "picture", Named::Picture),
            ("none.mdl", "model", Named::InFull),
            ("::/bridge/bridge.script", "script", Named::WithoutLua),
            (
                "my_mod::/track/x.street",
                "track or street style",
                Named::WithoutLua,
            ),
        ];
        assert_eq!(got, want.map(|(p, w, n)| (p.to_string(), w, n)));
    }
}
