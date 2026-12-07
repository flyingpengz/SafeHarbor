//! SafeHarbor configuration and job model, persisted as TOML in `%APPDATA%\SafeHarbor\config.toml`.
//!
//! A *job* is a named set of sources, a destination and options. The command line and the
//! GUI both read and write the same file, so a job made in one shows up in the other.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::paths;

/// How files are written to the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DestKind {
    /// Mirror the sources into a folder tree.
    #[default]
    Folder,
    /// Pack everything into a single `.zip`.
    Zip,
}

/// What to do when a destination file already exists (restore / in-place copy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum OnConflict {
    /// Always replace the existing file.
    #[default]
    Overwrite,
    /// Keep whichever copy is newer.
    KeepNewest,
    /// Keep both; the incoming one gets a numeric suffix.
    KeepBoth,
    /// Leave the existing file untouched.
    Skip,
}

/// What to do once a job finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AfterRun {
    #[default]
    Nothing,
    PlaySound,
    Shutdown,
}

/// A built-in item (a well-known folder or an application's profile) the user can tick
/// instead of browsing for a path. The catalog of these lives in `items`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnownItem {
    /// Stable id, e.g. `desktop`, `chrome`, `thunderbird`.
    pub id: String,
    /// Optional path override; when empty the item's default location is used.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path_override: String,
}

/// One backup/restore/transfer job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub name: String,
    #[serde(default)]
    pub sources: Vec<PathBuf>,
    #[serde(default)]
    pub known_items: Vec<KnownItem>,
    /// Destination. Defaults to empty so configs written by an older SafeHarbor still load;
    /// an empty dest is rejected at run time with a clear message.
    #[serde(default)]
    pub dest: PathBuf,
    #[serde(default)]
    pub dest_kind: DestKind,
    /// Make a new dated subfolder/zip each run instead of writing into `dest` directly.
    #[serde(default)]
    pub dated_subfolder: bool,
    /// Keep at most this many dated backups (0 = keep all).
    #[serde(default)]
    pub keep_last: u32,
    /// Glob patterns to skip, e.g. `*.tmp`, `**/node_modules/**`.
    #[serde(default)]
    pub exclusions: Vec<String>,
    #[serde(default)]
    pub on_conflict: OnConflict,
    /// Use Volume Shadow Copy to read locked files.
    #[serde(default)]
    pub use_vss: bool,
    /// Preserve folder timestamps.
    #[serde(default = "default_true")]
    pub keep_folder_dates: bool,
    #[serde(default)]
    pub after_run: AfterRun,
    #[serde(default)]
    pub copy_timeout_secs: u32,
}

fn default_true() -> bool {
    true
}

impl Job {
    pub fn new(name: impl Into<String>, dest: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            sources: Vec::new(),
            known_items: Vec::new(),
            dest: dest.into(),
            dest_kind: DestKind::Folder,
            dated_subfolder: true,
            keep_last: 0,
            exclusions: Vec::new(),
            on_conflict: OnConflict::Overwrite,
            use_vss: false,
            keep_folder_dates: true,
            after_run: AfterRun::Nothing,
            copy_timeout_secs: 0,
        }
    }
}

/// SMTP settings for emailing the run log (optional; the original's "SendLog").
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmailSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default)]
    pub smtp_port: u16,
    #[serde(default)]
    pub auth_required: bool,
    #[serde(default)]
    pub username: String,
    /// Stored DPAPI-protected (base64) when set via the app; never written in clear.
    #[serde(default)]
    pub password_protected: String,
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub recipients: String,
    /// May contain `%UserName%` / `%ComputerName%` placeholders.
    #[serde(default)]
    pub subject: String,
    /// `all`, `errors`, or `warnings`.
    #[serde(default)]
    pub send_which: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub check_for_updates: bool,
    #[serde(default)]
    pub email: EmailSettings,
}

/// The whole persisted file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub jobs: Vec<Job>,
}

impl Config {
    /// Load `config.toml`, or return defaults if it doesn't exist yet.
    pub fn load() -> Result<Self> {
        let file = paths::config_file()?;
        Self::load_from(&file)
    }

    pub fn load_from(file: &Path) -> Result<Self> {
        if !file.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(file)
            .with_context(|| format!("reading {}", file.display()))?;
        let cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", file.display()))?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        let file = paths::config_file()?;
        self.save_to(&file)
    }

    /// Write atomically: to a temp file, then rename over the target.
    pub fn save_to(&self, file: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        let tmp = file.with_extension("toml.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, file).with_context(|| format!("replacing {}", file.display()))?;
        Ok(())
    }

    pub fn job(&self, name: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.name.eq_ignore_ascii_case(name))
    }

    pub fn job_mut(&mut self, name: &str) -> Option<&mut Job> {
        self.jobs
            .iter_mut()
            .find(|j| j.name.eq_ignore_ascii_case(name))
    }

    /// Insert or replace a job by name.
    pub fn upsert_job(&mut self, job: Job) {
        if let Some(slot) = self.job_mut(&job.name) {
            *slot = job;
        } else {
            self.jobs.push(job);
        }
    }
}
