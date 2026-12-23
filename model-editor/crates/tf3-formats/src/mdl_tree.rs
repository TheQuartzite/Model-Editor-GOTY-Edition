//! Changing any value of a `.mdl` by its place in the table: set, add, copy and
//! remove. Each edit touches only the text of that value, and is read back before
//! it counts, so an odd layout is refused rather than damaged.

use crate::lua::{quote, Edits, Node, Span, Table, Value};
use crate::mdl::Mdl;
use crate::mdl_edit::{num, remove_field, set_field};

/// One step down from a table.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    Key(String),
    /// Position among the unnamed entries, from 0.
    Index(usize),
}

/// `metadata.cost.price` as steps.
pub fn keys(path: &str) -> Vec<Step> {
    path.split('.').map(|k| Step::Key(k.into())).collect()
}

pub fn child<'a>(n: &'a Node, step: &Step) -> Option<&'a Node> {
    let t = n.as_table()?;
    match step {
        Step::Key(k) => t.get(k),
        Step::Index(i) => t.array().nth(*i),
    }
}

pub fn at<'a>(root: &'a Node, path: &[Step]) -> Option<&'a Node> {
    path.iter().try_fold(root, child)
}

/// `metadata.engines[1].power`, counting from 1 like Lua.
pub fn path_text(path: &[Step]) -> String {
    let mut s = String::new();
    for p in path {
        match p {
            Step::Key(k) => {
                if !s.is_empty() {
                    s.push('.');
                }
                s.push_str(k);
            }
            Step::Index(i) => s.push_str(&format!("[{}]", i + 1)),
        }
    }
    s
}

/// The entries of a table with the step to each. Entries with computed keys
/// (`[1 + 2] = …`) are left out: they can't be reached by a step.
pub fn entries(t: &Table) -> Vec<(Step, &Node)> {
    let mut i = 0;
    t.entries
        .iter()
        .filter_map(|e| {
            let step = match &e.key {
                crate::lua::Key::Name(n) => Step::Key(n.clone()),
                crate::lua::Key::Expr(k) => Step::Key(k.as_str()?.to_string()),
                crate::lua::Key::Index(_) => {
                    i += 1;
                    Step::Index(i - 1)
                }
            };
            Some((step, &e.value))
        })
        .collect()
}

fn parse(src: &str) -> Result<Mdl, String> {
    Mdl::parse(src).map_err(|e| e.to_string())
}

/// Apply an edit and make sure it did what was meant.
fn checked(src: &str, e: &Edits, ok: impl FnOnce(&str, &Node) -> bool) -> Result<String, String> {
    let out = e.apply(src).map_err(|e| e.to_string())?;
    let m = Mdl::parse(out.as_str()).map_err(|e| format!("that would break the file: {e}"))?;
    if !ok(&out, &m.file.root) {
        return Err("the file has an unusual layout there, so it was left alone".into());
    }
    Ok(out)
}

/// Set the value at `path` (Lua text), making the tables on the way, or with
/// `None` take the key out. Returns the new file text.
pub fn set_at(src: &str, path: &[Step], value: Option<&str>) -> Result<String, String> {
    let mdl = parse(src)?;
    let root = &mdl.file.root;
    let mut e = Edits::new();
    let mut have = 0;
    let mut n = root;
    while let Some(c) = path.get(have).and_then(|s| child(n, s)) {
        n = c;
        have += 1;
    }
    match (&path[have..], value) {
        ([], Some(v)) => e.replace(n.span, v),
        ([], None) => {
            let (Some(parent), Some(Step::Key(k))) =
                (at(root, &path[..path.len().max(1) - 1]), path.last())
            else {
                return Err("that value can't be taken out".into());
            };
            remove_field(&mut e, src, parent, k);
        }
        (_, None) => return Ok(src.to_string()),
        ([Step::Key(first), rest @ ..], Some(v)) => {
            if n.as_table().is_none() {
                return Err(format!(
                    "the file computes the block that \"{first}\" belongs in, so it can't be added here"
                ));
            }
            let mut text = v.to_string();
            for s in rest.iter().rev() {
                let Step::Key(k) = s else {
                    return Err("that list entry is no longer in the file".into());
                };
                text = format!("{{ {k} = {text}, }}");
            }
            set_field(&mut e, src, n, first, &text);
        }
        ([Step::Index(_), ..], _) => {
            return Err("that list entry is no longer in the file; open the model again".into())
        }
    }
    checked(src, &e, |out, root| {
        let now = at(root, path);
        match value {
            Some(v) => now.is_some_and(|n| &out[n.span.start..n.span.end] == v),
            None => now.is_none(),
        }
    })
}

fn list_len(root: &Node, list: &[Step]) -> Option<usize> {
    Some(at(root, list)?.as_table()?.array().count())
}

/// Add `value` (Lua text) at the end of the list at `list`, which is made if it's
/// not there.
pub fn push_item(src: &str, list: &[Step], value: &str) -> Result<String, String> {
    let mdl = parse(src)?;
    let Some(node) = at(&mdl.file.root, list) else {
        return set_at(src, list, Some(&format!("{{ {value}, }}")));
    };
    let t = node
        .as_table()
        .ok_or("the file computes that list, so nothing can be added here")?;
    let before = t.array().count();
    let mut e = Edits::new();
    match t.entries.last() {
        Some(last) => {
            let p = last.value.span.end;
            e.replace(Span { start: p, end: p }, format!(", {value}"));
        }
        None => {
            let p = node.span.start + 1;
            e.replace(Span { start: p, end: p }, format!(" {value},"));
        }
    }
    checked(src, &e, |_, root| list_len(root, list) == Some(before + 1))
}

/// Put a copy of the list entry at `path` right after it.
pub fn duplicate_item(src: &str, path: &[Step]) -> Result<String, String> {
    let mdl = parse(src)?;
    let (Some(Step::Index(_)), Some(n)) = (path.last(), at(&mdl.file.root, path)) else {
        return Err("only list entries can be copied".into());
    };
    let list = &path[..path.len() - 1];
    let before = list_len(&mdl.file.root, list).unwrap_or(0);
    let mut e = Edits::new();
    let p = n.span.end;
    e.replace(
        Span { start: p, end: p },
        format!(", {}", &src[n.span.start..p]),
    );
    checked(src, &e, |_, root| list_len(root, list) == Some(before + 1))
}

/// Take out the value at `path`: a key, or a list entry (the ones after it move up).
pub fn remove(src: &str, path: &[Step]) -> Result<String, String> {
    if !matches!(path.last(), Some(Step::Index(_))) {
        return set_at(src, path, None);
    }
    let mdl = parse(src)?;
    let n = at(&mdl.file.root, path).ok_or("that list entry is no longer in the file")?;
    let list = &path[..path.len() - 1];
    let before = list_len(&mdl.file.root, list).unwrap_or(0);
    let mut end = n.span.end;
    let rest = &src[end..];
    let trimmed = rest.trim_start();
    if trimmed.starts_with([',', ';']) {
        end += rest.len() - trimmed.len() + 1;
    }
    let mut e = Edits::new();
    e.replace(
        Span {
            start: n.span.start,
            end,
        },
        "",
    );
    checked(src, &e, |_, root| list_len(root, list) == Some(before - 1))
}

/// How a value can be shown and typed on one line.
#[derive(Debug, Clone, PartialEq)]
pub enum Leaf {
    /// A text; `translated` when it's written `_("…")`.
    Text {
        text: String,
        translated: bool,
    },
    Number(String),
    Flag(bool),
    /// A list of numbers only, such as a colour, position or matrix.
    Numbers(String),
    /// Anything else, as Lua text.
    Lua(String),
}

/// `None` for a table, which has entries of its own.
pub fn leaf(src: &str, n: &Node) -> Option<Leaf> {
    let raw = || src[n.span.start..n.span.end].to_string();
    Some(match &n.value {
        Value::Str(s) => Leaf::Text {
            text: s.clone(),
            translated: false,
        },
        Value::Call { .. } if n.as_text().is_some() => Leaf::Text {
            text: n.as_text().unwrap_or_default().to_string(),
            translated: true,
        },
        Value::Number(_) => Leaf::Number(raw()),
        Value::Bool(b) => Leaf::Flag(*b),
        Value::Table(t) => {
            let v: Option<Vec<String>> = t.array().map(|n| n.as_number().map(num)).collect();
            match v {
                Some(v) if !v.is_empty() && v.len() == t.entries.len() => {
                    Leaf::Numbers(v.join(", "))
                }
                _ => return None,
            }
        }
        Value::Nil | Value::Call { .. } | Value::Raw => Leaf::Lua(raw()),
    })
}

impl Leaf {
    /// Lua text for `typed`, keeping this value's kind.
    pub fn typed(&self, typed: &str) -> Result<String, String> {
        let t = typed.trim();
        Ok(match self {
            Leaf::Text {
                translated: true, ..
            } if !typed.is_empty() => format!("_({})", quote(typed)),
            Leaf::Text { .. } => quote(typed),
            Leaf::Number(_) => {
                num(crate::mdl_details::number(t)
                    .ok_or_else(|| format!("\"{t}\" isn't a number"))?)
            }
            Leaf::Flag(_) => t.to_string(),
            Leaf::Numbers(_) => {
                let v: Option<Vec<String>> = t
                    .split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(|p| p.parse::<f64>().ok().filter(|v| v.is_finite()).map(num))
                    .collect();
                match v {
                    Some(v) if !v.is_empty() => format!("{{ {}, }}", v.join(", ")),
                    _ => {
                        return Err(
                            "write numbers with commas between them, such as 1, 0.5, 0".into()
                        )
                    }
                }
            }
            Leaf::Lua(_) => lua_value(t)?,
        })
    }
}

/// Check that `t` is one Lua value. Bare words are taken as text.
pub fn lua_value(t: &str) -> Result<String, String> {
    let t = t.trim();
    if t.is_empty() {
        return Err("type a value first".into());
    }
    let word = t.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '/' | ':' | '.'))
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '/' | '.' | ':' | '-'))
        && !matches!(t, "true" | "false" | "nil")
        && t.parse::<f64>().is_err();
    if word {
        return Ok(quote(t));
    }
    let file = crate::lua::LuaFile::parse(format!("return {{ v = {t} }}"))
        .map_err(|_| format!("{t} isn't a Lua value"))?;
    match file.table().entries.as_slice() {
        [one] if file.text(one.value.span) == t => Ok(t.to_string()),
        _ => Err(format!("{t} isn't one Lua value")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "function data() return {\n\tmetadata = {\n\t\tlist = { { a = 1 }, -- one\n\t\t\t{ a = 2 } -- two\n\t\t},\n\t\tv = { 1, 0.5, 0, },\n\t\tname = _(\"X\"),\n\t\tnone = { },\n\t\tsum = 1 + 2,\n\t},\n} end\n";

    fn get(src: &str, p: &[Step]) -> String {
        let m = Mdl::parse(src).unwrap();
        let n = at(&m.file.root, p).unwrap();
        src[n.span.start..n.span.end].to_string()
    }

    #[test]
    fn list_entries() {
        let list = keys("metadata.list");
        let i = |k| [list.clone(), vec![Step::Index(k)]].concat();
        let s = push_item(SRC, &list, "{ a = 3 }").unwrap();
        assert_eq!(get(&s, &i(2)), "{ a = 3 }");
        assert!(s.contains("-- one") && s.contains("-- two"));
        let s = duplicate_item(&s, &i(0)).unwrap();
        assert_eq!(
            (get(&s, &i(1)), get(&s, &i(2))),
            ("{ a = 1 }".into(), "{ a = 2 }".into())
        );
        let s = remove(&remove(&s, &i(1)).unwrap(), &i(2)).unwrap();
        assert_eq!(get(&s, &i(1)), "{ a = 2 }");
        let s = push_item(SRC, &keys("metadata.none"), "4").unwrap();
        assert_eq!(get(&s, &keys("metadata.none")), "{ 4, }");
        let s = push_item(SRC, &keys("metadata.p.q"), "4").unwrap();
        assert_eq!(get(&s, &keys("metadata.p.q")), "{ 4, }");
        assert_eq!(path_text(&i(1)), "metadata.list[2]");
    }

    #[test]
    fn leaves() {
        let m = Mdl::parse(SRC).unwrap();
        let l = |k: &str| leaf(SRC, at(&m.file.root, &keys(k)).unwrap());
        assert_eq!(l("metadata.list"), None);
        let v = l("metadata.v").unwrap();
        assert_eq!(v, Leaf::Numbers("1, 0.5, 0".into()));
        assert_eq!(v.typed("1, 2").unwrap(), "{ 1, 2, }");
        assert!(v.typed("1, b").is_err());
        assert_eq!(
            l("metadata.name").unwrap().typed("A \"b\"").unwrap(),
            "_(\"A \\\"b\\\"\")"
        );
        assert_eq!(l("metadata.sum"), Some(Leaf::Lua("1 + 2".into())));
    }

    #[test]
    fn typed_lua() {
        assert_eq!(lua_value("12.5").unwrap(), "12.5");
        assert_eq!(lua_value("true").unwrap(), "true");
        assert_eq!(lua_value("RootNode").unwrap(), "\"RootNode\"");
        assert_eq!(lua_value("{ 1, 2 }").unwrap(), "{ 1, 2 }");
        assert!(lua_value("1, x = 2").is_err());
        assert!(lua_value("{ 1").is_err());
        assert!(lua_value("1 } , { 2").is_err());
        assert!(lua_value("1 -- x").is_err());
    }
}
