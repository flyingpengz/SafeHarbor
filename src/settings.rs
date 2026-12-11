//! Remembered choices, saved as JSON in the app's data folder.

use crate::engine::{self, AfterJob, OnExists};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub last_backup_folder: String,
    pub backup_in_subfolder: bool,
    pub subfolder_pattern: String,
    pub keep_folders_dates: bool,
    pub get_backup_size_before_run: bool,
    pub on_exists: OnExists,
    pub after_job: AfterJob,
    pub exclude_files: String,
    pub exclude_files_on: bool,
    /// Copy files that programs keep open from a Volume Shadow Copy snapshot (administrator only).
    pub use_vss: bool,
    /// After copying, compare each copy with the original byte for byte (slower).
    pub verify_contents: bool,
    /// Give up on a file when its copy makes no progress for this many seconds (0 = never).
    pub copy_timeout_secs: u64,
    /// Leave out folders with these names anywhere (e.g. "node_modules;Temp").
    pub exclude_folder_names: String,
    pub exclude_folder_names_on: bool,
    /// Browsers: copy only the bookmarks (and the files that go with them), not the whole profile.
    pub bookmarks_only: bool,
    /// When to keep the job's log file.
    pub keep_logs: LogKeep,
    /// Restore / transfer: also put the log on the signed-in user's desktop.
    pub desktop_logs: bool,
    /// Write job start / end to the Windows event log (for RMM tools).
    pub event_log: bool,
    pub email: EmailSettings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum LogKeep {
    Always,
    Problems,
    ErrorsOnly,
    Never,
}

impl LogKeep {
    pub const ALL: [LogKeep; 4] = [LogKeep::Always, LogKeep::Problems, LogKeep::ErrorsOnly, LogKeep::Never];
    pub fn label(self) -> &'static str {
        match self {
            LogKeep::Always => "Always save the log",
            LogKeep::Problems => "Save the log when there are warnings or errors",
            LogKeep::ErrorsOnly => "Save the log only when there are errors",
            LogKeep::Never => "Never save the log",
        }
    }
    pub fn keep(self, warnings: u32, errors: u32) -> bool {
        match self {
            LogKeep::Always => true,
            LogKeep::Problems => warnings > 0 || errors > 0,
            LogKeep::ErrorsOnly => errors > 0,
            LogKeep::Never => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum EmailWhen {
    Never,
    Always,
    Problems,
}

impl EmailWhen {
    pub const ALL: [EmailWhen; 3] = [EmailWhen::Never, EmailWhen::Always, EmailWhen::Problems];
    pub fn label(self) -> &'static str {
        match self {
            EmailWhen::Never => "Don't email the log",
            EmailWhen::Always => "Email the log after every job",
            EmailWhen::Problems => "Email the log when there are warnings or errors",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EmailSettings {
    pub when: EmailWhen,
    pub server: String,
    pub port: u16,
    /// STARTTLS (port 587 or 25).
    pub tls: bool,
    pub user: String,
    /// Kept encrypted for this Windows account (see creds::protect).
    pub password: String,
    pub from: String,
    pub to: String,
}

impl Default for EmailSettings {
    fn default() -> Self {
        EmailSettings { when: EmailWhen::Never, server: String::new(), port: 587, tls: true, user: String::new(), password: String::new(), from: String::new(), to: String::new() }
    }
}

impl EmailSettings {
    pub fn should_send(&self, warnings: u32, errors: u32) -> bool {
        match self.when {
            EmailWhen::Never => false,
            EmailWhen::Always => true,
            EmailWhen::Problems => warnings > 0 || errors > 0,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            last_backup_folder: String::new(),
            // Original combo box text: "#DATE#\#COMPUTERNAME#"; BackupInSubFolder=NO in its settings file.
            backup_in_subfolder: true,
            subfolder_pattern: "#DATE#\\#COMPUTERNAME#".into(),
            keep_folders_dates: true,
            get_backup_size_before_run: false,
            // Original settings file: AlwaysOverWrite=1.
            on_exists: OnExists::Overwrite,
            after_job: AfterJob::Nothing,
            exclude_files: "*.tmp;*~*.*".into(),
            exclude_files_on: false,
            use_vss: true,
            verify_contents: false,
            copy_timeout_secs: 0,
            exclude_folder_names: "node_modules;$RECYCLE.BIN".into(),
            exclude_folder_names_on: false,
            bookmarks_only: false,
            keep_logs: LogKeep::Always,
            desktop_logs: true,
            event_log: true,
            email: EmailSettings::default(),
        }
    }
}

impl Settings {
    fn path() -> Option<std::path::PathBuf> {
        engine::app_data_dir().map(|d| d.join("settings.json"))
    }

    pub fn load() -> Settings {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(t) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, t);
            }
        }
    }
}
