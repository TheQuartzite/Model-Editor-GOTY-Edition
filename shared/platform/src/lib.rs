//! The few things that differ between Linux and Windows for both apps: where
//! settings go, how a file or web page is opened, and the Windows registry.
//!
//! | | Linux | Windows |
//! |---|---|---|
//! | [`home`] | `$HOME` | `%USERPROFILE%` |
//! | [`config_dir`] | `$XDG_CONFIG_HOME`, `~/.config` | `%APPDATA%` |
//! | [`state_dir`] | `$XDG_STATE_HOME`, `~/.local/state` | `%LOCALAPPDATA%` |
//! | [`cache_dir`] | `$XDG_CACHE_HOME`, `~/.cache` | `%LOCALAPPDATA%` |

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub mod registry;

/// An absolute folder from an environment variable.
pub fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Your home folder.
pub fn home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from)
}

fn base(windows: &str, xdg: &str, in_home: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        env_dir(windows)
    } else {
        env_dir(xdg).or_else(|| home().map(|h| h.join(in_home)))
    }
}

/// Where apps keep their settings.
pub fn config_dir() -> Option<PathBuf> {
    base("APPDATA", "XDG_CONFIG_HOME", ".config")
}

/// Where apps keep crash logs, backups and autosaves.
pub fn state_dir() -> Option<PathBuf> {
    base("LOCALAPPDATA", "XDG_STATE_HOME", ".local/state")
}

/// Where apps keep files they can make again.
pub fn cache_dir() -> Option<PathBuf> {
    // Not Windows' Temp folder: its disk clean-up removes single files there,
    // which would leave half an unpacked archive behind.
    base("LOCALAPPDATA", "XDG_CACHE_HOME", ".cache")
}

/// The model editor's folder inside `base` (one of the three above).
///
/// Up to 0.5.36 it was called `tf3-model-editor`. That folder is renamed the first
/// time it's asked for. If it can't be renamed now (on Windows, while an older
/// version still has a file in it open), it stays in use and nothing is lost.
pub fn model_editor_dir(base: &Path) -> PathBuf {
    let new = base.join(MODEL_EDITOR);
    let old = base.join(MODEL_EDITOR_OLD);
    if !new.exists() && old.is_dir() && std::fs::rename(&old, &new).is_err() && !new.exists() {
        return old;
    }
    new
}

/// The name of the model editor's folders.
pub const MODEL_EDITOR: &str = "tpf3-model-editor";
/// Their name up to 0.5.36.
pub const MODEL_EDITOR_OLD: &str = "tf3-model-editor";

/// Opens a file or folder with the desktop's default app (works inside Flatpak).
pub fn open(path: &Path) {
    // Paths put together from content paths mix "/" and "\"; Windows' shell
    // only takes "\".
    let path: PathBuf = path.components().collect();
    launch(path.as_os_str());
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    launch(OsStr::new(url));
}

#[cfg(not(windows))]
fn launch(what: &OsStr) {
    let _ = std::process::Command::new("xdg-open").arg(what).spawn();
}

#[cfg(windows)]
fn launch(what: &OsStr) {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let what = wide(what);
    let verb = wide(OsStr::new("open"));
    // SAFETY: both strings are zero-terminated and outlive the call; the other
    // pointers may be null.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            what.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// A sound that is playing. It stops when this is dropped.
pub struct Playing {
    #[cfg(not(windows))]
    player: std::process::Child,
    #[cfg(windows)]
    ends: std::time::Instant,
}

/// The programs that can play a `.wav` on a Linux desktop, best first.
#[cfg(not(windows))]
const PLAYERS: &[(&str, &[&str])] = &[
    ("pw-play", &[]),
    ("paplay", &[]),
    ("aplay", &["-q"]),
    ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
];

/// Plays a `.wav` file that lasts `seconds`, through the sound player every
/// desktop has, so the apps need no sound library of their own.
#[cfg(not(windows))]
pub fn play_wav(path: &Path, _seconds: f32) -> Result<Playing, String> {
    use std::process::Stdio;
    for (program, args) in PLAYERS {
        let started = std::process::Command::new(program)
            .args(*args)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(player) => return Ok(Playing { player }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{program} couldn't be started: {e}")),
        }
    }
    Err("no sound player was found (pw-play, paplay, aplay or ffplay)".into())
}

#[cfg(windows)]
pub fn play_wav(path: &Path, seconds: f32) -> Result<Playing, String> {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let file: PathBuf = path.components().collect();
    let file = wide(file.as_os_str());
    // SAFETY: the name is zero-terminated, and Windows copies it before returning.
    let ok = unsafe {
        PlaySoundW(
            file.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        return Err("Windows couldn't play it".into());
    }
    Ok(Playing {
        ends: std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds.max(0.0)),
    })
}

impl Playing {
    /// Whether it has come to its end. An error if the player failed.
    #[cfg(not(windows))]
    pub fn finished(&mut self) -> Result<bool, String> {
        match self.player.try_wait() {
            Ok(None) => Ok(false),
            Ok(Some(s)) if s.success() => Ok(true),
            Ok(Some(_)) => Err("the sound player gave an error; is sound output working?".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    #[cfg(windows)]
    pub fn finished(&mut self) -> Result<bool, String> {
        Ok(std::time::Instant::now() >= self.ends)
    }
}

impl Drop for Playing {
    #[cfg(not(windows))]
    fn drop(&mut self) {
        let _ = self.player.kill();
        let _ = self.player.wait();
    }

    #[cfg(windows)]
    fn drop(&mut self) {
        // SAFETY: a null name only stops what this program is playing.
        unsafe {
            windows_sys::Win32::Media::Audio::PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
        }
    }
}

/// A zero-terminated UTF-16 string for Windows calls.
#[cfg(windows)]
fn wide(s: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of this test's own.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("platform-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn takes_over_the_old_model_editor_folder() {
        let base = scratch("takes-over");
        let old = base.join(MODEL_EDITOR_OLD);
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("config.json"), "{}").unwrap();
        let dir = model_editor_dir(&base);
        assert_eq!(dir, base.join(MODEL_EDITOR));
        assert!(dir.join("config.json").is_file());
        assert!(!old.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn leaves_the_old_folder_alone_when_there_is_a_new_one() {
        let base = scratch("leaves");
        for (name, text) in [(MODEL_EDITOR_OLD, "old"), (MODEL_EDITOR, "new")] {
            std::fs::create_dir(base.join(name)).unwrap();
            std::fs::write(base.join(name).join("config.json"), text).unwrap();
        }
        let dir = model_editor_dir(&base);
        assert_eq!(
            std::fs::read_to_string(dir.join("config.json")).unwrap(),
            "new"
        );
        assert!(base.join(MODEL_EDITOR_OLD).exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn creates_nothing_by_itself() {
        let base = scratch("nothing");
        assert_eq!(model_editor_dir(&base), base.join(MODEL_EDITOR));
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
