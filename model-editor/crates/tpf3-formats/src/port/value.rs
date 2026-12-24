//! What an old mod's settings file works out to, and how it is written for TPF3.

use std::collections::BTreeMap;

use crate::lua::quote;
use crate::names::is_lua_name;

/// A value of a settings file, after the file has run.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum V {
    #[default]
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    /// `_("…")`: a text that has translations.
    Tr(String),
    List(Vec<V>),
    Map(BTreeMap<String, V>),
}

impl V {
    pub fn map<const N: usize>(entries: [(&str, V); N]) -> V {
        V::Map(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    }

    pub fn s(text: impl Into<String>) -> V {
        V::Str(text.into())
    }

    pub fn nums(v: &[f64]) -> V {
        V::List(v.iter().map(|x| V::Num(*x)).collect())
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        match self {
            V::Map(m) => m.get(key).filter(|v| **v != V::Nil),
            _ => None,
        }
    }

    /// Follow several keys down.
    pub fn at(&self, path: &[&str]) -> Option<&V> {
        path.iter().try_fold(self, |v, k| v.get(k))
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        match self {
            V::Map(m) => m.get_mut(key),
            _ => None,
        }
    }

    /// Put a value in, turning an empty table into one with names.
    pub fn set(&mut self, key: &str, v: V) {
        if !matches!(self, V::Map(_)) {
            *self = V::Map(BTreeMap::new());
        }
        if let V::Map(m) = self {
            m.insert(key.to_string(), v);
        }
    }

    pub fn take(&mut self, key: &str) -> Option<V> {
        match self {
            V::Map(m) => m.remove(key).filter(|v| *v != V::Nil),
            _ => None,
        }
    }

    pub fn list(&self) -> &[V] {
        match self {
            V::List(v) => v,
            _ => &[],
        }
    }

    pub fn list_mut(&mut self) -> &mut [V] {
        match self {
            V::List(v) => v,
            _ => &mut [],
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            V::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn index(&self) -> Option<usize> {
        self.num()
            .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n < 1e9)
            .map(|n| n as usize)
    }

    pub fn bool(&self) -> Option<bool> {
        match self {
            V::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The text of a string, translated or not.
    pub fn text(&self) -> Option<&str> {
        match self {
            V::Str(s) | V::Tr(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            V::Nil => true,
            V::List(v) => v.is_empty(),
            V::Map(m) => m.is_empty(),
            V::Str(s) | V::Tr(s) => s.is_empty(),
            _ => false,
        }
    }

    /// The sixteen numbers of a matrix. One number too many is forgiven, as the old
    /// games did; it is nearly always a 0 before the last 1.
    pub fn matrix(&self) -> Option<[f64; 16]> {
        let mut n: Vec<f64> = self.list().iter().filter_map(V::num).collect();
        if n.len() == 17 {
            n.remove(15);
        }
        n.try_into().ok()
    }

    /// The numbers of a list that all are.
    pub fn numbers(&self) -> Vec<f64> {
        self.list().iter().filter_map(V::num).collect()
    }

    /// A whole settings file that returns this value.
    pub fn to_file(&self) -> String {
        let mut s = String::from("function data()\nreturn ");
        self.write(&mut s, 0);
        s.push_str("\nend\n");
        s
    }

    fn is_plain(&self) -> bool {
        !matches!(self, V::List(_) | V::Map(_))
    }

    fn write(&self, out: &mut String, depth: usize) {
        match self {
            V::Nil => out.push_str("nil"),
            V::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            V::Num(n) => out.push_str(&number(*n)),
            V::Str(s) => out.push_str(&quote(s)),
            V::Tr(s) => {
                out.push_str("_(");
                out.push_str(&quote(s));
                out.push(')');
            }
            V::List(v) if v.iter().all(V::is_plain) => {
                out.push_str("{ ");
                for x in v {
                    x.write(out, depth);
                    out.push_str(", ");
                }
                out.push('}');
            }
            V::List(v) => block(out, depth, v.iter().map(|x| (None, x))),
            V::Map(m) if m.is_empty() => out.push_str("{ }"),
            V::Map(m) => block(
                out,
                depth,
                m.iter()
                    .filter(|(_, x)| **x != V::Nil)
                    .map(|(k, x)| (Some(k.as_str()), x)),
            ),
        }
    }
}

fn block<'a>(
    out: &mut String,
    depth: usize,
    entries: impl Iterator<Item = (Option<&'a str>, &'a V)>,
) {
    out.push_str("{\n");
    for (key, v) in entries {
        out.extend(std::iter::repeat_n('\t', depth + 1));
        match key {
            Some(k) if is_lua_name(k) && !is_keyword(k) => {
                out.push_str(k);
                out.push_str(" = ");
            }
            Some(k) => {
                out.push('[');
                out.push_str(&quote(k));
                out.push_str("] = ");
            }
            None => {}
        }
        v.write(out, depth + 1);
        out.push_str(",\n");
    }
    out.extend(std::iter::repeat_n('\t', depth));
    out.push('}');
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "and"
            | "break"
            | "do"
            | "else"
            | "elseif"
            | "end"
            | "false"
            | "for"
            | "function"
            | "goto"
            | "if"
            | "in"
            | "local"
            | "nil"
            | "not"
            | "or"
            | "repeat"
            | "return"
            | "then"
            | "true"
            | "until"
            | "while"
    )
}

/// The shortest way to write a number. The games keep single precision, so the noise
/// behind it (`44.444442749023`) is left out.
pub fn number(n: f64) -> String {
    if !n.is_finite() {
        return "0".into();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let f = n as f32;
    if f.abs() < f32::EPSILON {
        return "0".into();
    }
    format!("{f}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lua::LuaFile;

    #[test]
    fn numbers_are_short_and_exact_enough() {
        for (n, s) in [
            (1.0, "1"),
            (-0.0, "0"),
            (44.444442749023, "44.444443"),
            (6.123e-17, "0"),
            (0.1, "0.1"),
            (-2.5, "-2.5"),
            (f64::NAN, "0"),
        ] {
            assert_eq!(number(n), s);
        }
    }

    #[test]
    fn a_written_file_reads_back() {
        let v = V::map([
            ("name", V::Tr("a \"b\"\nc".into())),
            ("end", V::Num(3.0)),
            ("gone", V::Nil),
            ("empty", V::List(vec![])),
            (
                "list",
                V::List(vec![V::nums(&[1.0, 2.5]), V::map([("x", V::Bool(true))])]),
            ),
        ]);
        let text = v.to_file();
        let f = LuaFile::parse(&text).unwrap();
        let t = f.table();
        assert_eq!(t.get_number("end"), Some(3.0));
        assert!(t.get("gone").is_none());
        assert_eq!(t.get_table("list").unwrap().array().count(), 2);
        assert_eq!(t.get("name").unwrap().as_text(), Some("a \"b\"\nc"));
    }

    #[test]
    fn a_matrix_with_a_stray_zero_is_mended() {
        let mut n = vec![0.0; 17];
        n[16] = 1.0;
        n[12] = 5.0;
        let m = V::nums(&n).matrix().unwrap();
        assert_eq!((m[12], m[15]), (5.0, 1.0));
        assert!(V::nums(&n[..9]).matrix().is_none());
    }
}
