//! The copy engine: lists the files, copies them on a background thread and reports progress.
//!
//! Copy rules: copy each file, check that the target exists, and on failure log a warning and try
//! exactly once more; then log "Copy failed. Skipping to next file", count a failure and check that
//! the target drive is still reachable (asking Continue / Cancel if it is not).

#![allow(deprecated)] // filetime::set_file_mtime also works on folders, which std::fs::set_times does not on Windows

use crate::items::{self, Gen, Report};
use crate::system;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

pub const INDEX_FILE: &str = "SafeHarbor.json";
/// Name used by backups made before the rename; still read so old backups can be restored.
pub const LEGACY_INDEX_FILE: &str = "OpenAutoBackup.json";

/// The backup index inside a backup folder (falls back to the old name for older backups).
pub fn index_file(dir: &Path) -> PathBuf {
    let new = dir.join(INDEX_FILE);
    let old = dir.join(LEGACY_INDEX_FILE);
    if !new.is_file() && old.is_file() {
        old
    } else {
        new
    }
}
/// Files above this size are copied in chunks so the progress bar moves during the copy.
pub const PROGRESS_COPY_THRESHOLD: u64 = 0x3ff;
pub const CHUNK: usize = 1 << 20;
/// The progress bar's range.
pub const PROGRESS_MAX: u32 = 10_000;
/// How many extra attempts to make after a failed copy.
pub const RETRIES: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Mode {
    Backup,
    Restore,
    Transfer,
}

impl Mode {
    pub fn title(self) -> &'static str {
        match self {
            Mode::Backup => "Back up data",
            Mode::Restore => "Restore data",
            Mode::Transfer => "Transfer data",
        }
    }
    pub fn log_prefix(self) -> &'static str {
        match self {
            Mode::Backup => "Backup",
            Mode::Restore => "Restore",
            Mode::Transfer => "Transfer",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum OnExists {
    Ask,
    Overwrite,
    Skip,
    KeepBoth,
    KeepNewest,
}

impl OnExists {
    pub const ALL: [OnExists; 5] = [OnExists::Ask, OnExists::Overwrite, OnExists::Skip, OnExists::KeepBoth, OnExists::KeepNewest];
    pub fn label(self) -> &'static str {
        match self {
            OnExists::Ask => "Ask me what to do",
            OnExists::Overwrite => "Overwrite them",
            OnExists::Skip => "Skip them",
            OnExists::KeepBoth => "Keep both (rename current file)",
            OnExists::KeepNewest => "Keep newest",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AfterJob {
    Nothing,
    Sound,
    Shutdown,
    Quit,
}

impl AfterJob {
    pub const ALL: [AfterJob; 4] = [AfterJob::Nothing, AfterJob::Sound, AfterJob::Shutdown, AfterJob::Quit];
    pub fn label(self) -> &'static str {
        match self {
            AfterJob::Nothing => "Do nothing when finished",
            AfterJob::Sound => "Play a sound when finished",
            AfterJob::Shutdown => "Shut down the computer when finished",
            AfterJob::Quit => "Quit when finished",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Source {
    /// Copy a folder. `patterns` limits it to matching file names; `browser` allows skipping caches.
    Dir { path: PathBuf, patterns: Option<Vec<String>>, browser: bool },
    File(PathBuf),
    Report(Report),
    /// Data gathered from this machine into a staging folder, then copied like a folder.
    Generated(Gen),
}

#[derive(Clone, Debug)]
pub struct Task {
    /// Shown in the log, e.g. "Sam - My documents".
    pub label: String,
    pub source: Source,
    /// Target folder for `Dir`, target file for `File` and `Report`.
    pub target: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexEntry {
    pub user: Option<String>,
    pub item: String,
    /// Where it came from, as a template ({P} profile, {D} drive) or an absolute path for extras.
    pub template: String,
    /// Where it is inside the backup folder (relative).
    pub stored: String,
    pub is_file: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct BackupIndex {
    pub app: String,
    pub version: u32,
    pub computer: String,
    pub date: String,
    pub source_drive: String,
    pub users: Vec<String>,
    pub entries: Vec<IndexEntry>,
}

impl BackupIndex {
    pub fn load(path: &Path) -> Option<BackupIndex> {
        let text = fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// Find backups below a folder (the folder itself and up to three levels down).
pub fn find_backups(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        if index_file(dir).is_file() {
            out.push(dir.to_path_buf());
            return;
        }
        if depth == 0 {
            return;
        }
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                if e.file_type().map(|t| t.is_dir() && !t.is_symlink()).unwrap_or(false) {
                    walk(&e.path(), depth - 1, out);
                }
            }
        }
    }
    walk(root, 3, &mut found);
    found.sort();
    found.reverse();
    found
}

#[derive(Clone, Debug)]
pub struct JobSpec {
    pub mode: Mode,
    pub tasks: Vec<Task>,
    pub exclude_files: Vec<String>,
    pub exclude_dirs: Vec<PathBuf>,
    pub skip_browser_cache: bool,
    pub on_exists: OnExists,
    pub purge: bool,
    pub keep_folder_dates: bool,
    pub check_size: bool,
    pub remove_source: bool,
    pub after: AfterJob,
    /// Backup folder (backup mode): logs and the index go here.
    pub backup_root: Option<PathBuf>,
    pub index: Option<BackupIndex>,
    /// Restore/transfer: a wallpaper picture to set as the signed-in user's desktop background
    /// once everything is copied.
    pub set_wallpaper: Option<PathBuf>,
    /// Restore: saved settings to put back once their folder is copied (Wi-Fi networks, icon layout).
    pub apply_after: Vec<(Gen, PathBuf)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Title,
    Info,
    Ok,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub level: Level,
    pub time: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub enum Prompt {
    /// A file already exists in the target.
    Exists { target: String, source_info: String, target_info: String },
    /// The target drive or network folder can't be reached.
    DriveLost { message: String },
}

#[derive(Clone, Copy, Debug)]
pub enum Answer {
    Exists { choice: OnExists, apply_to_all: bool },
    Continue,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Listing,
    Copying,
    Finishing,
    Done,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub phase: Phase,
    pub total_files: u64,
    pub total_bytes: u64,
    pub copied_files: u64,
    pub copied_bytes: u64,
    pub failed_files: u64,
    pub failed_bytes: u64,
    /// Bytes of files left alone because they already existed (Skip / Keep newest).
    pub skipped_bytes: u64,
    pub done_bytes: u64,
    pub current: String,
    pub log: Vec<LogLine>,
    pub warnings: u32,
    pub errors: u32,
    pub prompt: Option<Prompt>,
    pub log_file: Option<PathBuf>,
    pub quit_requested: bool,
    /// Files that could not be copied (or didn't match the original afterwards): label, source, target.
    pub failed: Vec<(String, PathBuf, PathBuf)>,
    /// Restore: the folder holding saved browser passwords, ready to import into the browsers.
    pub passwords_dir: Option<PathBuf>,
}

impl Default for Progress {
    fn default() -> Self {
        Progress {
            phase: Phase::Listing,
            total_files: 0,
            total_bytes: 0,
            copied_files: 0,
            copied_bytes: 0,
            failed_files: 0,
            failed_bytes: 0,
            skipped_bytes: 0,
            done_bytes: 0,
            current: String::new(),
            log: Vec::new(),
            warnings: 0,
            errors: 0,
            prompt: None,
            log_file: None,
            quit_requested: false,
            failed: Vec::new(),
            passwords_dir: None,
        }
    }
}

impl Progress {
    /// Bytes of files that are finished one way or another (copied, skipped or failed).
    fn finished_bytes(&self) -> u64 {
        self.copied_bytes + self.skipped_bytes + self.failed_bytes
    }

    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            if self.total_files == 0 {
                return if matches!(self.phase, Phase::Done) { 1.0 } else { 0.0 };
            }
            return (self.copied_files + self.failed_files) as f32 / self.total_files as f32;
        }
        let steps = (self.done_bytes as f64 / self.total_bytes as f64 * PROGRESS_MAX as f64) as u32;
        steps.min(PROGRESS_MAX) as f32 / PROGRESS_MAX as f32
    }
}

pub struct JobHandle {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
    pub answers: Sender<Answer>,
}

struct Ctx {
    p: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    answers: Receiver<Answer>,
    repaint: Box<dyn Fn() + Send>,
    html: Vec<LogLine>,
    /// Why the last copy attempt failed (shown in the log).
    last_error: Option<String>,
}

impl Ctx {
    fn log(&mut self, level: Level, text: impl Into<String>) {
        let line = LogLine { level, time: chrono::Local::now().format("%H:%M:%S").to_string(), text: text.into() };
        self.html.push(line.clone());
        let mut p = self.p.lock().unwrap();
        match level {
            Level::Warning => p.warnings += 1,
            Level::Error => p.errors += 1,
            _ => {}
        }
        p.log.push(line);
        if p.log.len() > 5000 {
            p.log.drain(0..1000);
        }
        drop(p);
        (self.repaint)();
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    fn ask(&mut self, prompt: Prompt) -> Answer {
        self.p.lock().unwrap().prompt = Some(prompt);
        (self.repaint)();
        loop {
            if self.cancelled() {
                self.p.lock().unwrap().prompt = None;
                return Answer::Cancel;
            }
            match self.answers.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => {
                    self.p.lock().unwrap().prompt = None;
                    return a;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Answer::Cancel,
            }
        }
    }
}

struct FileJob {
    src: PathBuf,
    dst: PathBuf,
    size: u64,
    label_idx: usize,
}

pub fn start(spec: JobSpec, repaint: impl Fn() + Send + 'static) -> JobHandle {
    let progress = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctx = Ctx { p: progress.clone(), cancel: cancel.clone(), answers: rx, repaint: Box::new(repaint), html: Vec::new(), last_error: None };
    std::thread::spawn(move || run(spec, &mut ctx));
    JobHandle { progress, cancel, answers: tx }
}

fn is_excluded_dir(path: &Path, spec: &JobSpec, browser: bool) -> bool {
    let lower = path.to_string_lossy().to_lowercase();
    if spec.exclude_dirs.iter().any(|d| {
        let dl = d.to_string_lossy().to_lowercase();
        let dl = dl.trim_end_matches('\\');
        lower == dl || lower.starts_with(&format!("{}\\", dl))
    }) {
        return true;
    }
    if browser && spec.skip_browser_cache {
        if let Some(name) = path.file_name() {
            let n = name.to_string_lossy();
            return items::BROWSER_CACHE_DIRS.iter().any(|c| c.eq_ignore_ascii_case(&n));
        }
    }
    false
}

fn is_excluded_file(name: &str, spec: &JobSpec) -> bool {
    spec.exclude_files.iter().any(|p| items::wildcard_match(p, name))
}

/// List the files of a folder (no links or junctions, so profile loops are avoided).
fn walk(dir: &Path, rel: &Path, spec: &JobSpec, browser: bool, patterns: &Option<Vec<String>>, out: &mut Vec<(PathBuf, PathBuf, u64)>, cancel: &AtomicBool) {
    if cancel.load(Ordering::Relaxed) || is_excluded_dir(dir, spec, browser) {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = e.file_name();
        let name_s = name.to_string_lossy();
        if ft.is_dir() {
            walk(&e.path(), &rel.join(&name), spec, browser, patterns, out, cancel);
        } else if ft.is_file() {
            if is_excluded_file(&name_s, spec) {
                continue;
            }
            if let Some(pats) = patterns {
                if !pats.iter().any(|p| items::wildcard_match(p, &name_s)) {
                    continue;
                }
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((e.path(), rel.join(&name), size));
        }
    }
}

fn run(mut spec: JobSpec, ctx: &mut Ctx) {
    let started = chrono::Local::now();
    // Never copy the backup folder into itself (a backup kept inside a profile, or a drive search).
    // Skipped when a source is inside the backup folder (say, backing up to D:\ with D:\Photos as an extra).
    if let Some(root) = spec.backup_root.clone() {
        let r = format!("{}\\", root.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase());
        let source_inside = spec.tasks.iter().any(|t| match &t.source {
            Source::Dir { path, .. } | Source::File(path) => {
                let p = format!("{}\\", path.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase());
                p.starts_with(&r)
            }
            _ => false,
        });
        if !source_inside {
            spec.exclude_dirs.push(root);
        }
    }
    let mut staging_dirs: Vec<PathBuf> = Vec::new();
    let starting = match spec.mode {
        Mode::Backup => "Starting backup",
        Mode::Restore => "Starting restoration",
        Mode::Transfer => "Starting transfer",
    };
    ctx.log(Level::Title, format!("{} - {} on {}", starting, started.format("%Y/%m/%d %H:%M"), system::computer_name()));

    // 1. Listing files to copy.
    ctx.log(Level::Info, "Listing files to copy");
    let mut jobs: Vec<FileJob> = Vec::new();
    let mut reports: Vec<(usize, Report, PathBuf)> = Vec::new();
    let mut purge_roots: Vec<(PathBuf, usize)> = Vec::new();
    let mut dir_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (ti, task) in spec.tasks.iter().enumerate() {
        if ctx.cancelled() {
            break;
        }
        {
            let mut p = ctx.p.lock().unwrap();
            p.current = task.label.clone();
        }
        (ctx.repaint)();
        match &task.source {
            Source::Dir { path, patterns, browser } => {
                if !path.is_dir() {
                    ctx.log(Level::Warning, format!("{}: Not found \"{}\"", task.label, path.display()));
                    continue;
                }
                let mut files = Vec::new();
                walk(path, Path::new(""), &spec, *browser, patterns, &mut files, &ctx.cancel);
                for (src, rel, size) in files {
                    jobs.push(FileJob { src, dst: task.target.join(&rel), size, label_idx: ti });
                }
                purge_roots.push((task.target.clone(), ti));
                dir_pairs.push((path.clone(), task.target.clone()));
            }
            Source::File(path) => match fs::metadata(path) {
                Ok(m) if m.is_file() => jobs.push(FileJob { src: path.clone(), dst: task.target.clone(), size: m.len(), label_idx: ti }),
                _ => ctx.log(Level::Warning, format!("{}: Not found \"{}\"", task.label, path.display())),
            },
            Source::Report(r) => reports.push((ti, *r, task.target.clone())),
            Source::Generated(g) => {
                ctx.log(Level::Info, format!("{}: gathering from this machine", task.label));
                match system::gather(*g) {
                    Ok(staging) => {
                        let mut files = Vec::new();
                        walk(&staging, Path::new(""), &spec, false, &None, &mut files, &ctx.cancel);
                        if files.is_empty() {
                            ctx.log(Level::Warning, format!("{}: nothing to save", task.label));
                        }
                        for (src, rel, size) in files {
                            jobs.push(FileJob { src, dst: task.target.join(&rel), size, label_idx: ti });
                        }
                        dir_pairs.push((staging.clone(), task.target.clone()));
                        staging_dirs.push(staging);
                    }
                    Err(e) => ctx.log(Level::Error, format!("{}: {}", task.label, e)),
                }
            }
        }
    }
    let total_bytes: u64 = jobs.iter().map(|j| j.size).sum();
    {
        let mut p = ctx.p.lock().unwrap();
        p.total_files = jobs.len() as u64;
        p.total_bytes = total_bytes;
        p.phase = Phase::Copying;
    }
    ctx.log(Level::Info, format!("Total files to copy: {} ({})", jobs.len(), system::human_size(total_bytes)));

    // 2. Free space check ("Get total size before copy").
    if spec.check_size && !ctx.cancelled() {
        if let Some(first) = jobs.first() {
            if let Some(free) = system::free_space(&first.dst) {
                ctx.log(Level::Info, format!("Free: {}", system::human_size(free)));
                if free < total_bytes {
                    ctx.log(Level::Error, format!("Not enough free space on target drive ({} needed, {} free)", system::human_size(total_bytes), system::human_size(free)));
                    if let Answer::Cancel = ctx.ask(Prompt::DriveLost {
                        message: "Not enough free space on target drive. Continue anyway?".into(),
                    }) {
                        ctx.cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    // 3. Purge old files on the destination (backup only).
    if spec.purge && spec.mode == Mode::Backup && !ctx.cancelled() {
        let wanted: HashSet<String> = jobs.iter().map(|j| j.dst.to_string_lossy().to_lowercase()).collect();
        for (root, ti) in &purge_roots {
            let mut existing = Vec::new();
            let no_excl = JobSpec { exclude_dirs: vec![], exclude_files: vec![], ..spec.clone() };
            walk(root, Path::new(""), &no_excl, false, &None, &mut existing, &ctx.cancel);
            for (path, _, _) in existing {
                if !wanted.contains(&path.to_string_lossy().to_lowercase()) {
                    match fs::remove_file(&path) {
                        Ok(_) => ctx.log(Level::Info, format!("{}: Deleting file \"{}\"", spec.tasks[*ti].label, path.display())),
                        Err(e) => ctx.log(Level::Warning, format!("Could not remove existing file \"{}\" ({})", path.display(), e)),
                    }
                }
            }
        }
    }

    // 4. Copy.
    let mut policy = spec.on_exists;
    let mut last_label = usize::MAX;
    for job in &jobs {
        if ctx.cancelled() {
            break;
        }
        if job.label_idx != last_label {
            last_label = job.label_idx;
            ctx.log(Level::Title, spec.tasks[job.label_idx].label.clone());
        }
        {
            let mut p = ctx.p.lock().unwrap();
            p.current = format!("{}  to  {}", job.src.display(), job.dst.display());
        }
        (ctx.repaint)();
        copy_one(&spec, ctx, job, &mut policy);
    }

    // 5. Reports.
    for (ti, r, target) in &reports {
        if ctx.cancelled() {
            break;
        }
        let label = &spec.tasks[*ti].label;
        let result = match r {
            Report::InstalledSoftware => {
                ctx.log(Level::Info, "Exporting installed software list");
                system::installed_software_csv().map(|csv| {
                    report_html("Installed software", &["Name", "Version", "Publisher", "Installed on"], &csv, Some(3))
                })
            }
            Report::Printers => {
                ctx.log(Level::Info, "Exporting printers list");
                system::printers_csv().map(|csv| report_html("Printers", &["Name", "Driver", "Port", "Network", "Shared"], &csv, None))
            }
        };
        match result {
            Ok(text) => {
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                match fs::write(target, text) {
                    Ok(_) => ctx.log(Level::Ok, format!("{}: Done \"{}\"", label, target.display())),
                    Err(e) => ctx.log(Level::Error, format!("{}: Unable to create \"{}\" ({})", label, target.display(), e)),
                }
            }
            Err(e) => ctx.log(Level::Error, format!("{}: Failed! {}", label, e)),
        }
    }

    // 6. Folder dates.
    if spec.keep_folder_dates && !ctx.cancelled() {
        ctx.log(Level::Info, "Processing folders dates");
        for (src, dst) in &dir_pairs {
            copy_folder_dates(src, dst);
        }
    }

    // 7. Wallpaper (restore/transfer to the signed-in user).
    if let Some(w) = &spec.set_wallpaper {
        if !ctx.cancelled() && w.is_file() {
            match system::set_wallpaper(w) {
                Ok(()) => ctx.log(Level::Ok, format!("Desktop wallpaper set to \"{}\"", w.display())),
                Err(e) => ctx.log(Level::Warning, format!("Could not set the desktop wallpaper ({})", e)),
            }
        }
    }

    // 8. Put back restored Wi-Fi networks and desktop icon layout.
    if !ctx.cancelled() {
        for (g, dir) in &spec.apply_after {
            if !dir.is_dir() {
                continue;
            }
            // Browsers don't let other programs add passwords: the files are handed to the
            // person to import (SafeHarbor shows how once the job is done).
            if *g == Gen::BrowserPasswords {
                let has_csv = fs::read_dir(dir)
                    .map(|rd| rd.flatten().any(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("csv")).unwrap_or(false)))
                    .unwrap_or(false);
                if has_csv {
                    ctx.log(Level::Info, format!("Browser passwords are ready to import from \"{}\"", dir.display()));
                    ctx.p.lock().unwrap().passwords_dir = Some(dir.clone());
                }
                continue;
            }
            match system::apply_restored(*g, dir) {
                Ok(msg) => ctx.log(Level::Ok, msg),
                Err(e) => ctx.log(Level::Warning, e),
            }
        }
    }

    // Gathered passwords, keys and Wi-Fi files are only in the backup now: remove the temporary copies,
    // unless some of them failed to copy (so "Retry failed" can still find them).
    // This also clears what an earlier job kept for a retry.
    {
        let failed: Vec<PathBuf> = ctx.p.lock().unwrap().failed.iter().map(|f| f.1.clone()).collect();
        let mut dirs = staging_dirs.clone();
        if let Ok(rd) = fs::read_dir(system::staging_root()) {
            dirs.extend(rd.flatten().map(|e| e.path()));
        }
        for dir in &dirs {
            if !failed.iter().any(|f| f.starts_with(dir)) {
                let _ = fs::remove_dir_all(dir);
            }
        }
    }

    // 9. Index and log.
    let cancelled = ctx.cancelled();
    {
        ctx.p.lock().unwrap().phase = Phase::Finishing;
    }
    if let (Some(root), Some(index)) = (&spec.backup_root, &spec.index) {
        let _ = fs::create_dir_all(root);
        if let Ok(text) = serde_json::to_string_pretty(index) {
            if let Err(e) = fs::write(root.join(INDEX_FILE), text) {
                ctx.log(Level::Error, format!("Unable to create \"{}\" ({})", root.join(INDEX_FILE).display(), e));
            }
        }
    }
    let (warnings, errors) = {
        let p = ctx.p.lock().unwrap();
        (p.warnings, p.errors)
    };
    if cancelled {
        ctx.log(Level::Warning, "Process cancelled by user");
    } else {
        let finished = match spec.mode {
            Mode::Backup => "Backup job is finished!",
            Mode::Restore => "Restoration job is finished!",
            Mode::Transfer => "Transfer job is finished!",
        };
        ctx.log(Level::Title, finished);
        let (copied, failed) = {
            let p = ctx.p.lock().unwrap();
            (p.copied_files, p.failed_files)
        };
        if failed == 0 && copied > 0 {
            ctx.log(Level::Ok, format!("All {} copied files were checked and match the originals", copied));
        } else if failed > 0 {
            ctx.log(Level::Error, format!("{} file(s) could not be copied. Use \"Retry failed files\" to try them again.", failed));
        }
        if errors > 0 {
            ctx.log(Level::Error, format!("There are errors ({})", errors));
        } else if warnings > 0 {
            ctx.log(Level::Warning, format!("There are warnings ({})", warnings));
        }
    }
    let log_path = save_html_log(&spec, &ctx.html, started);
    {
        let mut p = ctx.p.lock().unwrap();
        p.log_file = log_path;
        p.phase = if cancelled { Phase::Cancelled } else { Phase::Done };
        p.current.clear();
    }
    (ctx.repaint)();
    if !cancelled {
        match spec.after {
            AfterJob::Nothing => {}
            AfterJob::Sound => system::play_sound(),
            AfterJob::Shutdown => system::shutdown(),
            AfterJob::Quit => ctx.p.lock().unwrap().quit_requested = true,
        }
    }
    (ctx.repaint)();
}

fn describe(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(m) => {
            let when = m.modified().ok().map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y/%m/%d %H:%M").to_string()).unwrap_or_default();
            format!("{} - {}", system::human_size(m.len()), when)
        }
        Err(_) => String::new(),
    }
}

/// "name (1).ext", "name (2).ext", ... the first name that is free.
pub fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    for n in 1.. {
        let candidate = parent.join(format!("{} ({}){}", stem, n, ext));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

fn copy_one(spec: &JobSpec, ctx: &mut Ctx, job: &FileJob, policy: &mut OnExists) {
    let label = spec.tasks[job.label_idx].label.clone();
    // Copying a file onto itself would empty it (and "moving" it would delete it).
    if job.dst.exists() && same_file(&job.src, &job.dst) {
        ctx.log(Level::Warning, format!("{}: Source and target are the same file, skipping \"{}\"", label, job.src.display()));
        skip(ctx, job, &label);
        return;
    }
    // Programs (Office, browsers...) delete their own temporary files while a backup runs; a file
    // that's gone since the list was made isn't a failure.
    if source_gone(&job.src) {
        vanished(ctx, job, &label);
        return;
    }
    let mut dst = job.dst.clone();
    if dst.exists() {
        let mut choice = *policy;
        if choice == OnExists::Ask {
            let answer = ctx.ask(Prompt::Exists {
                target: dst.display().to_string(),
                source_info: describe(&job.src),
                target_info: describe(&dst),
            });
            match answer {
                Answer::Exists { choice: c, apply_to_all } => {
                    choice = c;
                    if apply_to_all {
                        *policy = c;
                    }
                }
                _ => {
                    ctx.cancel.store(true, Ordering::Relaxed);
                    return;
                }
            }
        }
        match choice {
            OnExists::Skip => {
                skip(ctx, job, &label);
                return;
            }
            OnExists::KeepNewest => {
                let s = fs::metadata(&job.src).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                let d = fs::metadata(&dst).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                if s <= d {
                    skip(ctx, job, &label);
                    return;
                }
                ctx.log(Level::Info, format!("{}: Overwriting file \"{}\"", label, dst.display()));
            }
            OnExists::KeepBoth => {
                let renamed = free_name(&dst);
                match fs::rename(&dst, &renamed) {
                    Ok(_) => ctx.log(Level::Info, format!("{}: \"{}\" Renamed as \"{}\"", label, dst.display(), renamed.display())),
                    Err(e) => {
                        // The existing file can't be renamed (in use?): keep it and save the new one beside it instead.
                        ctx.log(Level::Warning, format!("{}: Could not rename \"{}\" ({}), saving the new copy as \"{}\"", label, dst.display(), e, renamed.display()));
                        dst = renamed;
                    }
                }
            }
            OnExists::Overwrite | OnExists::Ask => {
                ctx.log(Level::Info, format!("{}: Overwriting file \"{}\"", label, dst.display()));
            }
        }
        // Read-only targets can't be overwritten: clear the flag first.
        if let Ok(m) = fs::metadata(&dst) {
            let mut perm = m.permissions();
            if perm.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perm.set_readonly(false);
                let _ = fs::set_permissions(&dst, perm);
            }
        }
    }
    if let Some(parent) = dst.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            ctx.log(Level::Error, format!("{}: Unable to create \"{}\" ({})", label, parent.display(), e));
        }
    }

    let moving = spec.remove_source && spec.mode != Mode::Backup;
    // Same drive and moving: a rename is enough.
    if moving && same_drive(&job.src, &dst) {
        let _ = fs::remove_file(&dst);
        if fs::rename(&job.src, &dst).is_ok() {
            done(ctx, job.size);
            return;
        }
    }

    let mut ok = try_copy(ctx, &job.src, &dst, job.size);
    let mut attempt = 0;
    while !ok && attempt < RETRIES && !ctx.cancelled() {
        attempt += 1;
        if !job.src.exists() {
            break;
        }
        ctx.log(Level::Warning, format!("Copy error on file \"{}\". Trying again ...", job.src.display()));
        ok = try_copy(ctx, &job.src, &dst, job.size);
    }
    if ctx.cancelled() && !ok {
        let _ = fs::remove_file(&dst);
        return;
    }
    // Verify: the copy must be the same size as the original, or it gets one more try.
    if ok && !sizes_match(&job.src, &dst, job.size) {
        ctx.log(Level::Warning, format!("The copy of \"{}\" doesn't match the original. Copying it again ...", job.src.display()));
        ok = try_copy(ctx, &job.src, &dst, job.size) && sizes_match(&job.src, &dst, job.size);
        if !ok {
            ctx.log(Level::Error, format!("The copy of \"{}\" still doesn't match the original", job.src.display()));
        }
    }
    if ok {
        done(ctx, job.size);
        if moving {
            if fs::remove_file(&job.src).is_ok() {
                ctx.log(Level::Info, format!("Deleting file \"{}\"", job.src.display()));
            } else {
                ctx.log(Level::Warning, format!("Could not remove existing file \"{}\"", job.src.display()));
            }
        }
        return;
    }
    // Failed (unless the file was deleted in the meantime).
    if source_gone(&job.src) {
        vanished(ctx, job, &label);
        return;
    }
    let why = ctx.last_error.take().map(|e| format!(" ({})", e)).unwrap_or_default();
    ctx.log(Level::Error, format!("Copy failed{}. Skipping to next file \"{}\"", why, job.src.display()));
    {
        let mut p = ctx.p.lock().unwrap();
        p.failed_files += 1;
        p.failed_bytes += job.size;
        p.done_bytes = p.finished_bytes();
        p.failed.push((label.clone(), job.src.clone(), dst.clone()));
    }
    // Is the target still there?
    if let Some(root) = drive_root(&dst) {
        if !root.exists() {
            let msg = if root.to_string_lossy().starts_with("\\\\") {
                "Unable to reach the network folder. It may be disconnected."
            } else {
                "Unable to reach the target drive. It may be disconnected."
            };
            ctx.log(Level::Error, msg);
            if let Answer::Cancel = ctx.ask(Prompt::DriveLost { message: msg.to_string() }) {
                ctx.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// The file no longer exists (as opposed to existing but being unreadable).
fn source_gone(src: &Path) -> bool {
    matches!(fs::metadata(src), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// A file that was deleted after the list was made: noted in the log, counted as finished.
fn vanished(ctx: &mut Ctx, job: &FileJob, label: &str) {
    ctx.log(Level::Info, format!("{}: Skipped \"{}\" (deleted while the copy was running)", label, job.src.display()));
    let mut p = ctx.p.lock().unwrap();
    p.copied_files += 1;
    p.skipped_bytes += job.size;
    p.done_bytes = p.finished_bytes();
}

fn skip(ctx: &mut Ctx, job: &FileJob, label: &str) {
    ctx.log(Level::Info, format!("{}: Skipping file \"{}\"", label, job.dst.display()));
    let mut p = ctx.p.lock().unwrap();
    p.copied_files += 1;
    p.skipped_bytes += job.size;
    p.done_bytes = p.finished_bytes();
}

/// A job that copies only the files that failed last time (overwriting any partial copies).
pub fn retry_spec(previous: &JobSpec, failed: &[(String, PathBuf, PathBuf)]) -> JobSpec {
    JobSpec {
        tasks: failed.iter().map(|(label, src, dst)| Task { label: label.clone(), source: Source::File(src.clone()), target: dst.clone() }).collect(),
        exclude_files: vec![],
        exclude_dirs: vec![],
        on_exists: OnExists::Overwrite,
        purge: false,
        check_size: false,
        after: AfterJob::Nothing,
        backup_root: None,
        index: None,
        set_wallpaper: None,
        apply_after: vec![],
        ..previous.clone()
    }
}

/// The copy is the same size as the original (the original's size when it was listed, if it's gone).
fn sizes_match(src: &Path, dst: &Path, listed: u64) -> bool {
    let src_len = fs::metadata(src).map(|m| m.len()).unwrap_or(listed);
    fs::metadata(dst).map(|m| m.len() == src_len).unwrap_or(false)
}

fn done(ctx: &mut Ctx, size: u64) {
    let mut p = ctx.p.lock().unwrap();
    p.copied_files += 1;
    p.copied_bytes += size;
    p.done_bytes = p.finished_bytes();
}

fn drive_root(path: &Path) -> Option<PathBuf> {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("\\\\") {
        let parts: Vec<&str> = rest.split('\\').collect();
        if parts.len() >= 2 {
            return Some(PathBuf::from(format!("\\\\{}\\{}\\", parts[0], parts[1])));
        }
        return None;
    }
    let mut c = path.components();
    c.next().map(|p| PathBuf::from(format!("{}\\", p.as_os_str().to_string_lossy())))
}

/// The two paths name the same file (compared without letter case, as Windows does).
fn same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(x), Ok(y)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return x == y;
    }
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn same_drive(a: &Path, b: &Path) -> bool {
    match (drive_root(a), drive_root(b)) {
        (Some(x), Some(y)) => x.to_string_lossy().eq_ignore_ascii_case(&y.to_string_lossy()),
        _ => false,
    }
}

/// One copy attempt. Returns true when the target exists afterwards.
fn try_copy(ctx: &mut Ctx, src: &Path, dst: &Path, size: u64) -> bool {
    if size <= PROGRESS_COPY_THRESHOLD {
        return match fs::copy(src, dst) {
            Ok(_) => dst.exists(),
            Err(e) => {
                ctx.last_error = Some(e.to_string());
                false
            }
        };
    }
    let result = (|| -> std::io::Result<bool> {
        let mut input = fs::File::open(src)?;
        let meta = input.metadata()?;
        let mut output = fs::File::create(dst)?;
        let mut buf = vec![0u8; CHUNK];
        let mut written: u64 = 0;
        loop {
            if ctx.cancelled() {
                return Ok(false);
            }
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
            written += n as u64;
            {
                let mut p = ctx.p.lock().unwrap();
                p.done_bytes = p.finished_bytes() + written;
            }
            (ctx.repaint)();
        }
        output.flush()?;
        drop(output);
        if let Ok(m) = meta.modified() {
            let _ = filetime::set_file_mtime(dst, filetime::FileTime::from_system_time(m));
        }
        if meta.permissions().readonly() {
            let mut perm = fs::metadata(dst)?.permissions();
            perm.set_readonly(true);
            let _ = fs::set_permissions(dst, perm);
        }
        Ok(true)
    })();
    match result {
        Ok(true) => dst.exists(),
        Ok(false) => {
            let _ = fs::remove_file(dst);
            false
        }
        Err(e) => {
            ctx.last_error = Some(e.to_string());
            let _ = fs::remove_file(dst);
            false
        }
    }
}

fn copy_folder_dates(src: &Path, dst: &Path) {
    let Ok(rd) = fs::read_dir(src) else { return };
    for e in rd.flatten() {
        if e.file_type().map(|t| t.is_dir() && !t.is_symlink()).unwrap_or(false) {
            copy_folder_dates(&e.path(), &dst.join(e.file_name()));
        }
    }
    if let (Ok(m), true) = (fs::metadata(src), dst.is_dir()) {
        if let Ok(t) = m.modified() {
            let _ = filetime::set_file_mtime(dst, filetime::FileTime::from_system_time(t));
        }
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Read CSV text as PowerShell's ConvertTo-Csv writes it (quoted fields, "" for a quote).
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                if row.iter().any(|f| !f.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            _ => field.push(c),
        }
    }
    row.push(field);
    if row.iter().any(|f| !f.is_empty()) {
        rows.push(row);
    }
    rows
}

/// A report (installed software, printers) as a web page: a styled table with a search box.
/// The first CSV row (PowerShell's column names) is replaced by `headers`. `date_col` holds
/// dates written as yyyymmdd, shown as yyyy-mm-dd.
fn report_html(title: &str, headers: &[&str], csv: &str, date_col: Option<usize>) -> String {
    let mut rows = parse_csv(csv);
    if !rows.is_empty() {
        rows.remove(0);
    }
    let computer = html_escape(&system::computer_name());
    let date = chrono::Local::now().format("%Y-%m-%d %H:%M");
    let mut h = String::new();
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    h.push_str(&format!("<title>{} - {}</title>", html_escape(title), computer));
    h.push_str(
        "<style>\
         body{font-family:'Segoe UI',Arial,sans-serif;background:#1C6E8C;color:#15303D;margin:0}\
         header{background:linear-gradient(#0E3A5C,#1C6E8C);color:#fff;padding:18px 24px 14px}\
         h1{margin:0;font-weight:600;font-size:26px}\
         .meta{opacity:.85;margin-top:4px;font-size:14px}\
         main{padding:0 24px 24px}\
         .card{background:#F5F9FB;border-radius:10px;padding:14px;box-shadow:0 2px 10px rgba(0,0,0,.15)}\
         input{width:100%;box-sizing:border-box;padding:9px 12px;font-size:15px;border:1px solid #B5C7CF;border-radius:6px;margin-bottom:12px}\
         table{border-collapse:collapse;width:100%;font-size:14px;background:#fff;border-radius:6px;overflow:hidden}\
         th{background:#179E8E;color:#fff;text-align:left;padding:8px 10px;font-weight:600;position:sticky;top:0}\
         td{padding:7px 10px;border-bottom:1px solid #E3ECF0;vertical-align:top}\
         tr:nth-child(even) td{background:#F3F8FA}\
         tr:hover td{background:#E2F3F1}\
         .count{color:#5B707A;font-size:13px;margin:10px 2px 0}\
         @media print{body{background:#fff}header{background:#fff;color:#000}input{display:none}.card{box-shadow:none}}\
         </style></head><body>",
    );
    h.push_str(&format!(
        "<header><h1>{}</h1><div class=\"meta\">{} &middot; {} &middot; saved by SafeHarbor</div></header><main><div class=\"card\">",
        html_escape(title),
        computer,
        date
    ));
    h.push_str("<input id=\"q\" type=\"search\" placeholder=\"Search...\" oninput=\"f()\"><table><thead><tr>");
    for c in headers {
        h.push_str(&format!("<th>{}</th>", html_escape(c)));
    }
    h.push_str("</tr></thead><tbody id=\"b\">");
    for row in &rows {
        h.push_str("<tr>");
        for i in 0..headers.len() {
            let mut v = row.get(i).cloned().unwrap_or_default();
            if Some(i) == date_col && v.len() == 8 && v.chars().all(|c| c.is_ascii_digit()) {
                v = format!("{}-{}-{}", &v[0..4], &v[4..6], &v[6..8]);
            }
            h.push_str(&format!("<td>{}</td>", html_escape(&v)));
        }
        h.push_str("</tr>");
    }
    h.push_str(&format!("</tbody></table><div class=\"count\" id=\"n\">{} items</div></div></main>", rows.len()));
    // The same list as data, for other tools (like the CG Toolbox) to read without parsing the table:
    // <script type="application/json" id="safeharbor-data">{"report":..., "computer":..., "columns":[...], "rows":[[...]]}</script>
    let data = serde_json::json!({
        "report": title,
        "computer": system::computer_name(),
        "date": date.to_string(),
        "columns": headers,
        "rows": rows.iter().map(|r| (0..headers.len()).map(|i| r.get(i).cloned().unwrap_or_default()).collect::<Vec<_>>()).collect::<Vec<_>>(),
    });
    // "</" can't appear inside a script block, so it's written as "<\/" (still valid JSON).
    let json = data.to_string().replace("</", "<\\/");
    h.push_str(&format!("<script type=\"application/json\" id=\"safeharbor-data\">{}</script>", json));
    h.push_str(
        "<script>function f(){var q=document.getElementById('q').value.toLowerCase(),n=0;\
         document.querySelectorAll('#b tr').forEach(function(r){var s=r.textContent.toLowerCase().indexOf(q)>=0;r.style.display=s?'':'none';if(s)n++;});\
         document.getElementById('n').textContent=n+' items';}</script></body></html>",
    );
    h
}

/// Save the log as a web page: `Backup_Log_-_yyyy-mm-dd_-_hh-nn-ss.htm`.
fn save_html_log(spec: &JobSpec, lines: &[LogLine], started: chrono::DateTime<chrono::Local>) -> Option<PathBuf> {
    let name = format!("{}_Log_-_{}_-_{}.htm", spec.mode.log_prefix(), started.format("%Y-%m-%d"), started.format("%H-%M-%S"));
    let mut body = String::new();
    body.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>");
    body.push_str(&format!("{} log</title>", spec.mode.log_prefix()));
    body.push_str("<style>body{font-family:Segoe UI,Arial,sans-serif;background:#1C6E8C;color:#1B2B34;margin:0}h1{background:linear-gradient(#0E3A5C,#1C6E8C);color:#fff;margin:0;padding:12px 16px;font-weight:400}table{border-collapse:collapse;width:100%;background:#fff}td{padding:3px 8px;border-bottom:1px solid #C9D3D8;font-size:14px;vertical-align:top}.Title td{background:#93C3D4;font-weight:600}.Warning td{color:#B57A12}.Error td{color:#C03A3A;font-weight:600}.Ok td{color:#128679}</style></head><body>");
    body.push_str(&format!("<h1>{} log - {} - {}</h1><table>", spec.mode.log_prefix(), html_escape(&system::computer_name()), started.format("%Y/%m/%d %H:%M")));
    for l in lines {
        body.push_str(&format!("<tr class=\"{:?}\"><td>{}</td><td>{}</td></tr>", l.level, l.time, html_escape(&l.text)));
    }
    body.push_str("</table></body></html>");

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(root) = &spec.backup_root {
        dirs.push(root.clone());
    }
    if let Some(d) = app_data_dir() {
        dirs.push(d.join("logs"));
    }
    let mut first = None;
    for d in dirs {
        if fs::create_dir_all(&d).is_ok() && fs::write(d.join(&name), &body).is_ok() && first.is_none() {
            first = Some(d.join(&name));
        }
    }
    first
}

pub fn app_data_dir() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("HOME"))?);
    let dir = base.join("SafeHarbor");
    // Carry over settings and logs from before the rename.
    let old = base.join("OpenAutoBackup");
    if !dir.exists() && old.is_dir() {
        let _ = fs::rename(&old, &dir);
    }
    Some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backup_copies_and_skips() {
        let base = std::env::temp_dir().join(format!("oab_test_{}", std::process::id()));
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), "hello").unwrap();
        fs::write(src.join("sub").join("big.bin"), vec![7u8; 5000]).unwrap();
        fs::write(src.join("skip.tmp"), "x").unwrap();
        let spec = JobSpec {
            mode: Mode::Backup,
            tasks: vec![Task { label: "t".into(), source: Source::Dir { path: src.clone(), patterns: None, browser: false }, target: dst.clone() }],
            exclude_files: vec!["*.tmp".into()],
            exclude_dirs: vec![],
            skip_browser_cache: false,
            on_exists: OnExists::KeepBoth,
            purge: false,
            keep_folder_dates: true,
            check_size: false,
            remove_source: false,
            after: AfterJob::Nothing,
            backup_root: None,
            index: None,
            set_wallpaper: None,
            apply_after: vec![],
        };
        for _ in 0..2 {
            let h = start(spec.clone(), || {});
            loop {
                let ph = h.progress.lock().unwrap().phase;
                if matches!(ph, Phase::Done | Phase::Cancelled) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert_eq!(fs::read_to_string(dst.join("a.txt")).unwrap(), "hello");
        assert!(dst.join("a (1).txt").exists());
        assert_eq!(fs::metadata(dst.join("sub").join("big.bin")).unwrap().len(), 5000);
        assert!(!dst.join("skip.tmp").exists());
        let _ = fs::remove_dir_all(&base);
    }

    fn run_to_end(spec: JobSpec) -> Progress {
        let h = start(spec, || {});
        loop {
            let p = h.progress.lock().unwrap().clone();
            if matches!(p.phase, Phase::Done | Phase::Cancelled) {
                return p;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn spec_for(mode: Mode, src: &Path, dst: &Path) -> JobSpec {
        JobSpec {
            mode,
            tasks: vec![Task { label: "t".into(), source: Source::Dir { path: src.to_path_buf(), patterns: None, browser: false }, target: dst.to_path_buf() }],
            exclude_files: vec![],
            exclude_dirs: vec![],
            skip_browser_cache: false,
            on_exists: OnExists::Overwrite,
            purge: false,
            keep_folder_dates: false,
            check_size: false,
            remove_source: false,
            after: AfterJob::Nothing,
            backup_root: None,
            index: None,
            set_wallpaper: None,
            apply_after: vec![],
        }
    }

    /// Copying a folder onto itself (or "moving" it there) must leave the files intact.
    #[test]
    fn same_source_and_target_is_left_alone() {
        let base = std::env::temp_dir().join(format!("sh_same_{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("keep.bin"), vec![9u8; 5000]).unwrap();
        let mut spec = spec_for(Mode::Transfer, &base, &base);
        spec.remove_source = true;
        let p = run_to_end(spec);
        assert_eq!(fs::metadata(base.join("keep.bin")).unwrap().len(), 5000);
        assert_eq!(p.failed_files, 0);
        let _ = fs::remove_dir_all(&base);
    }

    /// A backup kept inside the folder being backed up is not copied into itself.
    #[test]
    fn backup_folder_is_not_copied_into_itself() {
        let base = std::env::temp_dir().join(format!("sh_nest_{}", std::process::id()));
        let backup = base.join("Backups");
        fs::create_dir_all(backup.join("old")).unwrap();
        fs::write(backup.join("old").join("x.txt"), "old backup").unwrap();
        fs::write(base.join("doc.txt"), "doc").unwrap();
        let mut spec = spec_for(Mode::Backup, &base, &backup.join("new"));
        spec.backup_root = Some(backup.clone());
        let p = run_to_end(spec);
        assert!(backup.join("new").join("doc.txt").exists());
        assert!(!backup.join("new").join("Backups").exists());
        assert_eq!(p.total_files, 1);
        let _ = fs::remove_dir_all(&base);
    }

    /// A source inside the backup folder is still copied (backup to D:\ with an extra folder on D:).
    #[test]
    fn source_inside_backup_folder_still_copied() {
        let base = std::env::temp_dir().join(format!("sh_inside_{}", std::process::id()));
        let photos = base.join("Photos");
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join("p.jpg"), "jpg").unwrap();
        let mut spec = spec_for(Mode::Backup, &photos, &base.join("out"));
        spec.backup_root = Some(base.clone());
        let p = run_to_end(spec);
        assert!(base.join("out").join("p.jpg").exists());
        assert_eq!(p.total_files, 1);
        let _ = fs::remove_dir_all(&base);
    }

    /// Files deleted after the list was made are skipped, not counted as failures.
    #[test]
    fn deleted_while_copying_is_not_a_failure() {
        let base = std::env::temp_dir().join(format!("sh_gone_{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        drop(tx);
        let mut ctx = Ctx {
            p: Arc::new(Mutex::new(Progress::default())),
            cancel: Arc::new(AtomicBool::new(false)),
            answers: rx,
            repaint: Box::new(|| {}),
            html: Vec::new(),
            last_error: None,
        };
        let spec = spec_for(Mode::Backup, &base, &base.join("out"));
        let job = FileJob { src: base.join("gone.tmp"), dst: base.join("out").join("gone.tmp"), size: 5000, label_idx: 0 };
        let mut policy = OnExists::Overwrite;
        copy_one(&spec, &mut ctx, &job, &mut policy);
        let p = ctx.p.lock().unwrap().clone();
        assert_eq!(p.failed_files, 0);
        assert!(p.failed.is_empty());
        assert_eq!(p.skipped_bytes, 5000);
        assert_eq!(p.errors, 0);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn csv_reports_become_tables() {
        let csv = "\"DisplayName\",\"DisplayVersion\",\"Publisher\",\"InstallDate\"\r\n\"7-Zip 23.01 (x64)\",\"23.01\",\"Igor Pavlov\",\"20240105\"\r\n\"Say \"\"hi\"\", <b>\",\"1,2\",\"\",\"\"\r\n";
        let rows = parse_csv(csv);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2][0], "Say \"hi\", <b>");
        assert_eq!(rows[2][1], "1,2");
        let html = report_html("Installed software", &["Name", "Version", "Publisher", "Installed on"], csv, Some(3));
        assert!(html.contains("<td>7-Zip 23.01 (x64)</td>"));
        assert!(html.contains("<td>2024-01-05</td>"));
        assert!(html.contains("Say &quot;hi&quot;, &lt;b&gt;"));
        assert!(html.contains("2 items"));
        assert!(!html.contains("<td>DisplayName</td>"));
        // The embedded data block reads back as JSON.
        let start = html.find("id=\"safeharbor-data\">").unwrap() + "id=\"safeharbor-data\">".len();
        let end = start + html[start..].find("</script>").unwrap();
        let v: serde_json::Value = serde_json::from_str(&html[start..end]).unwrap();
        assert_eq!(v["rows"][0][0], "7-Zip 23.01 (x64)");
        assert_eq!(v["rows"][1][0], "Say \"hi\", <b>");
        assert_eq!(v["columns"][0], "Name");
    }

    /// Skipped files count as finished, so the progress bar reaches the end and never goes back.
    #[test]
    fn skipped_files_complete_the_progress() {
        let base = std::env::temp_dir().join(format!("sh_skip_{}", std::process::id()));
        let (src, dst) = (base.join("s"), base.join("d"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("a.bin"), vec![1u8; 4000]).unwrap();
        fs::write(dst.join("a.bin"), vec![2u8; 10]).unwrap();
        fs::write(src.join("b.bin"), vec![3u8; 6000]).unwrap();
        let mut spec = spec_for(Mode::Backup, &src, &dst);
        spec.on_exists = OnExists::Skip;
        let p = run_to_end(spec);
        assert_eq!(p.done_bytes, p.total_bytes);
        assert_eq!(p.skipped_bytes, 4000);
        assert!((p.fraction() - 1.0).abs() < f32::EPSILON);
        assert_eq!(fs::metadata(dst.join("a.bin")).unwrap().len(), 10);
        let _ = fs::remove_dir_all(&base);
    }
}
