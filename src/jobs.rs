//! Saved backup jobs, for Task Scheduler and scripts: `safeharbor.exe --job <file> --silent`.
//!
//! A job file holds the choices made in the wizard (users, items, backup folder, options). When it
//! runs, SafeHarbor looks at the PC again, so new files are picked up and the dated backup folder
//! is worked out for that day. The settings (logs, email, snapshots...) are the ones saved now.

use crate::app::App;
use crate::engine::{self, AfterJob, Answer, Mode, OnExists, Phase, Prompt};
use crate::items::{self, CATALOG};
use crate::system;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct JobFile {
    pub name: String,
    pub source_drive: String,
    pub users: Vec<String>,
    /// Ticked item IDs.
    pub items: Vec<String>,
    /// Paths changed by hand: (user, item ID, path text).
    pub paths: Vec<(String, String, String)>,
    pub extra_folders: Vec<String>,
    pub extra_flat: Vec<String>,
    pub extra_files: Vec<String>,
    pub wildcards: String,
    pub backup_location: String,
    pub use_subfolder: bool,
    pub subfolder_pattern: String,
    pub skip_browser_cache: bool,
    pub exclude_files_on: bool,
    pub exclude_files: String,
    pub exclude_folders_on: bool,
    pub exclude_folders: Vec<String>,
    pub purge: bool,
    pub keep_folder_dates: bool,
    pub get_size: bool,
    pub on_exists: OnExists,
    pub after: AfterJob,
}

impl Default for JobFile {
    fn default() -> Self {
        JobFile {
            name: String::new(),
            source_drive: String::new(),
            users: Vec::new(),
            items: Vec::new(),
            paths: Vec::new(),
            extra_folders: Vec::new(),
            extra_flat: Vec::new(),
            extra_files: Vec::new(),
            wildcards: String::new(),
            backup_location: String::new(),
            use_subfolder: true,
            subfolder_pattern: "#DATE#\\#COMPUTERNAME#".into(),
            skip_browser_cache: true,
            exclude_files_on: false,
            exclude_files: String::new(),
            exclude_folders_on: false,
            exclude_folders: Vec::new(),
            purge: false,
            keep_folder_dates: true,
            get_size: false,
            on_exists: OnExists::Overwrite,
            after: AfterJob::Nothing,
        }
    }
}

/// Where job files are kept.
pub fn jobs_dir() -> PathBuf {
    engine::app_data_dir().unwrap_or_else(std::env::temp_dir).join("jobs")
}

/// A name that works as a file name and a task name.
pub fn valid_job_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Give the job a name.".into());
    }
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c) || c.is_control()) || n.ends_with('.') {
        return Err("The name can't contain \\ / : * ? \" < > | or end with a dot.".into());
    }
    if n.chars().count() > 80 {
        return Err("Keep the name under 80 characters.".into());
    }
    Ok(n.to_string())
}

impl App {
    /// The current backup choices as a job file.
    pub fn to_job(&mut self, name: &str) -> JobFile {
        let users = self.source_users();
        let items: Vec<String> = CATALOG.iter().filter(|i| self.is_checked(i.id)).map(|i| i.id.to_string()).collect();
        // Only paths changed by hand: the others are looked up again when the job runs.
        let edited: Vec<(String, &'static str, String)> = self.paths.iter().map(|((u, id), t)| (u.clone(), *id, t.clone())).collect();
        let mut paths = Vec::new();
        for (u, id, text) in edited {
            let Some(def) = items::find(id) else { continue };
            if text != self.default_path_text(&u, def) {
                paths.push((u, id.to_string(), text));
            }
        }
        JobFile {
            name: name.to_string(),
            source_drive: self.source_drive.clone(),
            users,
            items,
            paths,
            extra_folders: self.extra_folders.clone(),
            extra_flat: self.extra_flat.clone(),
            extra_files: self.extra_files.clone(),
            wildcards: self.wildcards.clone(),
            backup_location: self.backup_location.clone(),
            use_subfolder: self.use_subfolder,
            subfolder_pattern: self.subfolder_pattern.clone(),
            skip_browser_cache: self.skip_browser_cache,
            exclude_files_on: self.exclude_files_on,
            exclude_files: self.exclude_files.clone(),
            exclude_folders_on: self.exclude_folders_on,
            exclude_folders: self.exclude_folders.clone(),
            purge: self.purge,
            keep_folder_dates: self.keep_folder_dates,
            get_size: self.get_size,
            // Nobody is there to answer "the file exists" when it runs on its own.
            on_exists: if self.on_exists == OnExists::Ask { OnExists::Overwrite } else { self.on_exists },
            after: self.after,
        }
    }

    /// Load a job's choices (a backup of this PC).
    pub fn apply_job(&mut self, job: &JobFile) -> Result<(), String> {
        self.set_mode(Mode::Backup);
        let drive = if job.source_drive.is_empty() { self.system_drive.clone() } else { job.source_drive.clone() };
        if !Path::new(&drive).exists() {
            return Err(format!("the job's source drive {} isn't there", drive));
        }
        self.source_drive = drive;
        self.refresh_profiles();
        self.user_checked = self.profiles.iter().map(|p| job.users.iter().any(|u| u.eq_ignore_ascii_case(p))).collect();
        if !self.user_checked.iter().any(|c| *c) {
            return Err(format!("none of the job's users ({}) are on this PC", job.users.join(", ")));
        }
        if job.backup_location.trim().is_empty() {
            return Err("the job has no backup folder".into());
        }
        self.backup_location = job.backup_location.clone();
        self.use_subfolder = job.use_subfolder;
        self.subfolder_pattern = job.subfolder_pattern.clone();
        self.init_checks();
        for item in CATALOG.iter() {
            self.checked.insert(item.id, job.items.iter().any(|i| i == item.id));
        }
        for (u, id, text) in &job.paths {
            if let Some(def) = items::find(id) {
                self.paths.insert((u.clone(), def.id), text.clone());
            }
        }
        self.extra_folders = job.extra_folders.clone();
        self.extra_flat = job.extra_flat.clone();
        self.extra_files = job.extra_files.clone();
        self.wildcards = job.wildcards.clone();
        self.skip_browser_cache = job.skip_browser_cache;
        self.exclude_files_on = job.exclude_files_on;
        self.exclude_files = job.exclude_files.clone();
        self.exclude_folders_on = job.exclude_folders_on;
        self.exclude_folders = job.exclude_folders.clone();
        self.purge = job.purge;
        self.keep_folder_dates = job.keep_folder_dates;
        self.get_size = job.get_size;
        self.on_exists = if job.on_exists == OnExists::Ask { OnExists::Overwrite } else { job.on_exists };
        self.after = job.after;
        Ok(())
    }

    /// Save the job file and create the scheduled task from the "Schedule" box.
    pub fn schedule_job(&mut self) -> Result<String, String> {
        let f = self.schedule.clone();
        let name = valid_job_name(&f.name)?;
        let at = match f.when {
            system::When::AtSignIn => chrono::Local::now().format("%Y-%m-%d 00:00").to_string(),
            _ => {
                let time = chrono::NaiveTime::parse_from_str(f.time.trim(), "%H:%M").map_err(|_| "Type the time as HH:MM, for example 22:00.".to_string())?;
                let date = if f.when == system::When::Once {
                    chrono::NaiveDate::parse_from_str(f.date.trim(), "%Y-%m-%d").map_err(|_| "Type the date as YYYY-MM-DD, for example 2026-12-31.".to_string())?
                } else {
                    chrono::Local::now().date_naive()
                };
                format!("{} {}", date.format("%Y-%m-%d"), time.format("%H:%M"))
            }
        };
        if f.signed_out && f.password.is_empty() {
            return Err("Type your Windows password, or untick \"Run when I'm signed out\".".into());
        }
        let file = self.save_job_file(&name)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let args = format!("--job \"{}\" --silent", file.display());
        let weekday = system::WEEKDAYS[f.weekday.min(6)];
        system::create_scheduled_task(&name, &exe, &args, f.when, &at, weekday, if f.signed_out { &f.password } else { "" })?;
        Ok(format!(
            "The scheduled task \"{}\" was created (Task Scheduler, SafeHarbor folder).\n\nIt runs:\n{}\n\nKeep SafeHarbor in that folder, or schedule the backup again after moving it.",
            name,
            exe.display()
        ))
    }

    /// Write the current choices to `jobs\<name>.json`.
    pub fn save_job_file(&mut self, name: &str) -> Result<PathBuf, String> {
        let job = self.to_job(name);
        let dir = jobs_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(format!("{name}.json"));
        std::fs::write(&file, serde_json::to_string_pretty(&job).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        Ok(file)
    }

    /// A batch file that runs the job silently.
    pub fn save_job_script(&mut self, name: &str, script: &Path) -> Result<(), String> {
        let name = valid_job_name(name)?;
        let file = self.save_job_file(&name)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::fs::write(script, script_text(&name, &exe, &file)).map_err(|e| e.to_string())
    }
}

/// The batch file's text. `chcp 65001` makes Windows read the paths as UTF-8 (accents in a user
/// name), and a "%" in a path is doubled so it isn't taken for a variable.
fn script_text(name: &str, exe: &Path, job: &Path) -> String {
    let esc = |s: String| s.replace('%', "%%");
    format!(
        "@echo off\r\nchcp 65001 >nul\r\nrem SafeHarbor backup job \"{}\". Run it as administrator.\r\n\"{}\" --job \"{}\" --silent\r\nexit /b %ERRORLEVEL%\r\n",
        esc(name.to_string()),
        esc(exe.display().to_string()),
        esc(job.display().to_string())
    )
}

pub fn load(path: &Path) -> Result<JobFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read the job file \"{}\" ({})", path.display(), e))?;
    serde_json::from_str(&text).map_err(|e| format!("the job file \"{}\" isn't valid ({})", path.display(), e))
}

/// Run a job with no window. Exit code: 0 done, 1 done with errors or failed files, 2 not run or cancelled.
pub fn run_silent(path: &Path) -> i32 {
    let fail = |why: String| {
        system::write_event("ERROR", 6, &format!("SafeHarbor: the scheduled job \"{}\" couldn't start: {}", path.display(), why));
        if let Some(d) = engine::app_data_dir() {
            let logs = d.join("logs");
            let _ = std::fs::create_dir_all(&logs);
            let _ = std::fs::write(logs.join("Scheduled_job_error.txt"), format!("{}\r\n{}\r\n", chrono::Local::now().format("%Y/%m/%d %H:%M"), why));
        }
        2
    };
    let job = match load(path) {
        Ok(j) => j,
        Err(e) => return fail(e),
    };
    let mut app = App::base(None);
    if let Err(e) = app.apply_job(&job) {
        return fail(e);
    }
    let spec = app.build_spec();
    if spec.tasks.is_empty() {
        return fail("nothing to copy".into());
    }
    let handle = engine::start(spec, || {});
    loop {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (phase, prompt, failed, errors) = {
            let p = handle.progress.lock().unwrap();
            (p.phase, p.prompt.clone(), p.failed_files, p.errors)
        };
        // Nobody is there to answer: existing files are overwritten, a lost drive stops the job.
        match prompt {
            Some(Prompt::Exists { .. }) => {
                let _ = handle.answers.send(Answer::Exists { choice: OnExists::Overwrite, apply_to_all: true });
            }
            Some(Prompt::DriveLost { .. }) => {
                let _ = handle.answers.send(Answer::Cancel);
            }
            None => {}
        }
        match phase {
            Phase::Done => return if failed > 0 || errors > 0 { 1 } else { 0 },
            Phase::Cancelled => return 2,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_names() {
        assert!(valid_job_name("Nightly backup").is_ok());
        assert!(valid_job_name("  ").is_err());
        assert!(valid_job_name("a/b").is_err());
        assert!(valid_job_name("end.").is_err());
    }

    #[test]
    fn script_paths_survive_the_command_prompt() {
        let text = script_text("100% backup", Path::new("C:\\José\\safeharbor.exe"), Path::new("C:\\jobs\\100% backup.json"));
        assert!(text.contains("chcp 65001"));
        assert!(text.contains("\"C:\\jobs\\100%% backup.json\""));
        assert!(text.contains("%ERRORLEVEL%"));
    }

    #[test]
    fn job_file_round_trip_and_defaults() {
        let job = JobFile { name: "x".into(), users: vec!["Sam".into()], items: vec!["Desktop".into()], ..Default::default() };
        let text = serde_json::to_string(&job).unwrap();
        let back: JobFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.users, vec!["Sam".to_string()]);
        // Older or hand-written files can leave fields out.
        let partial: JobFile = serde_json::from_str(r#"{"name":"y","backup_location":"D:\\Backups"}"#).unwrap();
        assert!(partial.use_subfolder);
        assert_eq!(partial.on_exists, OnExists::Overwrite);
    }
}
