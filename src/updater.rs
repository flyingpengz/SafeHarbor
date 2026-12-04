//! Updates from GitHub Releases.
//!
//! Checks `releases/latest`, compares its tag with this build's version, and
//! can download the release's Windows asset. A download is only kept if its
//! SHA-256 matches the digest GitHub publishes for the asset, or a
//! `<asset>.sha256` / `SHA256SUMS` file attached to the same release.

use crate::config::{APP_NAME, VERSION};
use anyhow::{anyhow, bail, Context, Result};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const GITHUB_OWNER: &str = "flyingpengz";
pub const GITHUB_REPO: &str = "SafeHarbor";

pub fn repo_url() -> String {
    format!("https://github.com/{GITHUB_OWNER}/{GITHUB_REPO}")
}

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    /// e.g. `sha256:9f86d0...`
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub latest: Version,
    pub release: Release,
}

impl UpdateInfo {
    pub fn title(&self) -> String {
        self.release
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| self.release.tag_name.clone())
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .user_agent(&format!("{APP_NAME}/{VERSION}"))
        .https_only(true)
        .build()
}

fn parse_version(tag: &str) -> Result<Version> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    Version::parse(t).with_context(|| format!("the release tag '{tag}' isn't a version like v1.2.3"))
}

/// Returns the latest release if it is newer than this build.
pub fn check() -> Result<Option<UpdateInfo>> {
    let url = format!("https://api.github.com/repos/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest");
    let resp = match agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .call()
    {
        Ok(r) => r,
        // No published release yet.
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => bail!("couldn't reach GitHub to check for updates: {e}"),
    };
    let release: Release = resp.into_json().context("reading the GitHub release")?;
    let latest = parse_version(&release.tag_name)?;
    let current = Version::parse(VERSION)?;
    log::info!("Update check: running {current}, latest release {latest}");
    Ok((latest > current).then_some(UpdateInfo { latest, release }))
}

fn is_checksum_file(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".sha256") || n.ends_with(".sha256sum") || n.contains("sha256sums") || n.contains("checksums")
}

/// The asset to install: an x64 `.exe` or `.msi`, preferring one named SafeHarbor.
pub fn pick_asset(release: &Release) -> Option<&Asset> {
    let score = |a: &Asset| -> i32 {
        let n = a.name.to_ascii_lowercase();
        if is_checksum_file(&n) {
            return -1;
        }
        let mut s = if n.ends_with(".exe") {
            3
        } else if n.ends_with(".msi") {
            2
        } else {
            return -1;
        };
        if n.contains("x86_64") || n.contains("x64") || n.contains("win64") {
            s += 2;
        }
        if n.contains("safeharbor") {
            s += 1;
        }
        if n.contains("arm64") || n.contains("aarch64") {
            s -= 10;
        }
        s
    };
    release
        .assets
        .iter()
        .filter(|a| score(a) >= 0)
        .max_by_key(|a| score(a))
}

fn expected_sha256(agent: &ureq::Agent, release: &Release, asset: &Asset) -> Result<Option<String>> {
    if let Some(h) = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
        return Ok(Some(h.to_ascii_lowercase()));
    }
    let single_name = format!("{}.sha256", asset.name.to_ascii_lowercase());
    for a in &release.assets {
        let n = a.name.to_ascii_lowercase();
        let single = n == single_name;
        if !(single || is_checksum_file(&n)) || a.size > 1_000_000 {
            continue;
        }
        let text = agent
            .get(&a.browser_download_url)
            .call()
            .map_err(|e| anyhow!("downloading {}: {e}", a.name))?
            .into_string()?;
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let (Some(hash), file) = (it.next(), it.next()) else { continue };
            let names_asset = file
                .map(|f| f.trim_start_matches('*').eq_ignore_ascii_case(&asset.name))
                .unwrap_or(false);
            if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) && (single || names_asset) {
                return Ok(Some(hash.to_ascii_lowercase()));
            }
        }
    }
    Ok(None)
}

/// Downloads the release asset to a temporary folder and verifies it.
pub fn download(info: &UpdateInfo, on_progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf> {
    let asset = pick_asset(&info.release)
        .ok_or_else(|| anyhow!("release {} has no Windows .exe or .msi to download", info.release.tag_name))?;
    if !asset.browser_download_url.starts_with("https://") {
        bail!("the download link isn't HTTPS");
    }
    let agent = agent();
    let expected = expected_sha256(&agent, &info.release, asset)?.ok_or_else(|| {
        anyhow!(
            "release {} publishes no SHA-256 for {}, so it won't be installed automatically. Open the release page instead.",
            info.release.tag_name,
            asset.name
        )
    })?;
    let file_name = Path::new(&asset.name)
        .file_name()
        .ok_or_else(|| anyhow!("the asset name '{}' isn't a file name", asset.name))?;
    let dir = std::env::temp_dir().join("SafeHarbor-update");
    fs::create_dir_all(&dir)?;
    let dest = dir.join(file_name);

    let resp = agent
        .get(&asset.browser_download_url)
        .call()
        .map_err(|e| anyhow!("downloading {}: {e}", asset.name))?;
    let mut reader = resp.into_reader();
    let mut out = File::create(&dest).with_context(|| format!("creating {}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 128 * 1024];
    let mut done = 0u64;
    let result = (|| -> Result<()> {
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            done += n as u64;
            on_progress(done, asset.size);
        }
        out.flush()?;
        if done != asset.size {
            bail!("the download stopped early ({done} of {} bytes)", asset.size);
        }
        let got = crate::engine::to_hex(&hasher.finalize());
        if got != expected {
            bail!("the download's SHA-256 doesn't match the release; it was deleted");
        }
        Ok(())
    })();
    drop(out);
    if let Err(e) = result {
        let _ = fs::remove_file(&dest);
        return Err(e);
    }
    log::info!("Downloaded and verified {}", dest.display());
    Ok(dest)
}

/// Installs a verified download. A bare `.exe` replaces this program (and is
/// relaunched when `relaunch` is set); an installer or `.msi` is started.
/// The caller should exit afterwards.
pub fn install(downloaded: &Path, relaunch: bool) -> Result<()> {
    let name = downloaded
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name.ends_with(".msi") {
        Command::new("msiexec").arg("/i").arg(downloaded).spawn().context("starting the installer")?;
    } else if name.contains("setup") || name.contains("install") {
        Command::new(downloaded).spawn().context("starting the installer")?;
    } else if name.ends_with(".exe") {
        self_replace::self_replace(downloaded).context("replacing safeharbor.exe")?;
        let _ = fs::remove_file(downloaded);
        log::info!("Replaced safeharbor.exe with the new version");
        if relaunch {
            let exe = std::env::current_exe()?;
            Command::new(exe).spawn().context("restarting SafeHarbor")?;
        }
    } else {
        bail!("don't know how to install {}", downloaded.display());
    }
    Ok(())
}

pub fn open_release_page(info: &UpdateInfo) {
    if let Err(e) = open::that(&info.release.html_url) {
        log::warn!("Couldn't open {}: {e}", info.release.html_url);
    }
}
