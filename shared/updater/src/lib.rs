//! Self-updating for the model editor and Malen.org.
//!
//! Both apps are released on this repo's GitHub Releases page under their own
//! tags (`model-editor-v0.5.0`, `malen-v0.5.0`), each with its AppImage, a
//! `.zsync` file and a Windows `.exe`. The checker lists the releases, keeps the newest one whose
//! tag starts with the app's prefix and compares it with the running build.
//!
//! When the app runs from an AppImage, [`Updater::install`] downloads the new
//! AppImage next to the running one, checks it against the SHA-256 that GitHub
//! publishes for the file, and renames it over the old file. The running app
//! keeps working (Linux keeps the old file alive until it exits), and the
//! next launch, or [`request_relaunch`], starts the new version. Because the
//! file keeps its path, Gear Lever's menu entry keeps working and Gear Lever
//! sees the app as up to date.
//!
//! On Windows the same goes for the released `.exe`. Windows doesn't let a
//! running program be overwritten, but it can be renamed, so the running file
//! is moved aside (`….old`) first and deleted at the next launch.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use changelog::number as parse;
use sha2::{Digest, Sha256};

/// The repo whose Releases page holds both apps' downloads. Keep in step with
/// RELEASES_REPO in packaging/appimage/build-appimage.sh.
pub const OWNER: &str = "TheQuartzite";
pub const REPO: &str = "Model-Editor-GOTY-Edition";

/// What this system's download is called, and how its file name ends.
#[cfg(not(windows))]
const FILE_KIND: &str = "AppImage";
#[cfg(windows)]
const FILE_KIND: &str = "exe";

/// A release of this app that is newer than the running one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The release's web page (release notes).
    pub page: String,
    /// The AppImage (or Windows .exe), when the release has one.
    pub asset: Option<Asset>,
    /// What changed in every version after the running one, newest first. Empty
    /// when no release page says.
    pub notes: Vec<changelog::Version>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex SHA-256, when GitHub reports one.
    pub sha256: Option<String>,
}

/// What the updater is doing, or found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// No check run yet.
    Idle,
    Checking,
    UpToDate {
        latest: String,
    },
    Available(Release),
    Downloading {
        version: String,
        done: u64,
        total: u64,
    },
    /// The new version is in place; it runs from the next launch.
    Installed {
        version: String,
    },
    Failed(String),
}

/// One app's updater. Call [`Updater::check`] or [`Updater::install`] to start
/// work in the background and [`Updater::poll`] every frame to pick up news.
pub struct Updater {
    tag_prefix: &'static str,
    file_prefix: &'static str,
    current: &'static str,
    rx: Option<Receiver<State>>,
    pub state: State,
}

impl Updater {
    /// `tag_prefix` is e.g. `"model-editor-v"`, `file_prefix` the AppImage
    /// name before the version (`"Modular-Creation-Engine-"`), and `current` the
    /// running version, normally `env!("CARGO_PKG_VERSION")`.
    pub fn new(tag_prefix: &'static str, file_prefix: &'static str, current: &'static str) -> Self {
        Self {
            tag_prefix,
            file_prefix,
            current,
            rx: None,
            state: State::Idle,
        }
    }

    pub fn current(&self) -> &str {
        self.current
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    /// Asks GitHub for the newest release, unless something is running.
    /// `wake` is called whenever there is news (pass the UI's repaint).
    pub fn check(&mut self, wake: impl Fn() + Send + 'static) {
        if self.busy() {
            return;
        }
        let (prefix, file_prefix, current) = (self.tag_prefix, self.file_prefix, self.current);
        self.state = State::Checking;
        self.rx = Some(spawn(wake, move |send| {
            send(check(prefix, file_prefix, current))
        }));
    }

    /// Downloads `release` and puts it in place of the running AppImage or .exe.
    pub fn install(&mut self, release: Release, wake: impl Fn() + Send + 'static) {
        if self.busy() {
            return;
        }
        let Some(target) = running_app() else {
            self.state = State::Failed("this copy isn't a released build".into());
            return;
        };
        let Some(asset) = release.asset.clone() else {
            self.state = State::Failed(format!("that release has no {FILE_KIND} to download"));
            return;
        };
        let version = release.version.clone();
        self.state = State::Downloading {
            version: version.clone(),
            done: 0,
            total: asset.size,
        };
        self.rx = Some(spawn(wake, move |send| {
            let progress = |done, total| {
                send(State::Downloading {
                    version: version.clone(),
                    done,
                    total,
                });
            };
            let end = match download_and_replace(&asset, &target, progress) {
                Ok(()) => State::Installed { version },
                Err(e) => State::Failed(e),
            };
            send(end);
        }));
    }

    /// Picks up news from the background. Returns true when the state changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok(s) => {
                    let done = !matches!(s, State::Checking | State::Downloading { .. });
                    self.state = s;
                    changed = true;
                    if done {
                        self.rx = None;
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if matches!(self.state, State::Checking | State::Downloading { .. }) {
                        self.state = State::Failed("the updater stopped unexpectedly".into());
                        changed = true;
                    }
                    self.rx = None;
                    break;
                }
            }
        }
        changed
    }
}

/// Runs `work` on a thread; every message it sends wakes the UI.
fn spawn(
    wake: impl Fn() + Send + 'static,
    work: impl FnOnce(&dyn Fn(State)) + Send + 'static,
) -> Receiver<State> {
    let (tx, rx) = mpsc::channel::<State>();
    thread::spawn(move || {
        let send = |s: State| {
            let _ = tx.send(s);
            wake();
        };
        work(&send);
    });
    rx
}

/// The file this process runs from, when it's one that can update itself: an
/// AppImage, or on Windows an .exe made by packaging/windows/build-exe.sh (it
/// sets TPF3_RELEASE_EXE, so `cargo run` builds are left alone).
#[cfg(windows)]
pub fn running_app() -> Option<PathBuf> {
    option_env!("TPF3_RELEASE_EXE")?;
    std::env::current_exe().ok()
}

#[cfg(not(windows))]
pub fn running_app() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
}

/// Opens a web page in the default browser.
pub fn open_in_browser(url: &str) {
    platform::open_url(url);
}

static RELAUNCH: AtomicBool = AtomicBool::new(false);

/// Asks for the app to be started again once its window has closed. Pair it
/// with closing the window, and call [`relaunch_if_requested`] at the end of
/// `main`. Pass false to take the request back.
pub fn request_relaunch(on: bool) {
    RELAUNCH.store(on, Ordering::SeqCst);
}

pub fn relaunch_requested() -> bool {
    RELAUNCH.load(Ordering::SeqCst)
}

/// Starts the (now updated) app again if [`request_relaunch`] was called.
pub fn relaunch_if_requested() {
    if !relaunch_requested() {
        return;
    }
    let Some(path) = running_app() else {
        return;
    };
    // The AppImage runtime sets these afresh for the new process.
    let r = std::process::Command::new(&path)
        .env_remove("APPIMAGE")
        .env_remove("APPDIR")
        .env_remove("ARGV0")
        .env_remove("OWD")
        .spawn();
    if let Err(e) = r {
        eprintln!("couldn't restart {}: {e}", path.display());
    }
}

#[derive(serde::Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    /// The page's text, which holds the notes. GitHub sends null for none.
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(serde::Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

fn agent(timeout: Duration) -> ureq::Agent {
    // ring is deprecated in rustls only for lacking post-quantum key
    // exchange; that doesn't matter for fetching public release files.
    #[allow(deprecated)]
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
        .user_agent(concat!("tpf3-tools-updater/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn net_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(404) => "no public releases found".to_string(),
        ureq::Error::StatusCode(403) | ureq::Error::StatusCode(429) => {
            "GitHub is rate limiting update checks; try again in an hour".to_string()
        }
        other => format!("could not reach GitHub: {other}"),
    }
}

fn check(prefix: &str, file_prefix: &str, current: &str) -> State {
    // TPF3_UPDATE_API stands in for GitHub when testing against a local server.
    let url = std::env::var("TPF3_UPDATE_API").unwrap_or_else(|_| {
        format!("https://api.github.com/repos/{OWNER}/{REPO}/releases?per_page=50")
    });
    let releases = agent(Duration::from_secs(15))
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(net_error)
        .and_then(|mut r| {
            r.body_mut()
                .read_json::<Vec<GhRelease>>()
                .map_err(|e| format!("GitHub sent an unexpected answer: {e}"))
        });
    match releases {
        Ok(r) => pick(&r, prefix, file_prefix, current),
        Err(e) => State::Failed(e),
    }
}

/// The release file for this system. The .exe has no version in its name: it
/// updates in place, so the name would soon be wrong.
fn file_name(file_prefix: &str, version: &str) -> String {
    if cfg!(windows) {
        format!("{}.exe", file_prefix.trim_end_matches('-'))
    } else {
        format!("{file_prefix}{version}-x86_64.AppImage")
    }
}

fn pick(releases: &[GhRelease], prefix: &str, file_prefix: &str, current: &str) -> State {
    let newest = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let v = r.tag_name.strip_prefix(prefix)?;
            Some((parse(v)?, v, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((latest, version, rel)) = newest else {
        return State::Failed("no releases of this app have been published yet".into());
    };
    match parse(current) {
        Some(cur) if latest > cur => {
            let file = file_name(file_prefix, version);
            let asset = rel.assets.iter().find(|a| a.name == file).map(|a| Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size: a.size,
                sha256: a
                    .digest
                    .as_deref()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .map(str::to_ascii_lowercase),
            });
            State::Available(Release {
                version: version.to_string(),
                page: rel.html_url.clone(),
                asset,
                notes: notes(releases, prefix, current, &latest),
            })
        }
        _ => State::UpToDate {
            latest: version.to_string(),
        },
    }
}

/// What this app's release pages say changed after `current`, up to `latest`. A
/// page also has the notes of versions that got no release of their own.
fn notes(
    releases: &[GhRelease],
    prefix: &str,
    current: &str,
    latest: &[u64],
) -> Vec<changelog::Version> {
    let pages = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease && r.tag_name.starts_with(prefix))
        .filter_map(|r| r.body.as_deref())
        .flat_map(changelog::parse)
        .filter(|v| parse(&v.number).is_some_and(|n| n.as_slice() <= latest));
    changelog::since(pages, current)
}

fn download_and_replace(
    asset: &Asset,
    target: &Path,
    progress: impl Fn(u64, u64),
) -> Result<(), String> {
    let resp = agent(Duration::from_secs(30 * 60))
        .get(&asset.url)
        .call()
        .map_err(net_error)?;
    let reader = resp.into_body().into_reader();
    replace_from(reader, asset, target, progress)
}

/// An AppImage (type 2) is an ELF file with "AI\x02" at byte 8; a Windows
/// program starts with "MZ".
fn is_app_file(head: &[u8]) -> bool {
    if cfg!(windows) {
        head.starts_with(b"MZ")
    } else {
        head.len() >= 11 && head.starts_with(b"\x7fELF") && &head[8..11] == b"AI\x02"
    }
}

/// Makes the checked download runnable and renames it over `target`.
#[cfg(not(windows))]
fn swap_in(part: &Path, target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(target)
        .map(|m| m.permissions().mode())
        .unwrap_or(0o755)
        | 0o755;
    fs::set_permissions(part, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("couldn't make the new AppImage runnable: {e}"))?;
    fs::rename(part, target).map_err(|e| format!("couldn't replace {} ({e})", target.display()))
}

/// Moves the running .exe aside and the checked download into its place. If the
/// second step fails, the old file goes back.
#[cfg(windows)]
fn swap_in(part: &Path, target: &Path) -> Result<(), String> {
    let old = old_file(target);
    let _ = fs::remove_file(&old);
    let fail = |e| format!("couldn't replace {} ({e})", target.display());
    fs::rename(target, &old).map_err(fail)?;
    fs::rename(part, target).map_err(|e| {
        let _ = fs::rename(&old, target);
        fail(e)
    })
}

/// Where the replaced .exe waits until it's no longer running.
#[cfg(windows)]
fn old_file(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(".old");
    name.into()
}

/// Deletes what the last update left behind. Windows only: elsewhere an update
/// leaves nothing.
pub fn clean_up() {
    #[cfg(windows)]
    if let Some(app) = running_app() {
        let old = old_file(&app);
        if old.exists() {
            // Right after "Restart now" the old version may still be closing.
            thread::spawn(move || {
                for _ in 0..20 {
                    if fs::remove_file(&old).is_ok() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
            });
        }
    }
}

/// Writes `reader` to a hidden file beside `target`, checks it, and renames
/// it over `target`. Split from the download so tests can feed it bytes.
fn replace_from(
    mut reader: impl Read,
    asset: &Asset,
    target: &Path,
    progress: impl Fn(u64, u64),
) -> Result<(), String> {
    let dir = target.parent().ok_or("the app has no parent folder")?;
    let name = target
        .file_name()
        .ok_or("the app has no file name")?
        .to_string_lossy();
    let part = dir.join(format!(".{name}.update"));
    let mut write = || -> Result<(), String> {
        let mut out = fs::File::create(&part)
            .map_err(|e| format!("can't write next to {} ({e})", target.display()))?;
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        let mut head = Vec::with_capacity(16);
        let mut last_report = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("the download broke off: {e}"))?;
            if n == 0 {
                break;
            }
            if head.len() < 16 {
                let take = (16 - head.len()).min(n);
                head.extend_from_slice(&buf[..take]);
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|e| format!("couldn't save the download: {e}"))?;
            done += n as u64;
            if done - last_report >= 512 * 1024 {
                progress(done, asset.size);
                last_report = done;
            }
        }
        progress(done, asset.size);
        out.sync_all()
            .map_err(|e| format!("couldn't save the download: {e}"))?;
        if done != asset.size {
            return Err(format!(
                "the download is {done} bytes but should be {}",
                asset.size
            ));
        }
        if !is_app_file(&head) {
            return Err(format!("the download isn't an {FILE_KIND}"));
        }
        if let Some(want) = &asset.sha256 {
            let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if &got != want {
                return Err("the download is damaged (its checksum doesn't match)".into());
            }
        }
        drop(out);
        swap_in(&part, target)
    };
    let r = write();
    if r.is_err() {
        let _ = fs::remove_file(&part);
    }
    r
}

#[cfg(feature = "ui")]
pub mod ui;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "talks to GitHub"]
    fn live_check() {
        println!(
            "{:?}",
            check("model-editor-v", "Modular-Creation-Engine-", "0.0.1")
        );
    }

    fn rel(tag: &str, files: &[&str]) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            html_url: format!("https://example.invalid/{tag}"),
            body: None,
            draft: false,
            prerelease: false,
            assets: files
                .iter()
                .map(|f| GhAsset {
                    name: f.to_string(),
                    browser_download_url: format!("https://example.invalid/{f}"),
                    size: 10,
                    digest: Some("sha256:ABC".into()),
                })
                .collect(),
        }
    }

    #[test]
    fn picks_newest_for_this_app_only() {
        let ours = file_name("Modular-Creation-Engine-", "0.3.10");
        let r = [
            rel("malen-v9.0.0", &[&file_name("Malen.org-", "9.0.0")]),
            rel("model-editor-v0.3.10", &[&format!("{ours}.zsync"), &ours]),
            rel("model-editor-v0.3.9", &[]),
        ];
        let State::Available(got) = pick(&r, "model-editor-v", "Modular-Creation-Engine-", "0.3.4")
        else {
            panic!()
        };
        assert_eq!(got.version, "0.3.10");
        let a = got.asset.unwrap();
        assert_eq!(a.name, ours);
        assert_eq!(a.sha256.as_deref(), Some("abc"));
    }

    #[test]
    fn same_or_older_is_up_to_date() {
        let r = [rel("model-editor-v0.3.4", &[])];
        for cur in ["0.3.4", "0.4.0"] {
            assert_eq!(
                pick(&r, "model-editor-v", "X-", cur),
                State::UpToDate {
                    latest: "0.3.4".into()
                }
            );
        }
    }

    #[test]
    fn skips_prereleases_and_unknown_tags() {
        let mut pre = rel("malen-v0.2.0", &[]);
        pre.prerelease = true;
        let r = [pre, rel("malen-vbroken", &[]), rel("malen-v0.1.1", &[])];
        assert!(matches!(
            pick(&r, "malen-v", "Malen.org-", "0.1.0"),
            State::Available(Release { version, asset: None, .. }) if version == "0.1.1"
        ));
    }

    #[test]
    fn gathers_the_notes_of_every_version_skipped() {
        let note = |v: &str| format!("## {v} (2026-12-24)\n\n- **New · A · B.** In {v}.\n\n");
        let page = |tag: &str, versions: &[&str]| GhRelease {
            body: Some(versions.iter().map(|v| note(v)).collect::<String>() + "Built from abc."),
            ..rel(tag, &[])
        };
        let r = [
            page("malen-v9.0.0", &["9.0.0"]),
            page("model-editor-v0.5.41", &["0.5.41", "0.5.40"]),
            page("model-editor-v0.5.44", &["0.5.44", "0.5.42"]),
            rel("model-editor-v0.5.43", &[]),
        ];
        let State::Available(got) = pick(&r, "model-editor-v", "X-", "0.5.40") else {
            panic!("no update found");
        };
        let versions: Vec<_> = got.notes.iter().map(|v| v.number.as_str()).collect();
        assert_eq!(versions, ["0.5.44", "0.5.42", "0.5.41"]);
        assert_eq!(got.notes[0].changes[0].text, "In 0.5.44.");
    }

    #[test]
    fn no_releases_yet() {
        assert!(matches!(
            pick(&[], "malen-v", "Malen.org-", "0.1.0"),
            State::Failed(_)
        ));
    }

    fn fake_app(tail: &[u8]) -> Vec<u8> {
        if cfg!(windows) {
            return [b"MZ\x90\x00", tail].concat();
        }
        let mut b = b"\x7fELF\x02\x01\x01\x00AI\x02\x00\x00\x00\x00\x00".to_vec();
        b.extend_from_slice(tail);
        b
    }

    fn sha(b: &[u8]) -> String {
        Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }

    fn asset_for(b: &[u8]) -> Asset {
        Asset {
            name: "x".into(),
            url: String::new(),
            size: b.len() as u64,
            sha256: Some(sha(b)),
        }
    }

    #[test]
    fn replaces_the_file_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("app.appimage");
        fs::write(&target, b"old").unwrap();
        let new = fake_app(b"new build");
        replace_from(&new[..], &asset_for(&new), &target, |_, _| {}).unwrap();
        assert_eq!(fs::read(&target).unwrap(), new);
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o755, 0o755);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
        // A second update replaces the first one's leftover.
        #[cfg(windows)]
        {
            assert_eq!(fs::read(old_file(&target)).unwrap(), b"old");
            replace_from(&new[..], &asset_for(&new), &target, |_, _| {}).unwrap();
            assert_eq!(fs::read(old_file(&target)).unwrap(), new);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn refuses_bad_downloads_and_keeps_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("app.appimage");
        fs::write(&target, b"old").unwrap();
        let new = fake_app(b"new build");

        let mut wrong_sum = asset_for(&new);
        wrong_sum.sha256 = Some(sha(b"something else"));
        let mut short = asset_for(&new);
        short.size += 1;
        let html = b"<html>not found</html>".to_vec();

        for (bytes, asset) in [(&new, wrong_sum), (&new, short), (&html, asset_for(&html))] {
            assert!(replace_from(&bytes[..], &asset, &target, |_, _| {}).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"old");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}
