//! Self-update from this project's GitHub Releases. Checks the latest release, and when it is
//! newer than the running version downloads the `safeharbor.exe` asset, verifies its SHA-256
//! against a `safeharbor.exe.sha256` asset, and swaps it in. It never installs anything whose
//! checksum doesn't match.

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;

/// GitHub repository the updater targets.
#[allow(dead_code)] // shown in the About UI
pub const REPO: &str = "flyingpengz/SafeHarbor";
const API_LATEST: &str = "https://api.github.com/repos/flyingpengz/SafeHarbor/releases/latest";
const ASSET_EXE: &str = "safeharbor.exe";
const ASSET_SHA: &str = "safeharbor.exe.sha256";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

pub struct Available {
    pub version: String,
    exe_url: String,
    sha_url: String,
}

/// Return Some(update) when the latest release is newer than `current` (e.g. env!("CARGO_PKG_VERSION")).
pub fn check(current: &str) -> Result<Option<Available>> {
    let rel: Release = ureq::get(API_LATEST)
        .set("User-Agent", "SafeHarbor-updater")
        .call()
        .context("querying GitHub releases")?
        .into_json()
        .context("parsing release json")?;

    let latest = rel.tag_name.trim_start_matches('v');
    let newer = match (semver::Version::parse(latest), semver::Version::parse(current)) {
        (Ok(l), Ok(c)) => l > c,
        _ => latest != current,
    };
    if !newer {
        return Ok(None);
    }
    let find = |n: &str| rel.assets.iter().find(|a| a.name == n).map(|a| a.browser_download_url.clone());
    let exe_url = find(ASSET_EXE).ok_or_else(|| anyhow!("release has no {ASSET_EXE} asset"))?;
    let sha_url = find(ASSET_SHA).ok_or_else(|| anyhow!("release has no {ASSET_SHA} asset"))?;
    Ok(Some(Available {
        version: latest.to_string(),
        exe_url,
        sha_url,
    }))
}

/// Download, verify and apply an update. Replaces the running executable on success.
pub fn apply(update: &Available) -> Result<()> {
    use sha2::{Digest, Sha256};

    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut ureq::get(&update.exe_url)
            .set("User-Agent", "SafeHarbor-updater")
            .call()
            .context("downloading update")?
            .into_reader(),
        &mut bytes,
    )?;

    let expected = ureq::get(&update.sha_url)
        .set("User-Agent", "SafeHarbor-updater")
        .call()
        .context("downloading checksum")?
        .into_string()?;
    let expected = expected.split_whitespace().next().unwrap_or("").to_lowercase();

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let got = hasher.finalize();
    let got_hex = got.iter().map(|b| format!("{b:02x}")).collect::<String>();
    if got_hex != expected {
        return Err(anyhow!(
            "checksum mismatch — refusing to install (expected {expected}, got {got_hex})"
        ));
    }

    // Write to a temp file next to the exe, then self-replace.
    let tmp = std::env::temp_dir().join("safeharbor-update.exe");
    std::fs::write(&tmp, &bytes)?;
    self_replace::self_replace(&tmp).context("replacing the running executable")?;
    let _ = std::fs::remove_file(&tmp);
    Ok(())
}
