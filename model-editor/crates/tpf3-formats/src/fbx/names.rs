//! The naming rules of the official editor's FBX import: `#` starts a comment,
//! `|` starts a tag, a name with `/` in it is a path, and `_lodN` is the LOD.

use crate::path::{ResPath, Resolved, Scope};

/// `name[|tag][#comment]`, taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name<'a> {
    pub base: &'a str,
    pub tag: Option<&'a str>,
}

pub fn split(raw: &str) -> Name<'_> {
    let raw = raw.split('#').next().unwrap_or_default().trim();
    match raw.split_once('|') {
        Some((base, tag)) => Name {
            base: base.trim(),
            tag: Some(tag.trim()),
        },
        None => Name {
            base: raw,
            tag: None,
        },
    }
}

/// `body_lod1` → (`body`, 1). A `.001` that Blender put behind it doesn't hide it.
pub fn lod(base: &str) -> (&str, Option<usize>) {
    let name = without_number(base);
    let lower = name.to_ascii_lowercase();
    if let Some(i) = lower.rfind("lod") {
        let digits = lower[i + 3..].trim_start_matches(['_', '-']);
        if let (Ok(n), true) = (digits.parse(), digits.len() < 3) {
            return (name[..i].trim_end_matches(['_', '-', ' ', '.']), Some(n));
        }
    }
    (base, None)
}

/// Without the `.001` that Blender adds to a name that's taken.
pub fn without_number(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((a, n)) if n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()) => a,
        _ => name,
    }
}

/// A name fit for a node: what the scripts of the game take.
pub fn node(base: &str) -> String {
    tidy(base, false)
}

/// A name fit for a file.
pub fn file(base: &str) -> String {
    tidy(base, true)
}

fn tidy(s: &str, lower: bool) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(if lower { c.to_ascii_lowercase() } else { c });
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() {
        "part".into()
    } else {
        out
    }
}

/// The file a name such as `/vehicle/x/msh/w1` or `::/…` stands for.
pub fn path(base: &str, end: &str) -> Option<Resolved> {
    if !base.contains('/') {
        return None;
    }
    let mut r = ResPath::parse(base).ok()?.resolve("", &Scope::Current);
    if !r.content_path.ends_with(end) {
        r.content_path += end;
    }
    Some(r)
}

/// The material type a tag such as `PNOL` stands for, from the wiki's tables.
pub fn material_type(tag: &str) -> Option<&'static str> {
    const CODES: &[(&str, &str)] = &[
        ("P", "PHYSICAL"),
        ("PO", "PHYSICAL_OP"),
        ("PN", "PHYSICAL_NRML_MAP"),
        ("PNC", "PHYSICAL_NRML_MAP_CBLEND"),
        ("PNCD", "PHYSICAL_NRML_MAP_CBLEND_DIRT"),
        ("PNO", "PHYSICAL_NRML_MAP_OP"),
        ("PNCO", "PHYSICAL_NRML_MAP_CBLEND_OP"),
        ("PNUA", "PHYSICAL_NRML_MAP_UV1_AO"),
        ("PNOUA", "PHYSICAL_NRML_MAP_OP_UV1_AO"),
        ("PNOUAM", "PHYSICAL_NRML_MAP_OP_UV1_AO_MASK"),
        ("PNODUAM", "PHYSICAL_NRML_MAP_OP_DIRT_UV1_AO_MASK_DIRT_MASK"),
        ("T", "PHYS_TRANSPARENT"),
        ("TO", "PHYS_TRANSPARENT_OP"),
        ("TUO", "PHYS_TRANSPARENT_UV1_OP"),
        ("TN", "PHYS_TRANSPARENT_NRML_MAP"),
        ("TNO", "PHYS_TRANSPARENT_NRML_MAP_OP"),
        ("TNS", "PHYS_TRANSPARENT_NRML_MAP_SMOOTH_LOD"),
        ("TNUO", "PHYS_TRANSPARENT_NRML_MAP_UV1_OP"),
        ("TNUOS", "PHYS_TRANSPARENT_NRML_MAP_UV1_OP_SMOOTH_LOD"),
        ("TNC", "PHYS_TRANSPARENT_NRML_MAP_CBLEND"),
        ("TNCD", "PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT"),
        ("PNL", "PHYSICAL_NRML_MAP_LIGHT"),
        ("PNOL", "PHYSICAL_NRML_MAP_OP_LIGHT"),
        ("PNOUAL", "PHYSICAL_NRML_MAP_OP_UV1_AO_LIGHT"),
        ("TNL", "PHYS_TRANSPARENT_NRML_MAP_LIGHT"),
        ("TNOUAML", "PHYS_TRANSPARENT_NRML_MAP_OP_UV1_AO_MASK_LIGHT"),
        ("E", "EMISSIVE"),
        ("B", "BILLBOARD"),
        ("BM", "BILLBOARD_MULTI"),
        ("L", "LEAF_CARD"),
        ("PG", "PHYSICAL_GLOSS_ONLY"),
        ("POG", "PHYSICAL_OP_GLOSS_ONLY"),
    ];
    let tag = without_number(tag);
    CODES
        .iter()
        .find(|(c, t)| c.eq_ignore_ascii_case(tag) || t.eq_ignore_ascii_case(tag))
        .map(|(_, t)| *t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_official_rules() {
        assert_eq!(split("window|PNOL#left").base, "window");
        assert_eq!(split("window|PNOL#left").tag, Some("PNOL"));
        assert_eq!(split("middle#borrowed").base, "middle");
        assert_eq!(lod("body_lod1"), ("body", Some(1)));
        assert_eq!(lod("Body_LOD_2.001"), ("Body", Some(2)));
        assert_eq!(lod("explode"), ("explode", None));
        assert_eq!(lod("wheel.001"), ("wheel.001", None));
        assert_eq!(node("wheel.001"), "wheel_001");
        assert_eq!(file("Body Side"), "body_side");
        assert_eq!(
            material_type("pnol.001"),
            Some("PHYSICAL_NRML_MAP_OP_LIGHT")
        );
        let r = path("::/vehicle/waggon/msh/w1", "_lod0.msh").unwrap();
        assert_eq!(r.to_string(), "::/vehicle/waggon/msh/w1_lod0.msh");
        assert_eq!(path("w1", ".msh"), None);
    }
}
