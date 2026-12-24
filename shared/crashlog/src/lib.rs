//! Verbose crash logs.
//!
//! Call [`install`] once at startup. If the program panics, a log is written to
//! `$XDG_STATE_HOME/tpf3-model-editor/crashes/` (usually `~/.local/state/...`) with:
//!
//! - the panic message, where it happened and the full backtrace,
//! - the last 200 actions recorded with [`action`],
//! - the files that were open (set with [`set_open_files`]),
//! - the command line and working folder,
//! - system details: OS (e.g. Bazzite), kernel, Wayland/X11, Flatpak, GPU.
//!
//! The path of the log is printed to stderr, and [`latest_crash_log`] finds it
//! again on the next start so the app can offer to open it.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_ACTIONS: usize = 200;

struct State {
    app: String,
    version: String,
    dir: PathBuf,
    actions: VecDeque<String>,
    open_files: Vec<PathBuf>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

/// The model editor's folder for crash logs.
pub fn default_dir() -> PathBuf {
    let state = platform::state_dir().unwrap_or_else(std::env::temp_dir);
    platform::model_editor_dir(&state).join("crashes")
}

/// Install the panic hook. `dir` defaults to [`default_dir`].
pub fn install(app: &str, version: &str, dir: Option<PathBuf>) {
    let state = State {
        app: app.to_string(),
        version: version.to_string(),
        dir: dir.unwrap_or_else(default_dir),
        actions: VecDeque::with_capacity(MAX_ACTIONS),
        open_files: Vec::new(),
    };
    if STATE.set(Mutex::new(state)).is_err() {
        return; // already installed
    }
    let name = app.to_string();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let message = panic_message(info);
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();
        match write_log(&message, &location, &backtrace.to_string()) {
            Some(path) => eprintln!(
                "\n{name} crashed. A detailed log was saved to:\n  {}\n",
                path.display()
            ),
            None => previous(info),
        }
    }));
}

fn panic_message(info: &std::panic::PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Record something the user did, e.g. "opened vehicle/br218/br218.mdl".
/// Only the last [`MAX_ACTIONS`] are kept.
pub fn action(what: impl Into<String>) {
    if let Some(m) = STATE.get() {
        if let Ok(mut s) = m.lock() {
            if s.actions.len() == MAX_ACTIONS {
                s.actions.pop_front();
            }
            s.actions
                .push_back(format!("{} {}", timestamp(), what.into()));
        }
    }
}

/// The last `n` recorded actions, oldest first.
pub fn recent_actions(n: usize) -> Vec<String> {
    let Some(s) = STATE.get().and_then(|m| m.lock().ok()) else {
        return Vec::new();
    };
    let from = s.actions.len().saturating_sub(n);
    s.actions.iter().skip(from).cloned().collect()
}

/// Tell the crash log which files are open right now.
pub fn set_open_files(files: Vec<PathBuf>) {
    if let Some(m) = STATE.get() {
        if let Ok(mut s) = m.lock() {
            s.open_files = files;
        }
    }
}

/// Write a crash log now and return its path. Used by the panic hook; also handy
/// for an "export diagnostics" menu item.
pub fn write_log(message: &str, location: &str, backtrace: &str) -> Option<PathBuf> {
    let m = STATE.get()?;
    // If the panic happened while the lock was held, still write what we can.
    let s = match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let text = render(&s, message, location, backtrace);
    fs::create_dir_all(&s.dir).ok()?;
    let path = s.dir.join(format!("crash-{}.log", file_stamp()));
    fs::write(&path, text).ok()?;
    Some(path)
}

fn render(s: &State, message: &str, location: &str, backtrace: &str) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "{} {} crash report", s.app, s.version);
    let _ = writeln!(o, "time: {}", timestamp());
    let _ = writeln!(o, "\n== what happened\n{message}");
    if !location.is_empty() {
        let _ = writeln!(o, "at {location}");
    }
    let _ = writeln!(
        o,
        "thread: {}",
        std::thread::current().name().unwrap_or("unnamed")
    );

    let _ = writeln!(o, "\n== open files");
    if s.open_files.is_empty() {
        let _ = writeln!(o, "(none)");
    }
    for f in &s.open_files {
        let _ = writeln!(o, "{}", f.display());
    }

    let _ = writeln!(o, "\n== last {} actions (oldest first)", s.actions.len());
    for a in &s.actions {
        let _ = writeln!(o, "{a}");
    }

    let _ = writeln!(o, "\n== system");
    for (k, v) in system_details() {
        let _ = writeln!(o, "{k}: {v}");
    }
    let _ = writeln!(o, "command: {:?}", std::env::args().collect::<Vec<_>>());
    let _ = writeln!(
        o,
        "working folder: {}",
        std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    );

    let _ = writeln!(o, "\n== backtrace\n{backtrace}");
    o
}

/// Windows version and graphics cards, from the registry.
#[cfg(windows)]
pub fn system_details() -> Vec<(&'static str, String)> {
    use platform::registry::machine_string;
    const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    const DISPLAYS: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let version = |name| machine_string(VERSION, name).unwrap_or_default();
    // Windows 11 still calls itself "Windows 10" here; the build number tells.
    let mut out = vec![
        (
            "os",
            format!(
                "{} {} build {}",
                version("ProductName"),
                version("DisplayVersion"),
                version("CurrentBuild")
            ),
        ),
        ("arch", std::env::consts::ARCH.to_string()),
    ];
    for i in 0..8 {
        let key = format!("{DISPLAYS}\\{i:04}");
        if let Some(card) = machine_string(&key, "DriverDesc") {
            let driver = machine_string(&key, "DriverVersion").unwrap_or_default();
            out.push(("gpu", format!("{card} driver {driver}")));
        }
    }
    out
}

/// OS, kernel, display server, sandbox and GPU, as far as they can be read.
#[cfg(not(windows))]
pub fn system_details() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let os = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/run/host/os-release")) // inside Flatpak
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                l.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    out.push(("os", os));
    if let Ok(k) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        out.push(("kernel", k.trim().to_string()));
    }
    out.push(("arch", std::env::consts::ARCH.to_string()));
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let x11 = std::env::var_os("DISPLAY").is_some();
    out.push((
        "display",
        format!("session={session} wayland={wayland} x11={x11}"),
    ));
    if let Some(desktop) = std::env::var_os("XDG_CURRENT_DESKTOP") {
        out.push(("desktop", desktop.to_string_lossy().into_owned()));
    }
    out.push((
        "flatpak",
        std::env::var("FLATPAK_ID").unwrap_or_else(|_| "no".into()),
    ));
    for gpu in gpus() {
        out.push(("gpu", gpu));
    }
    out
}

#[cfg(not(windows))]
fn gpus() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return out;
    };
    let mut names: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    names.sort();
    for card in names {
        let name = card
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.starts_with("card") || name.contains('-') {
            continue; // skip connectors like card0-DP-1
        }
        let dev = card.join("device");
        let read = |f: &str| {
            fs::read_to_string(dev.join(f))
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let vendor = match read("vendor").as_str() {
            "0x1002" => "AMD".to_string(),
            "0x10de" => "NVIDIA".to_string(),
            "0x8086" => "Intel".to_string(),
            other => other.to_string(),
        };
        let driver = fs::read_link(dev.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        out.push(format!(
            "{name}: {vendor} device {} driver {driver}",
            read("device")
        ));
    }
    out
}

/// Most recent crash log in `dir` (or the default folder), if any.
pub fn latest_crash_log(dir: Option<&Path>) -> Option<PathBuf> {
    let dir = dir.map(Path::to_path_buf).unwrap_or_else(default_dir);
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .max()
}

fn timestamp() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = d.as_secs();
    let (y, mo, da) = civil_from_days((secs / 86_400) as i64);
    let t = secs % 86_400;
    format!(
        "{y:04}-{mo:02}-{da:02} {:02}:{:02}:{:02}.{:03} UTC",
        t / 3600,
        t % 3600 / 60,
        t % 60,
        d.subsec_millis()
    )
}

fn file_stamp() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = d.as_secs();
    let (y, mo, da) = civil_from_days((secs / 86_400) as i64);
    let t = secs % 86_400;
    format!(
        "{y:04}{mo:02}{da:02}-{:02}{:02}{:02}-{:03}",
        t / 3600,
        t % 3600 / 60,
        t % 60,
        d.subsec_millis()
    )
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_783), (2026, 11, 26));
    }

    #[test]
    fn writes_a_full_log_on_panic() {
        let dir = tempfile::tempdir().unwrap();
        install("tpf3me-test", "0.0.0", Some(dir.path().to_path_buf()));
        for i in 0..(MAX_ACTIONS + 5) {
            action(format!("step {i}"));
        }
        set_open_files(vec![PathBuf::from("/mods/x/content/a.mdl")]);
        let recent = recent_actions(2);
        assert!(recent[0].ends_with("step 203") && recent[1].ends_with("step 204"));
        let r = std::panic::catch_unwind(|| panic!("boom in test"));
        assert!(r.is_err());
        let log = latest_crash_log(Some(dir.path())).expect("a log was written");
        let text = fs::read_to_string(log).unwrap();
        assert!(text.contains("boom in test"));
        assert!(text.contains("/mods/x/content/a.mdl"));
        assert!(text.contains("last 200 actions"));
        assert!(text.contains("step 204") && !text.contains("step 4\n"));
        assert!(text.contains("== backtrace"));
        let system = if cfg!(windows) {
            "os: Windows"
        } else {
            "display: session="
        };
        assert!(text.contains(system));
    }
}
