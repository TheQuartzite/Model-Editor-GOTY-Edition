//! What changed in each version of the model editor and Malen.org.
//!
//! The notes live in each app's `CHANGELOG.md`, which is built into the app. The
//! same text goes on the app's release page on GitHub, where older copies read
//! it to say what an update brings.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[cfg(feature = "ui")]
pub mod ui;

/// Longest text of a change. The panel beside the menus has room for this much.
pub const MAX_TEXT: usize = 170;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    New,
    Changed,
    Fixed,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::New => "New",
            Kind::Changed => "Changed",
            Kind::Fixed => "Fixed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub kind: Kind,
    /// The tool it was made to.
    pub tool: String,
    pub title: String,
    pub text: String,
}

/// A version and its changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// Such as "0.5.42".
    pub number: String,
    /// Such as "2026-12-24".
    pub date: String,
    pub changes: Vec<Change>,
}

impl Version {
    /// "24 Dec 2026", or the date as written if it isn't one.
    pub fn day(&self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let mut parts = self.date.split('-').map(|p| p.parse::<usize>().ok());
        match (parts.next(), parts.next(), parts.next()) {
            (Some(Some(y)), Some(Some(m)), Some(Some(d))) if (1..=12).contains(&m) => {
                format!("{d} {} {y}", MONTHS[m - 1])
            }
            _ => self.date.clone(),
        }
    }
}

/// "0.5.42" as numbers, so that versions compare the right way round. Anything
/// after a '-' or '+' is left out.
pub fn number(v: &str) -> Option<Vec<u64>> {
    let core = v.split(['-', '+']).next()?;
    core.split('.').map(|p| p.parse().ok()).collect()
}

/// Reads notes: `## 0.5.42 (2026-12-24)`, then lines such as
/// `- **New · Labels · Label numbers.** What it does.` Other text is passed over,
/// so the page of a release without notes gives none.
pub fn parse(text: &str) -> Vec<Version> {
    let mut out: Vec<Version> = Vec::new();
    // Whether the lines being read belong to the last version.
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(head) = line.strip_prefix("## ") {
            let v = version(head);
            inside = v.is_some();
            out.extend(v);
        } else if let (true, Some(v), Some(c)) = (inside, out.last_mut(), change(line)) {
            v.changes.push(c);
        }
    }
    out
}

fn version(head: &str) -> Option<Version> {
    let (v, date) = head.split_once(" (")?;
    number(v)?;
    Some(Version {
        number: v.to_owned(),
        date: date.strip_suffix(')')?.to_owned(),
        changes: Vec::new(),
    })
}

fn change(line: &str) -> Option<Change> {
    let (head, text) = line.strip_prefix("- **")?.split_once(".** ")?;
    let mut parts = head.splitn(3, " · ");
    let kind = match parts.next()? {
        "New" => Kind::New,
        "Changed" => Kind::Changed,
        "Fixed" => Kind::Fixed,
        _ => return None,
    };
    Some(Change {
        kind,
        tool: parts.next()?.to_owned(),
        title: parts.next()?.to_owned(),
        text: text.to_owned(),
    })
}

/// The versions after `current`, newest first and each once.
pub fn since(versions: impl IntoIterator<Item = Version>, current: &str) -> Vec<Version> {
    let Some(current) = number(current) else {
        return Vec::new();
    };
    let newer: BTreeMap<Vec<u64>, Version> = versions
        .into_iter()
        .filter_map(|v| Some((number(&v.number)?, v)))
        .filter(|(n, _)| *n > current)
        .collect();
    newer.into_values().rev().collect()
}

/// Which changes the person has met, saved in
/// `~/.config/model-editor-goty/<app>.changes.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    /// Changes up to this version carry no mark.
    since: String,
    /// Tool → the app's version when it was last used.
    used: BTreeMap<String, String>,
}

/// One app's changes, and which of its tools to mark as new.
pub struct Log {
    pub versions: Vec<Version>,
    current: &'static str,
    seen: Seen,
    file: Option<PathBuf>,
}

impl Log {
    /// `text` is the app's CHANGELOG.md, `current` its version and `app_key` its
    /// short id, such as "malen". On a `first_start` nothing is marked: every
    /// tool is new to that person.
    pub fn new(
        text: &str,
        current: &'static str,
        app_key: &'static str,
        first_start: bool,
    ) -> Self {
        let file = platform::config_dir().map(|d| {
            d.join("model-editor-goty")
                .join(format!("{app_key}.changes.json"))
        });
        Self::open(text, current, file, first_start)
    }

    fn open(text: &str, current: &'static str, file: Option<PathBuf>, first_start: bool) -> Self {
        let versions = parse(text);
        let saved: Option<Seen> = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .filter(|s: &Seen| number(&s.since).is_some());
        let new = saved.is_none();
        let seen = saved.unwrap_or_else(|| {
            // Updated from a version that kept no record: mark what this one brings.
            let before = versions
                .iter()
                .find(|v| number(&v.number) < number(current));
            let since = match before {
                Some(v) if !first_start => v.number.clone(),
                _ => current.to_owned(),
            };
            Seen {
                since,
                used: BTreeMap::new(),
            }
        });
        let log = Self {
            versions,
            current,
            seen,
            file,
        };
        if new {
            log.save();
        }
        log
    }

    /// Losing the record only brings marks back, so a failure isn't reported.
    fn save(&self) {
        let Some(f) = &self.file else { return };
        let Ok(text) = serde_json::to_string_pretty(&self.seen) else {
            return;
        };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, text);
    }

    /// Whether a change to `tool` in version `v` is one the person hasn't met.
    fn unmet(&self, tool: &str, v: &str) -> bool {
        let v = number(v);
        v > number(&self.seen.since) && self.seen.used.get(tool).is_none_or(|used| v > number(used))
    }

    /// The newest change that marks `tool` as new. Fixes don't mark a tool.
    pub fn news(&self, tool: &str) -> Option<(&Version, &Change)> {
        self.versions
            .iter()
            .filter(|v| self.unmet(tool, &v.number))
            .find_map(|v| {
                let c = v
                    .changes
                    .iter()
                    .find(|c| c.tool == tool && c.kind != Kind::Fixed)?;
                Some((v, c))
            })
    }

    /// Whether any tool is marked.
    pub fn any_news(&self) -> bool {
        self.versions
            .iter()
            .flat_map(|v| &v.changes)
            .any(|c| self.news(&c.tool).is_some())
    }

    /// `tool` was used, or its changes were read, so it needs no mark any more. Cheap to call every frame.
    pub fn used(&mut self, tool: &str) {
        if self.news(tool).is_some() {
            self.seen.used.insert(tool.to_owned(), self.current.into());
            self.save();
        }
    }

    /// Takes every mark away.
    pub fn clear_marks(&mut self) {
        self.seen = Seen {
            since: self.current.into(),
            used: BTreeMap::new(),
        };
        self.save();
    }

    /// Every tool with a change, the last changed first, with that version.
    pub fn tools(&self) -> Vec<(&str, &str)> {
        let mut out: Vec<(&str, &str)> = Vec::new();
        for v in &self.versions {
            for c in &v.changes {
                if !out.iter().any(|(t, _)| *t == c.tool) {
                    out.push((&c.tool, &v.number));
                }
            }
        }
        out
    }
}

/// What is wrong with an app's CHANGELOG.md, for that app's tests: `current` is
/// its version.
pub fn faults(text: &str, current: &str) -> Vec<String> {
    let versions = parse(text);
    let mut out = Vec::new();
    if versions.first().map(|v| v.number.as_str()) != Some(current) {
        out.push(format!("the version at the top isn't {current}"));
    }
    for pair in versions.windows(2) {
        if number(&pair[0].number) <= number(&pair[1].number) {
            out.push(format!("{} is out of order", pair[1].number));
        }
    }
    for v in versions.iter().filter(|v| v.changes.is_empty()) {
        out.push(format!("{} has no changes", v.number));
    }
    let after_intro = text.split_once("\n## ").map_or("", |(_, t)| t);
    for l in after_intro.lines().skip(1) {
        let fine = l.is_empty()
            || l.strip_prefix("## ").and_then(version).is_some()
            || change(l)
                .is_some_and(|c| c.text.ends_with('.') && c.text.chars().count() <= MAX_TEXT);
        if !fine {
            out.push(format!("can't be read, or is too long: {l}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "# What changed\n\nIntro.\n\n\
        ## 0.5.10 (2026-12-24)\n\n\
        - **New · Labels · Label numbers.** Shows each label's number.\n\
        - **Fixed · Decals · Colour.** Colours are right.\n\n\
        ## 0.5.9 (2026-12-23)\n\n\
        - **New · Decals · Put an image on.** Puts an image on. Saves it.\n\
        - **Changed · Labels · Drawn on the model.** Drawn on the model.\n\n\
        ## 0.5.8 (2026-12-22)\n\n\
        - **New · Text · Text tool.** Writes text.\n";

    #[test]
    fn reads_versions_and_changes() {
        let v = parse(NOTES);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].day(), "24 Dec 2026");
        let c = &v[1].changes[0];
        assert_eq!((c.kind, c.tool.as_str()), (Kind::New, "Decals"));
        assert_eq!(c.title, "Put an image on");
        assert_eq!(c.text, "Puts an image on. Saves it.");
        assert!(faults(NOTES, "0.5.10").is_empty());
        assert_eq!(faults(NOTES, "0.5.11").len(), 1);
    }

    #[test]
    fn other_text_gives_no_notes() {
        assert!(parse("**Linux:** download\r\n\r\nBuilt from abc.").is_empty());
        let page = format!("{NOTES}\n## Download\n\n- **New · A · B.** Not a change.\n");
        assert_eq!(parse(&page.replace('\n', "\r\n")), parse(NOTES));
    }

    #[test]
    fn bad_lines_are_reported() {
        let long = format!("{NOTES}- **New · A · B.** {}.\n", "x".repeat(MAX_TEXT));
        assert_eq!(faults(&long, "0.5.10").len(), 1);
        let odd = format!("{NOTES}- New: something\n");
        assert_eq!(faults(&odd, "0.5.10").len(), 1);
    }

    #[test]
    fn versions_between_yours_and_the_new_one() {
        let twice = parse(NOTES).into_iter().chain(parse(NOTES));
        let v = since(twice, "0.5.8");
        let numbers: Vec<_> = v.iter().map(|v| v.number.as_str()).collect();
        assert_eq!(numbers, ["0.5.10", "0.5.9"]);
    }

    fn log(file: Option<PathBuf>, current: &'static str, first: bool) -> Log {
        Log::open(NOTES, current, file, first)
    }

    #[test]
    fn a_first_start_marks_nothing() {
        assert!(!log(None, "0.5.10", true).any_news());
    }

    #[test]
    fn marks_stay_until_the_tool_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let file = || Some(dir.path().join("sub/app.changes.json"));
        // The first version that keeps a record: only what it brings is marked.
        let l = log(file(), "0.5.9", false);
        assert_eq!(l.seen.since, "0.5.8");
        // Updated: still marked from there on, and a fix marks nothing.
        let mut l = log(file(), "0.5.10", false);
        assert_eq!(l.news("Labels").unwrap().0.number, "0.5.10");
        assert_eq!(l.news("Decals").unwrap().0.number, "0.5.9");
        assert!(l.news("Text").is_none());
        l.used("Labels");
        l.used("Text");
        let mut l = log(file(), "0.5.10", false);
        assert!(l.news("Labels").is_none() && l.news("Decals").is_some());
        assert_eq!(l.seen.used.len(), 1);
        l.clear_marks();
        assert!(!log(file(), "0.5.10", false).any_news());
    }

    #[test]
    fn using_a_tool_doesnt_hide_later_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = || Some(dir.path().join("app.changes.json"));
        log(file(), "0.5.9", false).used("Labels");
        assert!(log(file(), "0.5.10", false).news("Labels").is_some());
    }

    #[test]
    fn tools_last_changed_first() {
        let l = log(None, "0.5.10", false);
        assert_eq!(
            l.tools(),
            [
                ("Labels", "0.5.10"),
                ("Decals", "0.5.10"),
                ("Text", "0.5.8")
            ]
        );
    }
}
