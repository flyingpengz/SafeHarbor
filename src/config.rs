//! Settings and backup jobs, saved as TOML in `%APPDATA%\SafeHarbor\config.toml`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

pub const APP_NAME: &str = "SafeHarbor";
pub const PUBLISHER: &str = "flyingpengz";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `%APPDATA%\SafeHarbor` on Windows.
pub fn data_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_NAME)
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// What to do when a file already exists at the destination.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictPolicy {
    #[default]
    Overwrite,
    Skip,
    KeepNewest,
    KeepBoth,
}

impl ConflictPolicy {
    pub const ALL: [ConflictPolicy; 4] = [
        ConflictPolicy::Overwrite,
        ConflictPolicy::Skip,
        ConflictPolicy::KeepNewest,
        ConflictPolicy::KeepBoth,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ConflictPolicy::Overwrite => "Always overwrite",
            ConflictPolicy::Skip => "Always skip",
            ConflictPolicy::KeepNewest => "Keep the newest",
            ConflictPolicy::KeepBoth => "Keep both",
        }
    }
}

/// How a backup is stored.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveFormat {
    /// A plain copy of the files in a folder.
    Folder,
    /// A single compressed .zip file.
    #[default]
    Zip,
}

impl ArchiveFormat {
    pub const ALL: [ArchiveFormat; 2] = [ArchiveFormat::Zip, ArchiveFormat::Folder];

    pub fn label(self) -> &'static str {
        match self {
            ArchiveFormat::Folder => "Folder copy",
            ArchiveFormat::Zip => "Zip archive",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Frequency {
    #[default]
    Daily,
    Weekly,
}

impl Frequency {
    pub const ALL: [Frequency; 2] = [Frequency::Daily, Frequency::Weekly];

    pub fn label(self) -> &'static str {
        match self {
            Frequency::Daily => "Daily",
            Frequency::Weekly => "Weekly",
        }
    }
}

pub const WEEKDAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Schedule {
    pub frequency: Frequency,
    /// 24-hour `HH:MM`.
    pub time: String,
    /// Day for weekly runs: MON..SUN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<String>,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            frequency: Frequency::Daily,
            time: "21:00".into(),
            day: None,
        }
    }
}

impl Schedule {
    pub fn validate(&self) -> Result<()> {
        let ok = self
            .time
            .split_once(':')
            .and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok()?, m.len())))
            .map(|(h, m, mlen)| h < 24 && m < 60 && mlen == 2)
            .unwrap_or(false);
        if !ok {
            bail!("the time '{}' must look like 21:30", self.time);
        }
        if self.frequency == Frequency::Weekly {
            let day = self.day.as_deref().unwrap_or("");
            if !WEEKDAYS.contains(&day) {
                bail!("a weekly schedule needs a day: one of {}", WEEKDAYS.join(", "));
            }
        }
        Ok(())
    }

    pub fn describe(&self) -> String {
        match self.frequency {
            Frequency::Daily => format!("Daily at {}", self.time),
            Frequency::Weekly => format!(
                "Weekly on {} at {}",
                self.day.as_deref().unwrap_or("?"),
                self.time
            ),
        }
    }
}

/// A file or folder to back up.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SourceEntry {
    /// May contain `{drive}`, a leading `!:` (both replaced by the job's source
    /// drive) and `%ENVIRONMENT%` variables.
    pub path: String,
    /// For folders: include subfolders too.
    #[serde(default = "yes")]
    pub recursive: bool,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Job {
    pub name: String,
    pub destination: String,
    pub format: ArchiveFormat,
    pub conflict: ConflictPolicy,
    /// Put each run in its own dated folder or zip.
    pub timestamped: bool,
    /// For timestamped jobs: how many runs to keep (0 keeps all).
    pub keep_last: u32,
    pub keep_folder_dates: bool,
    /// Replaces `{drive}` / `!:` in source paths, e.g. `D:`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_drive: Option<String>,
    pub play_sound: bool,
    pub shutdown_after: bool,
    /// Built-in locations such as `documents` or `chrome` (see presets.rs).
    pub presets: Vec<String>,
    /// Use a different path for a preset, e.g. a portable browser profile.
    pub preset_overrides: BTreeMap<String, String>,
    /// Glob patterns, e.g. `*.tmp` or `**/node_modules/**`.
    pub exclusions: Vec<String>,
    pub sources: Vec<SourceEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
}

impl Default for Job {
    fn default() -> Self {
        let destination = dirs::document_dir()
            .map(|d| d.join("SafeHarbor Backups").to_string_lossy().into_owned())
            .unwrap_or_default();
        Job {
            name: "My backup".into(),
            destination,
            format: ArchiveFormat::Zip,
            conflict: ConflictPolicy::Overwrite,
            timestamped: true,
            keep_last: 5,
            keep_folder_dates: true,
            source_drive: None,
            play_sound: false,
            shutdown_after: false,
            presets: Vec::new(),
            preset_overrides: BTreeMap::new(),
            exclusions: vec!["*.tmp".into(), "~$*".into(), "Thumbs.db".into()],
            sources: Vec::new(),
            schedule: None,
        }
    }
}

/// Job names end up in file names and scheduled task names, so keep them plain.
pub fn validate_job_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        bail!("the job needs a name");
    }
    if name.len() > 64 {
        bail!("the job name is longer than 64 characters");
    }
    if name != name.trim() || name.ends_with('.') {
        bail!("the job name can't start or end with a space or end with a dot");
    }
    if let Some(c) = name
        .chars()
        .find(|c| !(c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')')))
    {
        bail!("the job name can't contain '{c}'");
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub check_for_updates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            check_for_updates: true,
            skipped_version: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    pub jobs: Vec<Job>,
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = config_file();
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("reading settings from {}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("opening {}", path.display())),
        }
    }

    pub fn save(&self) -> Result<()> {
        let mut seen = Vec::new();
        for job in &self.jobs {
            validate_job_name(&job.name).with_context(|| format!("job '{}'", job.name))?;
            let lower = job.name.to_lowercase();
            if seen.contains(&lower) {
                bail!("two jobs are named '{}'", job.name);
            }
            seen.push(lower);
        }
        let dir = data_dir();
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let text = toml::to_string_pretty(self).context("formatting settings")?;
        let path = config_file();
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        fs::rename(&tmp, &path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }

    pub fn find_job(&self, name: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.name.eq_ignore_ascii_case(name))
    }

    pub fn find_job_mut(&mut self, name: &str) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.name.eq_ignore_ascii_case(name))
    }

    /// `base`, or `base (2)`, `base (3)`... whichever is free.
    pub fn unique_name(&self, base: &str) -> String {
        if self.find_job(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} ({n})"))
            .find(|n| self.find_job(n).is_none())
            .expect("an unused name exists")
    }
}

/// Normalises `d`, `D:` or `D:\` to `D:`.
fn normalize_drive(d: &str) -> Option<String> {
    let c = d.trim().chars().next()?;
    c.is_ascii_alphabetic()
        .then(|| format!("{}:", c.to_ascii_uppercase()))
}

/// Expands `{drive}`, a leading `!:` and `%VARS%` in a configured path.
pub fn expand_path(raw: &str, source_drive: Option<&str>) -> PathBuf {
    let drive = source_drive
        .and_then(normalize_drive)
        .or_else(|| std::env::var("SystemDrive").ok().and_then(|d| normalize_drive(&d)))
        .unwrap_or_else(|| "C:".into());
    let mut s = raw.trim().to_string();
    if let Some(rest) = s.strip_prefix("!:") {
        s = format!("{drive}{rest}");
    }
    s = s.replace("{drive}", &drive);
    PathBuf::from(expand_env(&s))
}

fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
