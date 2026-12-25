//! Discord Rich Presence for both apps: shows on your Discord profile that the app
//! is open and, if you like, what you're working on.
//!
//! The app talks only to the Discord program on this computer, through its local
//! socket (a named pipe on Windows). A thread of its own does that, so an absent or
//! slow Discord never holds the app up. Without an application id nothing happens
//! at all.

mod ipc;
mod ui;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// The apps' ids from Discord's developer portal, which gives the name and the picture
/// on the profile. They aren't secret.
pub const MCE: &str = "1586128341163974751";
pub const MALEN: &str = "1586129826245378257";
/// Set this to an application id to try the feature with another application.
const ID_VAR: &str = "TPF3_DISCORD_APP";

const PAGE: &str = "https://github.com/TheQuartzite/Model-Editor-GOTY-Edition";

/// How long to wait before looking for Discord again.
const RETRY: Duration = Duration::from_secs(15);
/// How often the same activity is sent again, to notice that Discord was closed.
const REFRESH: Duration = Duration::from_secs(30);
/// Discord takes about five changes in 20 seconds.
const GAP: Duration = Duration::from_secs(4);

/// What is shown. Saved with the app's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// Show the app on your profile.
    pub on: bool,
    /// Say what you're doing, without names.
    pub doing: bool,
    /// With the names of the file and the mod.
    pub names: bool,
    /// How long the app has been open.
    pub time: bool,
    /// A button that opens the apps' GitHub page.
    pub button: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            // Nothing goes on anyone's profile until they ask for it.
            on: false,
            doing: true,
            names: false,
            time: true,
            button: false,
        }
    }
}

/// What the person is doing now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doing {
    /// Without any names, such as "Editing a model".
    pub plain: &'static str,
    /// The word before the file's name, such as "Editing".
    pub verb: &'static str,
    pub file: Option<String>,
    /// The mod it belongs to.
    pub in_mod: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    /// No Discord answers on this computer.
    NotFound,
    Shown,
    /// Discord answered, but refused, and why.
    Refused(String),
}

#[derive(Default)]
struct State {
    /// What to show; None shows nothing.
    activity: Option<Value>,
    status: Status,
    quit: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The connection to Discord. Dropping it takes the app off the profile.
pub struct Presence {
    /// None without an application id.
    shared: Option<Arc<Shared>>,
    started: u64,
    last: Option<(Options, Doing)>,
}

impl Presence {
    /// `id` is [`MCE`] or [`MALEN`].
    pub fn new(id: &str) -> Self {
        let id = std::env::var(ID_VAR).unwrap_or_else(|_| id.to_string());
        let valid = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        let shared = valid.then(Arc::<Shared>::default).filter(|shared| {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("discord".into())
                .spawn(move || run(&id, &shared))
                .is_ok()
        });
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Presence {
            shared,
            started: now.map_or(0, |d| d.as_secs()),
            last: None,
        }
    }

    /// Whether there is anything to set up.
    pub fn available(&self) -> bool {
        self.shared.is_some()
    }

    pub fn status(&self) -> Status {
        self.shared
            .as_ref()
            .map_or(Status::Off, |s| s.lock().status.clone())
    }

    /// Call this every frame. Only a change is passed on.
    pub fn show(&mut self, options: Options, doing: Doing) {
        let Some(shared) = &self.shared else {
            return;
        };
        let now = (options, doing);
        if self.last.as_ref() == Some(&now) {
            return;
        }
        shared.lock().activity = now.0.on.then(|| activity(&now.0, &now.1, self.started));
        shared.changed.notify_all();
        self.last = Some(now);
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        if let Some(s) = &self.shared {
            s.lock().quit = true;
            s.changed.notify_all();
        }
    }
}

/// The two lines under the app's name.
fn lines(o: &Options, d: &Doing) -> (Option<String>, Option<String>) {
    if !o.doing {
        return (None, None);
    }
    let first = match &d.file {
        Some(f) if o.names => format!("{} {f}", d.verb),
        _ => d.plain.to_string(),
    };
    let second = d.in_mod.as_ref().filter(|_| o.names);
    (fit(&first), second.and_then(|m| fit(&format!("Mod: {m}"))))
}

/// Discord takes lines of 2 to 128 characters.
fn fit(line: &str) -> Option<String> {
    let line = line.trim();
    match line.chars().count() {
        0 | 1 => None,
        n if n > 120 => Some(line.chars().take(119).chain(['…']).collect()),
        _ => Some(line.to_string()),
    }
}

fn activity(o: &Options, d: &Doing, started: u64) -> Value {
    let mut a = json!({ "type": 0, "instance": false });
    let (details, state) = lines(o, d);
    if let Some(l) = details {
        a["details"] = l.into();
    }
    if let Some(l) = state {
        a["state"] = l.into();
    }
    if o.time {
        a["timestamps"] = json!({ "start": started });
    }
    if o.button {
        a["buttons"] = json!([{ "label": "Get the app on GitHub", "url": PAGE }]);
    }
    a
}

/// The thread: keeps Discord showing the newest activity, until the app closes.
fn run(id: &str, shared: &Shared) {
    let mut link: Option<ipc::Link> = None;
    // What Discord has, and when it got it.
    let mut sent: Option<(Value, Instant)> = None;
    let mut wait = Duration::ZERO;
    loop {
        let wanted = {
            let mut s = shared.lock();
            // Until it's time, or sooner for a change that may go out now.
            let until = Instant::now() + wait;
            while !s.quit {
                let now = Instant::now();
                let due = match (&s.activity, &sent) {
                    (None, None) => None,
                    (None, Some(_)) => Some(now),
                    (Some(a), Some((b, at))) if a != b => Some(until.min(*at + GAP)),
                    _ => Some(until),
                };
                match due {
                    Some(t) if t <= now => break,
                    Some(t) => {
                        let r = shared.changed.wait_timeout(s, t - now);
                        s = r.unwrap_or_else(|e| e.into_inner()).0;
                    }
                    None => {
                        s = shared.changed.wait(s).unwrap_or_else(|e| e.into_inner());
                        // Switched on again: look for Discord at once.
                        if s.activity.is_some() {
                            break;
                        }
                    }
                }
            }
            if s.quit {
                return;
            }
            s.activity.clone()
        };
        let Some(wanted) = wanted else {
            // Discord takes the activity away when the connection closes.
            link = None;
            sent = None;
            shared.lock().status = Status::Off;
            continue;
        };
        let result = match link.take() {
            Some(l) => Ok(l),
            None => ipc::connect(id),
        }
        .and_then(|mut l| l.set_activity(&wanted).map(|()| l));
        let status = match result {
            Ok(l) => {
                link = Some(l);
                sent = Some((wanted, Instant::now()));
                wait = REFRESH;
                Status::Shown
            }
            Err(e) => {
                // A connection that broke after working may just be Discord
                // restarting; the next look is after the usual pause.
                sent = None;
                wait = RETRY;
                match e {
                    ipc::Error::Refused(why) => Status::Refused(why),
                    ipc::Error::Gone => Status::NotFound,
                }
            }
        };
        let mut s = shared.lock();
        s.status = if s.activity.is_some() {
            status
        } else {
            Status::Off
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doing() -> Doing {
        Doing {
            plain: "Editing a model",
            verb: "Editing",
            file: Some("secret.mdl".into()),
            in_mod: Some("Unreleased".into()),
        }
    }

    #[test]
    fn names_only_when_asked_for() {
        let a = activity(&Options::default(), &doing(), 5);
        assert_eq!(a["details"], "Editing a model");
        let text = a.to_string();
        assert!(!text.contains("secret") && !text.contains("Unreleased"));

        let named = Options {
            names: true,
            ..Options::default()
        };
        let a = activity(&named, &doing(), 5);
        assert_eq!(a["details"], "Editing secret.mdl");
        assert_eq!(a["state"], "Mod: Unreleased");
        assert_eq!(a["timestamps"]["start"], 5);
    }

    #[test]
    fn nothing_but_the_app() {
        let bare = Options {
            on: true,
            doing: false,
            names: true,
            time: false,
            button: false,
        };
        assert_eq!(
            activity(&bare, &doing(), 5),
            json!({ "type": 0, "instance": false })
        );
    }

    #[test]
    fn off_until_switched_on() {
        assert!(!Options::default().on);
        // Also for settings saved before this existed.
        assert!(!serde_json::from_str::<Options>("{}").unwrap().on);
    }

    #[test]
    fn lines_fit() {
        assert_eq!(fit("x"), None);
        assert_eq!(fit(&"é".repeat(300)).unwrap().chars().count(), 120);
    }

    #[test]
    fn silent_without_an_id() {
        let mut p = Presence::new("");
        p.show(Options::default(), doing());
        assert!(!p.available());
        assert_eq!(p.status(), Status::Off);
    }
}
