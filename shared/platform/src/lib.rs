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

/// A zero-terminated UTF-16 string for Windows calls.
#[cfg(windows)]
fn wide(s: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}
