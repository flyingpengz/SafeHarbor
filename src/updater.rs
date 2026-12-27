//! Updates from SafeHarbor's GitHub Releases.
//!
//! Same release format as the SafeHarbor project: each release carries a `safeharbor.exe` asset
//! and a `safeharbor.exe.sha256` asset. A release is offered only when its tag (e.g. `v0.4.0`) is
//! newer than this build's version, and the download is installed only when its SHA-256 matches.
//! Requests carry a generic user agent and nothing about the computer or the person.

use serde::Deserialize;
use std::sync::{Arc, Mutex};

pub const REPO_URL: &str = "https://github.com/flyingpengz/SafeHarbor";
const API_LATEST: &str = "https://api.github.com/repos/flyingpengz/SafeHarbor/releases/latest";
const ASSET_EXE: &str = "safeharbor.exe";
const ASSET_SHA: &str = "safeharbor.exe.sha256";
const USER_AGENT: &str = "SafeHarbor-updater";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Clone, Debug)]
pub struct Available {
    pub version: String,
    pub page: String,
    exe_url: String,
    sha_url: String,
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Available),
    Installing(String),
    /// Installed; the new version starts on the next launch (or with "Restart now").
    Installed(String),
    Failed(String),
}

pub type Shared = Arc<Mutex<State>>;

pub fn new_shared() -> Shared {
    Arc::new(Mutex::new(State::Idle))
}

/// Starts a check in the background. `repaint` is called when the result is in.
pub fn check_in_background(state: &Shared, repaint: impl Fn() + Send + 'static) {
    {
        let mut s = state.lock().unwrap();
        if matches!(*s, State::Checking | State::Installing(_) | State::Installed(_)) {
            return;
        }
        *s = State::Checking;
    }
    let state = state.clone();
    std::thread::spawn(move || {
        let result = match check() {
            Ok(Some(a)) => State::Available(a),
            Ok(None) => State::UpToDate,
            Err(e) => State::Failed(e),
        };
        *state.lock().unwrap() = result;
        repaint();
    });
}

/// Downloads, verifies and installs an update in the background.
pub fn install_in_background(state: &Shared, update: Available, repaint: impl Fn() + Send + 'static) {
    *state.lock().unwrap() = State::Installing(update.version.clone());
    let state = state.clone();
    std::thread::spawn(move || {
        let result = match apply(&update) {
            Ok(()) => State::Installed(update.version.clone()),
            Err(e) => State::Failed(e),
        };
        *state.lock().unwrap() = result;
        repaint();
    });
}

/// Starts the (new) program again and lets the caller close this one.
pub fn restart() -> bool {
    match std::env::current_exe() {
        Ok(exe) => std::process::Command::new(exe).spawn().is_ok(),
        Err(_) => false,
    }
}

/// A pretend "new version" notice, only for `--page update` screenshots (it has nothing to download).
pub fn preview_state() -> State {
    State::Available(Available { version: "0.4.0".into(), page: format!("{REPO_URL}/releases"), exe_url: String::new(), sha_url: String::new() })
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(60)).build()
}

/// For the program itself (about 20 MB): slow connections may take as long as they need, as long
/// as data keeps coming.
fn download_agent() -> ureq::Agent {
    let wait = std::time::Duration::from_secs(60);
    ureq::AgentBuilder::new().timeout_connect(wait).timeout_read(wait).build()
}

fn is_newer(latest: &str, current: &str) -> bool {
    match (semver::Version::parse(latest), semver::Version::parse(current)) {
        (Ok(l), Ok(c)) => l > c,
        _ => false,
    }
}

fn check() -> Result<Option<Available>, String> {
    let resp = agent()
        .get(API_LATEST)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .call();
    let text = match resp {
        Ok(r) => r.into_string().map_err(|e| format!("Could not read GitHub's answer ({e})"))?,
        // No release published yet.
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(format!("Could not reach GitHub ({e})")),
    };
    let rel: Release = serde_json::from_str(&text).map_err(|e| format!("Unexpected answer from GitHub ({e})"))?;
    let latest = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    if !is_newer(&latest, CURRENT) {
        return Ok(None);
    }
    let find = |n: &str| rel.assets.iter().find(|a| a.name.eq_ignore_ascii_case(n)).map(|a| a.browser_download_url.clone());
    let exe_url = find(ASSET_EXE).ok_or_else(|| format!("Release {latest} has no {ASSET_EXE} file"))?;
    let sha_url = find(ASSET_SHA).ok_or_else(|| format!("Release {latest} has no {ASSET_SHA} file"))?;
    let page = if rel.html_url.is_empty() { format!("{REPO_URL}/releases") } else { rel.html_url };
    Ok(Some(Available { version: latest, page, exe_url, sha_url }))
}

fn apply(update: &Available) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut bytes = Vec::new();
    download_agent()
        .get(&update.exe_url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("Download failed ({e})"))?
        .into_reader()
        .take(512 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Download failed ({e})"))?;
    let expected = agent()
        .get(&update.sha_url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("Checksum download failed ({e})"))?
        .into_string()
        .map_err(|e| format!("Checksum download failed ({e})"))?;
    let expected = expected.split_whitespace().next().unwrap_or("").to_lowercase();
    let got: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if expected.len() != 64 || got != expected {
        return Err("The download didn't match its checksum, so it was not installed.".into());
    }
    let tmp = std::env::temp_dir().join(format!("safeharbor-update-{}.exe", std::process::id()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("Could not save the update ({e})"))?;
    let result = self_replace::self_replace(&tmp).map_err(|e| format!("Could not install the update ({e})"));
    let _ = std::fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn version_order() {
        assert!(is_newer("0.4.0", "0.3.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.3.0"));
        assert!(!is_newer("0.3.0", "0.3.0"));
        assert!(!is_newer("garbage", "0.3.0"));
    }
}
