//! Update checking shared by the model editor and Malen.org.
//!
//! Both apps are released into one public GitHub repo under their own tags
//! (`model-editor-v0.3.4`, `malen-v0.1.1`). The checker lists the repo's
//! releases, keeps the newest one whose tag starts with the app's prefix,
//! and compares its version with the running build. It never downloads or
//! replaces anything: installing goes through Gear Lever (which reads the
//! update information baked into each AppImage) or the release page.

use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Where releases are published: a public repo that holds only release
/// files, because the code repo is private and GitHub hides a private repo's
/// releases from anyone not signed in. Keep in step with RELEASES_REPO in
/// packaging/appimage/build-appimage.sh.
pub const OWNER: &str = "TheQuartzite";
pub const REPO: &str = "TPF3-bits-and-bobs-releases";

/// What the last check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// No check run yet.
    Idle,
    Checking,
    UpToDate {
        latest: String,
    },
    Available {
        version: String,
        page: String,
    },
    Failed(String),
}

/// One app's checker. Call [`Checker::start`] to check in the background and
/// [`Checker::poll`] every frame to pick up the answer.
pub struct Checker {
    tag_prefix: &'static str,
    current: &'static str,
    rx: Option<Receiver<State>>,
    pub state: State,
}

impl Checker {
    /// `tag_prefix` is e.g. `"model-editor-v"`; `current` is the running
    /// version, normally `env!("CARGO_PKG_VERSION")`.
    pub fn new(tag_prefix: &'static str, current: &'static str) -> Self {
        Self {
            tag_prefix,
            current,
            rx: None,
            state: State::Idle,
        }
    }

    pub fn current(&self) -> &str {
        self.current
    }

    /// Starts a check on a background thread unless one is running.
    /// `wake` is called when the answer is ready (pass the UI's repaint).
    pub fn start(&mut self, wake: impl FnOnce() + Send + 'static) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (prefix, current) = (self.tag_prefix, self.current);
        thread::spawn(move || {
            let _ = tx.send(check(prefix, current));
            wake();
        });
        self.rx = Some(rx);
        self.state = State::Checking;
    }

    /// Picks up a finished check. Returns true when the state changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(s) => {
                self.state = s;
                self.rx = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.state = State::Failed("the update check stopped unexpectedly".into());
                self.rx = None;
                true
            }
        }
    }
}

/// True when this process runs from an AppImage (Gear Lever can update it).
pub fn running_as_appimage() -> bool {
    std::env::var_os("APPIMAGE").is_some()
}

/// Opens a web page in the desktop's browser.
pub fn open_in_browser(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn check(prefix: &str, current: &str) -> State {
    match fetch() {
        Ok(releases) => pick(&releases, prefix, current),
        Err(e) => State::Failed(e),
    }
}

fn fetch() -> Result<Vec<Release>, String> {
    let url = format!("https://api.github.com/repos/{OWNER}/{REPO}/releases?per_page=100");
    // ring is deprecated in rustls only for lacking post-quantum key
    // exchange; that doesn't matter for reading public release data.
    #[allow(deprecated)]
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into();
    let mut resp = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header(
            "User-Agent",
            concat!("tpf3-update-check/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => {
                "no public releases found (is the repository private?)".to_string()
            }
            ureq::Error::StatusCode(403) | ureq::Error::StatusCode(429) => {
                "GitHub is rate limiting update checks; try again in an hour".to_string()
            }
            other => format!("could not reach GitHub: {other}"),
        })?;
    resp.body_mut()
        .read_json::<Vec<Release>>()
        .map_err(|e| format!("GitHub sent an unexpected answer: {e}"))
}

fn pick(releases: &[Release], prefix: &str, current: &str) -> State {
    let newest = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let v = r.tag_name.strip_prefix(prefix)?;
            Some((parse(v)?, v, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((latest, latest_str, rel)) = newest else {
        return State::Failed("no releases of this app have been published yet".into());
    };
    match parse(current) {
        Some(cur) if latest > cur => State::Available {
            version: latest_str.to_string(),
            page: rel.html_url.clone(),
        },
        _ => State::UpToDate {
            latest: latest_str.to_string(),
        },
    }
}

/// "0.3.4" -> [0, 3, 4]. Anything after a '-' or '+' is ignored.
fn parse(v: &str) -> Option<Vec<u64>> {
    let core = v.split(['-', '+']).next()?;
    core.split('.').map(|p| p.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "talks to GitHub"]
    fn live_check() {
        println!("{:?}", super::check("model-editor-v", "0.0.1"));
    }

    use super::*;

    fn rel(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            html_url: format!("https://example.invalid/{tag}"),
            draft: false,
            prerelease: false,
        }
    }

    #[test]
    fn picks_newest_for_this_app_only() {
        let r = [
            rel("malen-v9.0.0"),
            rel("model-editor-v0.3.10"),
            rel("model-editor-v0.3.9"),
        ];
        assert_eq!(
            pick(&r, "model-editor-v", "0.3.4"),
            State::Available {
                version: "0.3.10".into(),
                page: "https://example.invalid/model-editor-v0.3.10".into()
            }
        );
    }

    #[test]
    fn same_or_older_is_up_to_date() {
        let r = [rel("model-editor-v0.3.4")];
        assert_eq!(
            pick(&r, "model-editor-v", "0.3.4"),
            State::UpToDate {
                latest: "0.3.4".into()
            }
        );
        assert_eq!(
            pick(&r, "model-editor-v", "0.4.0"),
            State::UpToDate {
                latest: "0.3.4".into()
            }
        );
    }

    #[test]
    fn skips_prereleases_and_unknown_tags() {
        let mut pre = rel("malen-v0.2.0");
        pre.prerelease = true;
        let r = [pre, rel("malen-vbroken"), rel("malen-v0.1.1")];
        assert!(
            matches!(pick(&r, "malen-v", "0.1.0"), State::Available { version, .. } if version == "0.1.1")
        );
    }

    #[test]
    fn no_releases_yet() {
        assert!(matches!(pick(&[], "malen-v", "0.1.0"), State::Failed(_)));
    }
}

#[cfg(feature = "ui")]
pub mod ui;
