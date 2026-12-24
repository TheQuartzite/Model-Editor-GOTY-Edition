//! The Report a bug window of both apps. It writes a report and opens GitHub's "new issue" page
//! with it filled in, so the apps need no server, account or key of its own, and
//! nothing is posted until the person presses the button on GitHub.
//!
//! Issues are public. The window shows the whole text first, and [`Scrubber`] takes
//! the home folder, user name and Steam account number out of it.

use std::path::{Path, PathBuf};

use blueprint as theme;
use egui::RichText;
use regex_lite::{Captures, Regex};

/// No `labels=` in the address: GitHub shows a 404 page to people who may not set them.
const NEW_ISSUE: &str = "https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/issues/new";
const PASTE_HERE: &str = "(Click here, select all with Ctrl+A and paste the report with Ctrl+V.)";
/// How much of the crash log and the action list goes in, so that a normal report
/// fits in a web address.
const MAX_ACTIONS: usize = 20;
const MAX_FRAMES: usize = 12;

/// Which app the report is about.
pub struct App {
    pub name: &'static str,
    pub version: &'static str,
    /// The folder of its crash logs.
    pub crashes: PathBuf,
    /// How the action list ends when this window was asked for, to leave that out.
    pub sent_by: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bug,
    Idea,
}

#[derive(Clone, PartialEq)]
struct Form {
    kind: Kind,
    title: String,
    text: String,
    with_crash: bool,
    with_actions: bool,
}

pub struct BugReport {
    app: App,
    form: Form,
    /// The newest crash log: its file, when it was, and the part that goes in.
    crash: Option<(PathBuf, String, String)>,
    actions: Vec<String>,
    system: String,
    scrub: Scrubber,
    /// What `title` and `body` were made from.
    made_from: Option<Form>,
    title: String,
    body: String,
    /// What was done with the report, to say what to do next.
    note: Option<&'static str>,
}

pub enum ReportEvent {
    None,
    Close,
    /// GitHub was opened with a report about this crash log in it.
    CrashReported(PathBuf),
}

impl BugReport {
    /// `about_crash`: opened from the banner about a crash, so the log goes in.
    pub fn new(app: App, about_crash: bool) -> Self {
        let mut r = BugReport {
            app,
            form: Form {
                kind: Kind::Bug,
                title: String::new(),
                text: String::new(),
                with_crash: false,
                with_actions: true,
            },
            crash: None,
            actions: Vec::new(),
            system: system_text(),
            scrub: Scrubber::new(platform::home()),
            made_from: None,
            title: String::new(),
            body: String::new(),
            note: None,
        };
        r.reopen(about_crash);
        r
    }

    /// Shown again: what was typed stays, the logs are read afresh.
    pub fn reopen(&mut self, about_crash: bool) {
        self.note = None;
        self.made_from = None;
        self.actions = crashlog::recent_actions(MAX_ACTIONS + 1)
            .iter()
            .map(|a| without_date(a).to_string())
            .filter(|a| !a.ends_with(self.app.sent_by))
            .collect();
        self.crash = crashlog::latest_crash_log(Some(&self.app.crashes)).and_then(|p| {
            let log = String::from_utf8_lossy(&std::fs::read(&p).ok()?).into_owned();
            Some((p.clone(), log_time(&p), log))
        });
        if about_crash {
            if let Some((_, _, log)) = &self.crash {
                self.form.kind = Kind::Bug;
                self.form.with_crash = true;
                // The actions before the crash are in its log.
                self.form.with_actions = false;
                if self.form.title.trim().is_empty() {
                    self.form.title = crash_title(log);
                }
            }
        }
        if let Some((_, _, log)) = &mut self.crash {
            *log = short_log(log);
        }
    }

    fn write(&mut self) {
        if self.made_from.as_ref() == Some(&self.form) {
            return;
        }
        let f = &self.form;
        let kind = match f.kind {
            Kind::Bug => "Bug",
            Kind::Idea => "Idea",
        };
        self.title = self.scrub.clean(&format!(
            "[{}] {kind}: {}",
            self.app.name,
            f.title.trim().replace('\n', " ")
        ));
        let mut b = String::new();
        if !f.text.trim().is_empty() {
            b += &format!("{}\n\n", f.text.trim());
        }
        b += &format!("**App:** {} {}\n", self.app.name, self.app.version);
        if f.kind == Kind::Bug {
            b += &format!("\n**System**\n{}", fenced(&self.system));
            if f.with_actions && !self.actions.is_empty() {
                let list = self.actions.join("\n");
                b += &format!("\n**Last actions (UTC)**\n{}", fenced(&list));
            }
            if let (true, Some((_, when, log))) = (f.with_crash, &self.crash) {
                b += &format!("\n**Crash log of {when} UTC**\n{}", fenced(log));
            }
        }
        self.body = self.scrub.clean(&b);
        self.made_from = Some(f.clone());
    }

    pub fn show(&mut self, ctx: &egui::Context) -> ReportEvent {
        self.write();
        let mut event = ReportEvent::None;
        let mut open = true;
        let before = self.form.clone();
        egui::Window::new("Report a bug")
            .open(&mut open)
            .default_size([860.0, 600.0])
            .min_size([640.0, 380.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .show(ctx, |ui| {
                egui::Panel::left("report_form")
                    .resizable(true)
                    .default_size(400.0)
                    .show(ui, |ui| {
                        if let Some(e) = self.form(ui) {
                            event = e;
                        }
                    });
                egui::CentralPanel::default().show(ui, |ui| self.preview(ui));
            });
        if self.form != before {
            self.note = None;
        }
        if !open {
            return ReportEvent::Close;
        }
        event
    }

    fn form(&mut self, ui: &mut egui::Ui) -> Option<ReportEvent> {
        let mut event = None;
        let c = theme::p();
        egui::Panel::bottom("report_send")
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let (url, whole) = link(&self.title, &self.body, MAX_LINK);
                let ready = !self.form.title.trim().is_empty();
                ui.add_space(4.0);
                match self.note {
                    Some(n) => ui.colored_label(c.ok, n),
                    None if !ready => ui.colored_label(c.muted, "Give it a title first."),
                    None if whole => ui.colored_label(
                        c.muted,
                        "Opens GitHub in your browser with the report filled in. Nothing is posted until you press Create there.",
                    ),
                    None => ui.colored_label(
                        c.muted,
                        "The report is too long to fill in by itself. This copies it and opens GitHub, where you paste it with Ctrl+V.",
                    ),
                };
                ui.add_space(4.0);
                let text = if whole {
                    "Continue on GitHub"
                } else {
                    "Copy it and continue on GitHub"
                };
                if theme::wide_primary(ui, text, ready).clicked() && ready {
                    if !whole {
                        ui.ctx().copy_text(self.body.clone());
                    }
                    platform::open_url(&url);
                    crashlog::action("bug report: opened GitHub");
                    self.note = Some(if whole {
                        "GitHub is opening in your browser. Press Create there to post the report."
                    } else {
                        "The report is copied. Paste it into the text box on GitHub, then press Create."
                    });
                    if let (Kind::Bug, true, Some((p, _, _))) =
                        (self.form.kind, self.form.with_crash, &self.crash)
                    {
                        event = Some(ReportEvent::CrashReported(p.clone()));
                    }
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if theme::small_button_ex(ui, "Copy the report", ready).clicked() && ready {
                        ui.ctx()
                            .copy_text(format!("{}\n\n{}", self.title, self.body));
                        self.note = Some("The report is copied.");
                    }
                    ui.colored_label(c.muted, "to send it without a GitHub account");
                });
            });
        let f = &mut self.form;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let now = usize::from(f.kind == Kind::Idea);
                if let Some(i) = theme::segments(ui, "report_kind", &["A bug", "An idea"], now) {
                    f.kind = [Kind::Bug, Kind::Idea][i];
                }
                step(ui, "Title");
                ui.add(
                    egui::TextEdit::singleline(&mut f.title)
                        .desired_width(f32::INFINITY)
                        .hint_text("One line that says what it's about"),
                );
                let (name, hint) = match f.kind {
                    Kind::Bug => (
                        "What went wrong",
                        "What you did, what happened, and what should have happened",
                    ),
                    Kind::Idea => ("What you would like", "What it should do, and what for"),
                };
                step(ui, name);
                ui.add(
                    egui::TextEdit::multiline(&mut f.text)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY)
                        .hint_text(hint),
                );
                if f.kind == Kind::Idea {
                    return;
                }
                step(ui, "Send along");
                theme::switch(ui, &mut f.with_actions, "The last things you did").on_hover_text(
                    format!(
                    "The last {MAX_ACTIONS} things done in the app, with the names of the files."
                ),
                );
                if let Some((_, when, _)) = &self.crash {
                    let name = format!("The crash log of {when} UTC");
                    theme::switch(ui, &mut f.with_crash, &name)
                        .on_hover_text("The important parts of the newest crash log.");
                }
            });
        event
    }

    /// The report, word for word.
    fn preview(&self, ui: &mut egui::Ui) {
        let c = theme::p();
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        theme::section_label(ui, "The whole report");
        ui.colored_label(
            c.muted,
            "Reports on GitHub are public. Home folders, user names in paths and Steam account numbers are taken out; check the rest before you go on.",
        );
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(RichText::new(&self.title).strong());
                ui.add_space(4.0);
                ui.label(RichText::new(&self.body).monospace().size(12.0));
            });
    }
}

/// The heading of one part of the form, with a line above it.
fn step(ui: &mut egui::Ui, name: &str) {
    ui.add_space(6.0);
    let y = ui.cursor().top();
    let x = ui.max_rect().x_range();
    let line = egui::Stroke::new(1.0, theme::p().line);
    ui.painter().hline(x, y, line);
    ui.add_space(8.0);
    theme::section_label(ui, name);
    ui.add_space(2.0);
}

/// The longest address to open. GitHub's servers take about 8,000 characters;
/// Windows only promises 2,083 for an address handed to the browser.
const MAX_LINK: usize = if cfg!(windows) { 2_000 } else { 7_800 };

/// The address of GitHub's page with the report filled in, and whether all of it
/// fitted. If not, the page says to paste it.
fn link(title: &str, body: &str, max: usize) -> (String, bool) {
    let make = |body: &str| format!("{NEW_ISSUE}?title={}&body={}", encode(title), encode(body));
    let url = make(body);
    // Someone who isn't signed in goes through GitHub's sign-in page first, whose
    // address holds this one with every "%" written as "%25".
    let signed_out = url.len() + 2 * url.matches('%').count();
    let len = if cfg!(windows) { url.len() } else { signed_out };
    if len <= max {
        return (url, true);
    }
    // The title is a single line, but nothing stops someone pasting a page into it.
    let short: String = title.chars().take(120).collect();
    let url = format!(
        "{NEW_ISSUE}?title={}&body={}",
        encode(&short),
        encode(PASTE_HERE)
    );
    (url, false)
}

/// Percent-encoding for one value in an address.
fn encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o += &format!("%{b:02X}"),
        }
    }
    o
}

/// A block of plain text on GitHub. Nothing inside it can end the block early.
fn fenced(text: &str) -> String {
    format!("```text\n{}\n```\n", text.trim_end().replace("```", "'''"))
}

fn system_text() -> String {
    crashlog::system_details()
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Takes who you are out of paths.
struct Scrubber {
    /// The home folder in each way it may be written.
    homes: Vec<Regex>,
    rules: Vec<(Regex, &'static str)>,
}

impl Scrubber {
    fn new(home: Option<PathBuf>) -> Self {
        let mut homes: Vec<String> = Vec::new();
        if let Some(h) = home {
            // On Bazzite /home is a link to /var/home, and paths come in both forms.
            for p in [std::fs::canonicalize(&h).ok(), Some(h)]
                .into_iter()
                .flatten()
            {
                let s = p.display().to_string();
                let s = s.trim_start_matches(r"\\?\").trim_end_matches(['/', '\\']);
                if s.len() > 1 && !homes.iter().any(|x| x == s) {
                    homes.push(s.to_string());
                }
            }
        }
        // The longest first: /var/home/me holds /home/me.
        homes.sort_by_key(|h| std::cmp::Reverse(h.len()));
        let homes = homes
            .iter()
            .filter_map(|h| {
                let parts: Vec<String> = h.split(['/', '\\']).map(regex_lite::escape).collect();
                let case = if cfg!(windows) { "(?i)" } else { "" };
                // Not the start of a longer name: /home/me isn't in /home/merlin.
                Regex::new(&format!(r"{case}{}($|[^\w.-])", parts.join(r"[/\\]+"))).ok()
            })
            .collect();
        let rule = |r, to| (Regex::new(r).expect("a valid pattern"), to);
        Scrubber {
            homes,
            rules: vec![
                // Other people's home folders, and logs from another machine.
                rule(r"(?i)\b[a-z]:[/\\]+Users[/\\]+[^/\\\r\n:]+([/\\])", "~$1"),
                rule(r"(?i)\b[a-z]:[/\\]+Users[/\\]+[^/\\\s:]+", "~"),
                rule(r#"(/var)?/home/[^/\s"']+"#, "~"),
                rule(r#"/run/media/[^/\s"']+"#, "/run/media/<user>"),
                rule(r#"/media/[^/\s"'<]+/"#, "/media/<user>/"),
                rule(r"userdata([/\\]+)\d+", "userdata$1<account>"),
            ],
        }
    }

    fn clean(&self, text: &str) -> String {
        let mut t = text.to_string();
        for h in &self.homes {
            t = h
                .replace_all(&t, |c: &Captures| format!("~{}", &c[1]))
                .into_owned();
        }
        for (r, to) in &self.rules {
            t = r.replace_all(&t, *to).into_owned();
        }
        t
    }
}

/// "2026-12-24 13:54:46.123 UTC command: x" as "13:54:46 command: x".
fn without_date(action: &str) -> String {
    match action.split_once(" UTC ") {
        Some((when, what)) if when.len() == 23 && when.is_ascii() => {
            format!("{} {what}", &when[11..19])
        }
        _ => action.to_string(),
    }
}

/// When a log was written, from its name (`crash-20261224-135446-123.log`).
fn log_time(path: &Path) -> String {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 12 {
        return name.into_owned();
    }
    let d = |a: usize, b: usize| &digits[a..b];
    format!(
        "{}-{}-{} {}:{}",
        d(0, 4),
        d(4, 6),
        d(6, 8),
        d(8, 10),
        d(10, 12)
    )
}

/// The lines under "== `name`…" in a crash log.
fn section<'a>(log: &'a str, name: &str) -> Vec<&'a str> {
    log.lines()
        .skip_while(|l| !l.strip_prefix("== ").is_some_and(|t| t.starts_with(name)))
        .skip(1)
        .take_while(|l| !l.starts_with("== "))
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn crash_title(log: &str) -> String {
    let what = section(log, "what happened");
    let what: String = what.first().unwrap_or(&"").chars().take(100).collect();
    format!("Crash: {what}").trim_end_matches([' ', ':']).into()
}

/// The parts of a crash log that say what went wrong: the version, the message, the
/// open files, the last actions, and where in the app's own code it was.
fn short_log(log: &str) -> String {
    if section(log, "what happened").is_empty() {
        // Not laid out like the logs of today's versions.
        return log.lines().take(30).collect::<Vec<_>>().join("\n");
    }
    let mut o: Vec<String> = Vec::new();
    o.extend(log.lines().next().map(str::to_string));
    // A message can run to pages, such as a shader's.
    for l in section(log, "what happened").iter().take(12) {
        o.push(l.chars().take(300).collect());
    }
    o.push("\nopen files:".into());
    o.extend(section(log, "open files").iter().map(|l| l.to_string()));
    o.push("\nlast actions:".into());
    let actions = section(log, "last ");
    let from = actions.len().saturating_sub(MAX_ACTIONS);
    o.extend(actions[from..].iter().map(|a| without_date(a)));

    // Each step is "  12: name", then "       at file:line".
    let mut steps: Vec<(String, String)> = Vec::new();
    for l in section(log, "backtrace") {
        match (l.trim().strip_prefix("at "), steps.last_mut()) {
            (Some(at), Some(s)) => s.1 = at.to_string(),
            _ => steps.push((l.trim().to_string(), String::new())),
        }
    }
    const OURS: &[&str] = &[
        "tpf3",
        "malen",
        "blueprint",
        "updater",
        "platform",
        "desktop_entry",
    ];
    let ours = |s: &&(String, String)| OURS.iter().any(|n| s.0.contains(n));
    let mut keep: Vec<_> = steps.iter().filter(ours).collect();
    if keep.is_empty() {
        keep = steps.iter().collect();
    }
    o.push("\nbacktrace:".into());
    for (name, at) in keep.into_iter().take(MAX_FRAMES) {
        let file = at.rsplit(['/', '\\']).next().unwrap_or_default();
        o.push(format!("{name} {file}").trim_end().to_string());
    }
    o.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "tpf3-model-editor 0.5.41 crash report
time: 2026-12-24 13:54:46.123 UTC

== what happened
index out of bounds: the len is 3
at crates/editor/src/app.rs:10:5
thread: main

== open files
/home/sam/mods/x/a.mdl

== last 1 actions (oldest first)
2026-12-24 13:54:40.000 UTC open /home/sam/mods/x/a.mdl

== system
os: Bazzite
working folder: /home/sam/secret

== backtrace
   0: std::panicking::begin
             at /rustc/abc/library/std/src/panicking.rs:1:1
   1: tpf3_model_editor::app::App::run
             at /home/runner/work/app.rs:10:5
";

    #[test]
    fn takes_out_who_you_are() {
        let s = Scrubber::new(Some("/data/people/sam".into()));
        for (from, to) in [
            ("open /data/people/sam/mods/a.mdl", "open ~/mods/a.mdl"),
            ("/data/people/sam", "~"),
            ("/data/people/samuel/x", "/data/people/samuel/x"),
            ("/var/home/sam/x and /home/kim/y", "~/x and ~/y"),
            (r"C:\Users\Sam Smith\Documents\a.mdl", r"~\Documents\a.mdl"),
            // As in the list of command line arguments.
            (r#"["C:\\Users\\sam\\a.exe"]"#, r#"["~\\a.exe"]"#),
            (r"c:\Users\sam", "~"),
            ("/run/media/sam/Games/x", "/run/media/<user>/Games/x"),
            (
                "Steam/userdata/12345678/3493540/local",
                "Steam/userdata/<account>/3493540/local",
            ),
            ("mods/homepage/x.mdl", "mods/homepage/x.mdl"),
        ] {
            assert_eq!(s.clean(from), to);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_homes_match_in_any_case() {
        let s = Scrubber::new(Some(r"D:\People\Sam".into()));
        assert_eq!(s.clean(r"d:\people\sam\x"), r"~\x");
        assert_eq!(s.clean("D:/People/Sam/x"), "~/x");
    }

    #[test]
    fn shortens_a_crash_log() {
        let s = short_log(LOG);
        assert!(s.starts_with("tpf3-model-editor 0.5.41 crash report\nindex out"));
        assert!(s.contains("13:54:40 open /home/sam/mods/x/a.mdl"));
        assert!(s.contains("1: tpf3_model_editor::app::App::run app.rs:10:5"));
        assert!(!s.contains("std::panicking") && !s.contains("secret"));
        assert_eq!(crash_title(LOG), "Crash: index out of bounds: the len is 3");
        assert_eq!(crash_title(""), "Crash");
        assert_eq!(short_log("an old log\nboom"), "an old log\nboom");
        let at = Path::new("crash-20261224-135446-123.log");
        assert_eq!(log_time(at), "2026-12-24 13:54");
    }

    #[test]
    fn a_report_holds_only_what_is_switched_on() {
        let mut r = BugReport::new(
            App {
                name: "Model editor",
                version: "1.2.3",
                crashes: "/nowhere".into(),
                sent_by: "report_bug",
            },
            false,
        );
        r.crash = Some((PathBuf::new(), "then".into(), short_log(LOG)));
        r.actions = vec!["13:00:00 open /home/sam/b.mdl".into()];
        r.form.title = "Wheels /home/sam/x".into();
        r.write();
        assert_eq!(r.title, "[Model editor] Bug: Wheels ~/x");
        assert!(r.body.contains("open ~/b.mdl") && !r.body.contains("Crash log"));
        r.form.with_crash = true;
        r.form.with_actions = false;
        r.write();
        assert!(!r.body.contains("b.mdl") && r.body.contains("index out of bounds"));
        assert!(!r.body.contains("sam"));
        assert!(link(&r.title, &r.body, 7_800).1);
        r.form.kind = Kind::Idea;
        r.write();
        assert_eq!(r.body, "**App:** Model editor 1.2.3\n");
    }

    #[test]
    fn long_reports_are_pasted_instead() {
        let (url, whole) = link("a b&c", "ø\n#1", 2_000);
        assert!(whole);
        assert_eq!(
            url,
            format!("{NEW_ISSUE}?title=a%20b%26c&body=%C3%B8%0A%231")
        );
        let (url, whole) = link(&"t".repeat(9_000), &"x".repeat(9_000), 2_000);
        assert!(!whole && url.len() < 2_000 && url.contains("Ctrl%2BV"));
    }
}
