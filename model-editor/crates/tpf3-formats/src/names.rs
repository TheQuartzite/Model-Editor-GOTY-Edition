//! Naming rules from the TPF3 modding wiki.

/// Paths inside `content/` should stay under this many characters.
pub const MAX_PATH_LEN: usize = 100;

/// `modId` may only contain `a-z`, `0-9` and `_`.
pub fn is_valid_mod_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A name that can stand in a script as it is.
pub fn is_lua_name(s: &str) -> bool {
    !s.starts_with(|c: char| c.is_ascii_digit())
        && !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Problems with a file or folder path below `content/`, in plain words.
/// File and folder names should be lowercase `a-z`, `0-9`, `_`, `-` (plus `.` before
/// the extension, and the `@2x` of double-size icons), with no spaces, and the whole path under 100 characters.
pub fn content_path_problems(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    if path.len() >= MAX_PATH_LEN {
        out.push(format!(
            "path is {} characters long; keep it under {MAX_PATH_LEN}",
            path.len()
        ));
    }
    if path.contains(' ') {
        out.push("contains a space".to_string());
    }
    if path.chars().any(|c| c.is_uppercase()) {
        out.push("contains capital letters; TPF3 expects lowercase names".to_string());
    }
    // The base game stores double-size UI pictures as `name@2x.tga`.
    let without_hidpi = path.replace("@2x.", ".");
    let odd: String = without_hidpi
        .chars()
        .filter(|c| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ' ')))
        .collect();
    if !odd.is_empty() {
        let mut odd: Vec<char> = odd.chars().collect();
        odd.sort();
        odd.dedup();
        let list: String = odd.iter().map(|c| format!("'{c}' ")).collect();
        out.push(format!(
            "contains characters TPF3 doesn't allow in names: {}",
            list.trim_end()
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_ids() {
        assert!(is_valid_mod_id("quarter_db_br218"));
        assert!(!is_valid_mod_id("Quarter"));
        assert!(!is_valid_mod_id("a-b"));
        assert!(!is_valid_mod_id(""));
    }

    #[test]
    fn content_paths() {
        assert!(content_path_problems("vehicle/train/br218/mat/body_alb.dds").is_empty());
        assert!(content_path_problems("model/body.msh.blob").is_empty());
        assert!(content_path_problems("vehicle/bus/x/icons/x_icon20@2x.tga").is_empty());
        assert!(!content_path_problems("vehicle/bus/x/icons/x@home.tga").is_empty());
        assert_eq!(content_path_problems("Vehicle/my file.dds").len(), 2);
        assert!(content_path_problems("a/b(1).dds")[0].contains("'(' ')'"));
        assert!(!content_path_problems(&"a".repeat(120)).is_empty());
    }
}
