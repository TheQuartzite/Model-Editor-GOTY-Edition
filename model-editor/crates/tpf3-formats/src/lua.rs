//! A small, forgiving reader for the Lua data files TPF3 uses (`.mdl`, `.mtl`, `.msh`).
//!
//! These files look like `function data() return { ... } end`. We do not run them.
//! Instead we read the returned table literal and remember the exact byte span of
//! every value, so edits can replace just those bytes. Everything else in the file
//! (comments, formatting, helper code we don't understand) is left untouched.
//!
//! Values we can't interpret (arithmetic, calls to helper modules, closures) are kept
//! as [`Value::Raw`]: we know where they start and end, we just don't evaluate them.

use std::fmt;

/// Byte range in the source text, `start..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    Str(String),
    Table(Table),
    /// A simple call such as `_("NAME")`: a plain function name and readable arguments.
    Call {
        func: String,
        args: Vec<Node>,
    },
    /// Something we don't evaluate. Its text is `&src[node.span]`.
    Raw,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub value: Value,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    /// `name = value`
    Name(String),
    /// Positional entry; 1-based like Lua.
    Index(usize),
    /// `[expr] = value`
    Expr(Box<Node>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: Key,
    pub value: Node,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    pub entries: Vec<Entry>,
}

impl Table {
    /// Value of `name = ...` (or `["name"] = ...`).
    pub fn get(&self, name: &str) -> Option<&Node> {
        self.entries.iter().find_map(|e| match &e.key {
            Key::Name(n) if n == name => Some(&e.value),
            Key::Expr(k) if matches!(&k.value, Value::Str(s) if s == name) => Some(&e.value),
            _ => None,
        })
    }

    pub fn get_table(&self, name: &str) -> Option<&Table> {
        self.get(name).and_then(Node::as_table)
    }

    pub fn get_str(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Node::as_str)
    }

    pub fn get_number(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(Node::as_number)
    }

    /// Positional entries, in order.
    pub fn array(&self) -> impl Iterator<Item = &Node> {
        self.entries.iter().filter_map(|e| match e.key {
            Key::Index(_) => Some(&e.value),
            _ => None,
        })
    }

    /// Named entries (`name = …` or `["name"] = …`), in order.
    pub fn named(&self) -> impl Iterator<Item = (&str, &Node)> {
        self.entries.iter().filter_map(|e| match &e.key {
            Key::Name(n) => Some((n.as_str(), &e.value)),
            Key::Expr(k) => match &k.value {
                Value::Str(s) => Some((s.as_str(), &e.value)),
                _ => None,
            },
            _ => None,
        })
    }
}

impl Node {
    pub fn as_table(&self) -> Option<&Table> {
        match &self.value {
            Value::Table(t) => Some(t),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match &self.value {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_number(&self) -> Option<f64> {
        match &self.value {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }
    /// A string, or the string inside a translation call `_("...")`.
    pub fn as_text(&self) -> Option<&str> {
        match &self.value {
            Value::Str(s) => Some(s),
            Value::Call { func, args } if func == "_" && args.len() == 1 => args[0].as_str(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub message: String,
    pub offset: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.offset)
    }
}

impl std::error::Error for ParseError {}

fn err<T>(message: impl Into<String>, offset: usize) -> Result<T, ParseError> {
    Err(ParseError {
        message: message.into(),
        offset,
    })
}

/// A parsed data file: the original text plus the table its `data()` function returns.
#[derive(Debug, Clone)]
pub struct LuaFile {
    pub src: String,
    pub root: Node,
}

impl LuaFile {
    pub fn parse(src: impl Into<String>) -> Result<Self, ParseError> {
        let src = src.into();
        let tokens = tokenize(&src)?;
        let root = Parser {
            toks: &tokens,
            pos: 0,
        }
        .parse_file()?;
        Ok(LuaFile { src, root })
    }

    /// The returned table. Always a table: parsing fails otherwise.
    pub fn table(&self) -> &Table {
        self.root.as_table().expect("root is always a table")
    }

    pub fn text(&self, span: Span) -> &str {
        &self.src[span.start..span.end]
    }

    /// 1-based line and column for a byte offset.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        line_col(&self.src, offset)
    }

    /// Every string value in the returned table (including inside simple calls),
    /// in file order. Table keys are not included.
    pub fn all_strings(&self) -> Vec<(&str, Span)> {
        fn visit<'a>(n: &'a Node, out: &mut Vec<(&'a str, Span)>) {
            match &n.value {
                Value::Str(s) => out.push((s, n.span)),
                Value::Table(t) => t.entries.iter().for_each(|e| visit(&e.value, out)),
                Value::Call { args, .. } => args.iter().for_each(|a| visit(a, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        visit(&self.root, &mut out);
        out
    }
}

pub fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset.min(src.len())];
    let line = before.matches('\n').count() + 1;
    let col = before
        .rfind('\n')
        .map_or(before.len(), |i| before.len() - i - 1)
        + 1;
    (line, col)
}

/// Collects byte-span replacements and applies them in one go, leaving the rest of
/// the text exactly as it was.
#[derive(Debug, Default, Clone)]
pub struct Edits {
    edits: Vec<(Span, String)>,
}

impl Edits {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn replace(&mut self, span: Span, text: impl Into<String>) {
        self.edits.push((span, text.into()));
    }

    /// Replace a string value, quoting it properly.
    pub fn replace_string(&mut self, span: Span, value: &str) {
        self.replace(span, quote(value));
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    pub fn len(&self) -> usize {
        self.edits.len()
    }

    /// Apply all edits. Fails if two edits overlap.
    pub fn apply(&self, src: &str) -> Result<String, ParseError> {
        let mut edits = self.edits.clone();
        edits.sort_by_key(|(s, _)| (s.start, s.end));
        let mut out = String::with_capacity(src.len());
        let mut cursor = 0;
        for (span, text) in &edits {
            if span.start < cursor {
                return err("two edits overlap", span.start);
            }
            if span.end > src.len() || span.start > span.end {
                return err("edit is outside the file", span.start);
            }
            out.push_str(&src[cursor..span.start]);
            out.push_str(text);
            cursor = span.end;
        }
        out.push_str(&src[cursor..]);
        Ok(out)
    }
}

/// Quote a string as a Lua double-quoted literal.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\{}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A function call that stands on its own (or fills a local) in `data()`, such as
/// `soundsetutil.addEvent(data, "horn", { "horn.wav" }, 50.0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct CallStatement {
    /// The name as written, `soundsetutil.addEvent`.
    pub func: String,
    pub args: Vec<Node>,
    /// The call alone, from its name to its closing parenthesis.
    pub span: Span,
    /// The variable it fills: `data` in `local data = soundsetutil.makeSoundSet()`.
    pub assigned: Option<String>,
}

/// The calls `data()` makes one after the other, for files that build their table
/// in code instead of returning it as a literal.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CallList {
    pub calls: Vec<CallStatement>,
    /// Where the closing `return` starts.
    pub return_at: Option<usize>,
    /// Names of the functions called inside loops, conditions and inner functions.
    pub nested: Vec<String>,
}

/// Read the [`CallList`] of a file. Nothing is run.
pub fn call_list(src: &str) -> Result<CallList, ParseError> {
    let toks = tokenize(src)?;
    let name = |i: usize| match toks.get(i).map(|t| &t.tok) {
        Some(Tok::Name(n)) => Some(n.as_str()),
        _ => None,
    };
    let sym =
        |i: usize, s: &str| matches!(toks.get(i).map(|t| &t.tok), Some(Tok::Sym(x)) if *x == s);
    let Some(f) = (0..toks.len())
        .find(|&i| name(i) == Some("function") && name(i + 1) == Some("data") && sym(i + 2, "("))
    else {
        return err("the file has no `function data()`", 0);
    };
    let mut i = f + 3;
    while i < toks.len() && !sym(i, ")") {
        i += 1;
    }
    i += 1;
    let mut out = CallList::default();
    let mut depth = 0;
    while i < toks.len() {
        let Some(word) = name(i) else {
            i += 1;
            continue;
        };
        match word {
            "function" | "if" | "do" | "repeat" => depth += 1,
            "end" | "until" if depth == 0 => return Ok(out),
            "end" | "until" => depth -= 1,
            "return" if depth == 0 => out.return_at = Some(toks[i].span.start),
            _ => {
                // The whole dotted name, then an opening parenthesis?
                let start = i;
                while sym(i + 1, ".") && name(i + 2).is_some() {
                    i += 2;
                }
                if sym(i + 1, "(") {
                    let func = src[toks[start].span.start..toks[i].span.end].to_string();
                    if depth > 0 {
                        out.nested.push(func);
                    } else if starts_statement(&toks, start) || sym(start - 1, "=") {
                        let assigned = sym(start - 1, "=")
                            .then(|| name(start - 2).map(String::from))
                            .flatten();
                        let mut p = Parser {
                            toks: &toks,
                            pos: i + 2,
                        };
                        let from = toks[start].span.start;
                        if let Some(Node {
                            value: Value::Call { args, .. },
                            span,
                        }) = p.try_call_args(&func, from)?
                        {
                            out.calls.push(CallStatement {
                                func,
                                args,
                                span,
                                assigned,
                            });
                        }
                        i = p.pos;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    err(
        "function data() is never closed (missing 'end')",
        toks[f].span.start,
    )
}

/// Whether the name at `i` begins a statement, rather than being part of one.
fn starts_statement(toks: &[Token], i: usize) -> bool {
    match &toks[i - 1].tok {
        Tok::Sym(s) => matches!(*s, ")" | "}" | "]" | ";"),
        Tok::Name(n) => !matches!(
            n.as_str(),
            "local"
                | "return"
                | "and"
                | "or"
                | "not"
                | "function"
                | "in"
                | "if"
                | "while"
                | "until"
                | "goto"
        ),
        _ => true,
    }
}

/// A string written anywhere in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct StringToken {
    pub text: String,
    pub span: Span,
    /// Glued to something else with `..`, so it's only part of the real text.
    pub joined: bool,
}

/// Every string in a file, wherever it is, comments aside.
pub fn string_tokens(src: &str) -> Result<Vec<StringToken>, ParseError> {
    let toks = tokenize(src)?;
    let dots = |i: Option<usize>| {
        matches!(
            i.and_then(|i| toks.get(i)).map(|t| &t.tok),
            Some(Tok::Sym(".."))
        )
    };
    Ok(toks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match &t.tok {
            Tok::Str(s) => Some(StringToken {
                text: s.clone(),
                span: t.span,
                joined: dots(i.checked_sub(1)) || dots(Some(i + 1)),
            }),
            _ => None,
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Tokenizer

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Str(String),
    Num(f64),
    Sym(&'static str),
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    span: Span,
}

const SYMBOLS: &[&str] = &[
    "...", "..", "==", "~=", "<=", ">=", "//", "::", "<<", ">>", "+", "-", "*", "/", "%", "^", "#",
    "&", "~", "|", "<", ">", "=", "(", ")", "{", "}", "[", "]", ";", ":", ",", ".",
];

fn tokenize(src: &str) -> Result<Vec<Token>, ParseError> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    // Skip a UTF-8 byte order mark if one slipped in.
    if src.starts_with('\u{feff}') {
        i = 3;
    }
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        // Comments
        if src[i..].starts_with("--") {
            i += 2;
            if let Some(level) = long_bracket_level(b, i) {
                i = skip_long_bracket(src, i, level)?.1;
            } else {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            continue;
        }
        // Long strings
        if c == b'[' {
            if let Some(level) = long_bracket_level(b, i) {
                let (content, end) = skip_long_bracket(src, i, level)?;
                // A newline right after the opening bracket is not part of the string.
                let content = content
                    .strip_prefix("\r\n")
                    .or_else(|| content.strip_prefix('\n'))
                    .unwrap_or(content);
                out.push(Token {
                    tok: Tok::Str(content.to_string()),
                    span: Span { start, end },
                });
                i = end;
                continue;
            }
        }
        if c == b'"' || c == b'\'' {
            let (s, end) = read_quoted(src, i)?;
            out.push(Token {
                tok: Tok::Str(s),
                span: Span { start, end },
            });
            i = end;
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let (n, end) = read_number(src, i)?;
            out.push(Token {
                tok: Tok::Num(n),
                span: Span { start, end },
            });
            i = end;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Name(src[start..i].to_string()),
                span: Span { start, end: i },
            });
            continue;
        }
        if let Some(sym) = SYMBOLS.iter().find(|s| src[i..].starts_with(**s)) {
            i += sym.len();
            out.push(Token {
                tok: Tok::Sym(sym),
                span: Span { start, end: i },
            });
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or('?');
        return err(format!("unexpected character {ch:?}"), i);
    }
    out.push(Token {
        tok: Tok::Eof,
        span: Span {
            start: b.len(),
            end: b.len(),
        },
    });
    Ok(out)
}

/// If `b[i..]` starts a long bracket `[[` or `[==[`, return its level.
fn long_bracket_level(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'[') {
        return None;
    }
    let mut j = i + 1;
    while b.get(j) == Some(&b'=') {
        j += 1;
    }
    (b.get(j) == Some(&b'[')).then_some(j - i - 1)
}

/// Returns (content, end offset) of a long bracket starting at `i`.
fn skip_long_bracket(src: &str, i: usize, level: usize) -> Result<(&str, usize), ParseError> {
    let open_len = level + 2;
    let close = format!("]{}]", "=".repeat(level));
    let body_start = i + open_len;
    match src[body_start..].find(&close) {
        Some(rel) => Ok((
            &src[body_start..body_start + rel],
            body_start + rel + close.len(),
        )),
        None => err("long string or comment is never closed", i),
    }
}

fn read_quoted(src: &str, start: usize) -> Result<(String, usize), ParseError> {
    let b = src.as_bytes();
    let quote = b[start];
    let mut i = start + 1;
    let mut out: Vec<u8> = Vec::new();
    loop {
        let Some(&c) = b.get(i) else {
            return err("string is never closed", start);
        };
        match c {
            _ if c == quote => {
                i += 1;
                break;
            }
            b'\n' => return err("string is never closed on its line", start),
            b'\\' => {
                i += 1;
                let Some(&e) = b.get(i) else {
                    return err("string is never closed", start);
                };
                i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'a' => out.push(7),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'v' => out.push(11),
                    b'\\' | b'"' | b'\'' => out.push(e),
                    b'\n' => out.push(b'\n'),
                    b'z' => {
                        while i < b.len() && b[i].is_ascii_whitespace() {
                            i += 1;
                        }
                    }
                    b'x' => {
                        let hex = src.get(i..i + 2).ok_or(ParseError {
                            message: "bad \\x escape".into(),
                            offset: i,
                        })?;
                        let v = u8::from_str_radix(hex, 16).map_err(|_| ParseError {
                            message: "bad \\x escape".into(),
                            offset: i,
                        })?;
                        out.push(v);
                        i += 2;
                    }
                    b'u' => {
                        let close = src[i..].find('}').ok_or(ParseError {
                            message: "bad \\u escape".into(),
                            offset: i,
                        })?;
                        let hex = src[i..i + close].trim_start_matches('{');
                        let ch = u32::from_str_radix(hex, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .ok_or(ParseError {
                                message: "bad \\u escape".into(),
                                offset: i,
                            })?;
                        let mut buf = [0; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        i += close + 1;
                    }
                    d if d.is_ascii_digit() => {
                        let mut v: u32 = (d - b'0') as u32;
                        for _ in 0..2 {
                            match b.get(i) {
                                Some(d) if d.is_ascii_digit() => {
                                    v = v * 10 + (d - b'0') as u32;
                                    i += 1;
                                }
                                _ => break,
                            }
                        }
                        out.push(v.min(255) as u8);
                    }
                    _ => return err("unknown escape in string", i - 2),
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok((String::from_utf8_lossy(&out).into_owned(), i))
}

fn read_number(src: &str, start: usize) -> Result<(f64, usize), ParseError> {
    let b = src.as_bytes();
    let mut i = start;
    let bad = || ParseError {
        message: "malformed number".into(),
        offset: start,
    };
    if src[i..].starts_with("0x") || src[i..].starts_with("0X") {
        i += 2;
        let digits_start = i;
        while i < b.len() && b[i].is_ascii_hexdigit() {
            i += 1;
        }
        let v = u64::from_str_radix(&src[digits_start..i], 16).map_err(|_| bad())?;
        return Ok((v as f64, i));
    }
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    let v: f64 = src[start..i].parse().map_err(|_| bad())?;
    Ok((v, i))
}

// ---------------------------------------------------------------------------
// Parser

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Token {
        &self.toks[self.pos]
    }
    fn peek_at(&self, n: usize) -> &Token {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)]
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek().tok, Tok::Sym(x) if x == s)
    }
    fn expect_sym(&mut self, s: &str) -> Result<Span, ParseError> {
        if self.is_sym(s) {
            let span = self.peek().span;
            self.pos += 1;
            Ok(span)
        } else {
            err(format!("expected '{s}'"), self.peek().span.start)
        }
    }

    /// Find the table that `data()` returns (or a top-level `return { ... }`).
    fn parse_file(&mut self) -> Result<Node, ParseError> {
        // Look for `function data(` first.
        let data_fn = (0..self.toks.len().saturating_sub(2)).find(|&i| {
            matches!(&self.toks[i].tok, Tok::Name(n) if n == "function")
                && matches!(&self.toks[i + 1].tok, Tok::Name(n) if n == "data")
                && matches!(self.toks[i + 2].tok, Tok::Sym("("))
        });
        let body_start = match data_fn {
            Some(i) => {
                // Skip to the closing parenthesis of the parameter list.
                let mut j = i + 3;
                while !matches!(self.toks[j].tok, Tok::Sym(")") | Tok::Eof) {
                    j += 1;
                }
                j + 1
            }
            None => 0,
        };
        // Walk the body at block depth 0 and find its `return`.
        let mut depth: i32 = 0;
        let mut j = body_start;
        let mut ret = None;
        while j < self.toks.len() {
            match &self.toks[j].tok {
                Tok::Name(n) => match n.as_str() {
                    "function" | "if" | "do" | "repeat" => depth += 1,
                    "end" | "until" => {
                        if depth == 0 {
                            break; // end of data()
                        }
                        depth -= 1;
                    }
                    "return" if depth == 0 => ret = Some(j),
                    _ => {}
                },
                Tok::Eof => break,
                _ => {}
            }
            j += 1;
        }
        let Some(ret) = ret else {
            let at = self.toks.get(body_start).map_or(0, |t| t.span.start);
            return err(
                if data_fn.is_some() {
                    "data() has no return statement"
                } else {
                    "no `function data()` and no top-level return found"
                },
                at,
            );
        };
        self.pos = ret + 1;
        if !self.is_sym("{") {
            return err(
                "data() does not return a table literal `{ ... }`; this file builds its table in code, which the editor can't read safely",
                self.peek().span.start,
            );
        }
        self.parse_table()
    }

    fn parse_table(&mut self) -> Result<Node, ParseError> {
        let open = self.expect_sym("{")?;
        let mut table = Table::default();
        let mut index = 0;
        loop {
            if self.is_sym("}") {
                break;
            }
            if matches!(self.peek().tok, Tok::Eof) {
                return err("table is never closed (missing '}')", open.start);
            }
            let key;
            if self.is_sym("[") {
                self.pos += 1;
                let k = self.parse_value(&["]"])?;
                self.expect_sym("]")?;
                self.expect_sym("=")?;
                key = Key::Expr(Box::new(k));
            } else if matches!(self.peek().tok, Tok::Name(_))
                && matches!(self.peek_at(1).tok, Tok::Sym("="))
            {
                let Tok::Name(n) = &self.peek().tok else {
                    unreachable!()
                };
                key = Key::Name(n.clone());
                self.pos += 2;
            } else {
                index += 1;
                key = Key::Index(index);
            }
            let value = self.parse_value(&[",", ";", "}"])?;
            table.entries.push(Entry { key, value });
            if self.is_sym(",") || self.is_sym(";") {
                self.pos += 1;
            } else if !self.is_sym("}") {
                return err(
                    "expected ',' or '}' after table entry",
                    self.peek().span.start,
                );
            }
        }
        let close = self.expect_sym("}")?;
        Ok(Node {
            value: Value::Table(table),
            span: Span {
                start: open.start,
                end: close.end,
            },
        })
    }

    fn at_terminator(&self, terms: &[&str]) -> bool {
        match self.peek().tok {
            Tok::Sym(s) => terms.contains(&s),
            Tok::Eof => true,
            _ => false,
        }
    }

    /// Parse one value, stopping before any of `terms` at nesting depth 0.
    fn parse_value(&mut self, terms: &[&str]) -> Result<Node, ParseError> {
        let start_pos = self.pos;
        let tok = self.peek().clone();

        // Simple literals followed directly by a terminator.
        let literal = match &tok.tok {
            Tok::Str(s) => Some(Value::Str(s.clone())),
            Tok::Num(n) => Some(Value::Number(*n)),
            Tok::Name(n) if n == "true" => Some(Value::Bool(true)),
            Tok::Name(n) if n == "false" => Some(Value::Bool(false)),
            Tok::Name(n) if n == "nil" => Some(Value::Nil),
            _ => None,
        };
        if let Some(v) = literal {
            self.pos += 1;
            if self.at_terminator(terms) {
                return Ok(Node {
                    value: v,
                    span: tok.span,
                });
            }
            self.pos = start_pos;
        }
        // Negative number.
        if matches!(tok.tok, Tok::Sym("-")) {
            if let Tok::Num(n) = self.peek_at(1).tok {
                let end = self.peek_at(1).span.end;
                self.pos += 2;
                if self.at_terminator(terms) {
                    return Ok(Node {
                        value: Value::Number(-n),
                        span: Span {
                            start: tok.span.start,
                            end,
                        },
                    });
                }
                self.pos = start_pos;
            }
        }
        // Table, possibly.
        if matches!(tok.tok, Tok::Sym("{")) {
            let node = self.parse_table()?;
            if self.at_terminator(terms) {
                return Ok(node);
            }
            self.pos = start_pos;
        }
        // Simple call: name(args) or name "str".
        if let Tok::Name(func) = &tok.tok {
            if matches!(self.peek_at(1).tok, Tok::Sym("(")) {
                self.pos += 2;
                if let Ok(Some(node)) = self.try_call_args(func, tok.span.start) {
                    if self.at_terminator(terms) {
                        return Ok(node);
                    }
                }
                self.pos = start_pos;
            }
        }
        // Anything else: skip to the terminator and keep it as raw text.
        self.skip_expression(terms)?;
        let end = self.toks[self.pos - 1].span.end;
        if self.pos == start_pos {
            return err("expected a value", tok.span.start);
        }
        Ok(Node {
            value: Value::Raw,
            span: Span {
                start: tok.span.start,
                end,
            },
        })
    }

    fn try_call_args(&mut self, func: &str, start: usize) -> Result<Option<Node>, ParseError> {
        let mut args = Vec::new();
        if !self.is_sym(")") {
            loop {
                args.push(self.parse_value(&[",", ")"])?);
                if self.is_sym(",") {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        let close = self.expect_sym(")")?;
        Ok(Some(Node {
            value: Value::Call {
                func: func.to_string(),
                args,
            },
            span: Span {
                start,
                end: close.end,
            },
        }))
    }

    fn skip_expression(&mut self, terms: &[&str]) -> Result<(), ParseError> {
        let mut brackets: Vec<&str> = Vec::new();
        let mut blocks: i32 = 0;
        let start = self.peek().span.start;
        loop {
            let t = &self.peek().tok;
            if brackets.is_empty() && blocks == 0 && self.at_terminator(terms) {
                if matches!(t, Tok::Eof) && !terms.is_empty() {
                    return err(
                        "value runs to the end of the file; is a closing brace or a comma missing?",
                        start,
                    );
                }
                return Ok(());
            }
            match t {
                Tok::Sym(s @ ("(" | "{" | "[")) => brackets.push(s),
                Tok::Sym(s @ (")" | "}" | "]")) => {
                    let want = match *s {
                        ")" => "(",
                        "}" => "{",
                        _ => "[",
                    };
                    if brackets.pop() != Some(want) {
                        return err(format!("unbalanced '{s}'"), self.peek().span.start);
                    }
                }
                Tok::Name(n) => match n.as_str() {
                    "function" | "if" | "do" | "repeat" => blocks += 1,
                    "end" | "until" => blocks -= 1,
                    _ => {}
                },
                Tok::Eof => {
                    return err(
                        "value runs to the end of the file; is a closing brace or a comma missing?",
                        start,
                    )
                }
                _ => {}
            }
            self.pos += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
local vec3 = require "vec3"
-- a comment with { braces }
function data()
return {
    version = 2, -- TPF3
    lods = {
        {
            node = {
                name = "body",
                transf = { 1, 0, 0, 0,  0, 1, 0, 0,  0, 0, 1, 0,  0, 0, 0, 1, },
                materials = { "mat/body.mtl", 'mat/glass.mtl' },
                mesh = "msh/body_lod0.msh",
            },
            visibleFrom = 0, visibleTo = -1.5e3,
        },
    },
    metadata = {
        description = { name = _("VEHICLE_X_NAME"), description = _"skip" },
        cost = { price = 1000 * 2 },
        offset = vec3.new(0, 0, 1),
        fn = function(a) if a then return { 1 } end end,
        [ [[long key]] ] = [==[
long ]] value]==],
        ["quoted key"] = true;
    },
}
end
"#;

    #[test]
    fn reads_nested_tables() {
        let f = LuaFile::parse(SAMPLE).unwrap();
        let t = f.table();
        assert_eq!(t.get_number("version"), Some(2.0));
        let lod = t
            .get_table("lods")
            .unwrap()
            .array()
            .next()
            .unwrap()
            .as_table()
            .unwrap();
        assert_eq!(lod.get_number("visibleTo"), Some(-1500.0));
        let node = lod.get_table("node").unwrap();
        let mats: Vec<_> = node
            .get_table("materials")
            .unwrap()
            .array()
            .filter_map(Node::as_str)
            .collect();
        assert_eq!(mats, ["mat/body.mtl", "mat/glass.mtl"]);
        assert_eq!(node.get_table("transf").unwrap().array().count(), 16);
    }

    #[test]
    fn keeps_unknown_expressions_raw() {
        let f = LuaFile::parse(SAMPLE).unwrap();
        let meta = f.table().get_table("metadata").unwrap();
        let price = meta.get_table("cost").unwrap().get("price").unwrap();
        assert_eq!(price.value, Value::Raw);
        assert_eq!(f.text(price.span), "1000 * 2");
        assert_eq!(
            f.text(meta.get("offset").unwrap().span),
            "vec3.new(0, 0, 1)"
        );
        assert!(f.text(meta.get("fn").unwrap().span).ends_with("end end"));
        assert_eq!(
            meta.get("long key").unwrap().as_str(),
            Some("long ]] value")
        );
        assert!(matches!(
            meta.get("quoted key").unwrap().value,
            Value::Bool(true)
        ));
    }

    #[test]
    fn reads_translation_calls() {
        let f = LuaFile::parse(SAMPLE).unwrap();
        let d = f
            .table()
            .get_table("metadata")
            .unwrap()
            .get_table("description")
            .unwrap();
        assert_eq!(d.get("name").unwrap().as_text(), Some("VEHICLE_X_NAME"));
    }

    #[test]
    fn edits_only_touch_their_span() {
        let f = LuaFile::parse(SAMPLE).unwrap();
        let lod = f
            .table()
            .get_table("lods")
            .unwrap()
            .array()
            .next()
            .unwrap()
            .as_table()
            .unwrap();
        let mesh = lod.get_table("node").unwrap().get("mesh").unwrap();
        let mut e = Edits::new();
        e.replace_string(mesh.span, "orig::/vehicle/x/msh/body_lod0.msh");
        let out = e.apply(&f.src).unwrap();
        assert_eq!(
            out,
            SAMPLE.replace(
                "\"msh/body_lod0.msh\"",
                "\"orig::/vehicle/x/msh/body_lod0.msh\""
            )
        );
        // And the result still parses.
        LuaFile::parse(out).unwrap();
    }

    #[test]
    fn overlapping_edits_are_refused() {
        let mut e = Edits::new();
        e.replace(Span { start: 0, end: 5 }, "a");
        e.replace(Span { start: 3, end: 6 }, "b");
        assert!(e.apply("0123456789").is_err());
    }

    #[test]
    fn string_escapes() {
        let f = LuaFile::parse(
            r#"function data() return { a = "q\"\\\n\65\x42\u{263A}", b = 'it\'s' } end"#,
        )
        .unwrap();
        assert_eq!(f.table().get_str("a"), Some("q\"\\\nAB☺"));
        assert_eq!(f.table().get_str("b"), Some("it's"));
        assert_eq!(quote("a\"b\\c\n"), r#""a\"b\\c\n""#);
    }

    #[test]
    fn errors_point_at_the_problem() {
        let e = LuaFile::parse("function data() return { a = 1, b = { 2 } end").unwrap_err();
        assert!(e.message.contains("missing"), "{e}");
        let e = LuaFile::parse("function data() local t = {} return t end").unwrap_err();
        assert!(e.message.contains("table literal"), "{e}");
        assert_eq!(line_col("ab\ncd", 4), (2, 2));
    }

    #[test]
    fn top_level_return_works() {
        let f = LuaFile::parse("return { x = 0x10 }").unwrap();
        assert_eq!(f.table().get_number("x"), Some(16.0));
    }
}
