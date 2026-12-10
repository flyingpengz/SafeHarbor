//! Remembered choices (the original keeps them in the [CONFIG] section of its settings file).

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
