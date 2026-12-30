//! The copy engine: lists the files, copies them on a background thread and reports progress.
//!
//! Copy rules: copy each file, check that the target exists, and on failure log a warning and try
//! exactly once more; then log "Copy failed. Skipping to next file", count a failure and check that
//! the target drive is still reachable (asking Continue / Cancel if it is not).

#![allow(deprecated)] // filetime::set_file_mtime also works on folders, which std::fs::set_times does not on Windows

use crate::cloud;
use crate::exports::{self, Export};
use crate::items::{self, Gen, Report};
use crate::lively::{self, Moved};
use crate::programs::{self, InUse};
use crate::old_windows::OldWindows;
use crate::pc::PcInfo;
use crate::system;
use serde::{Deserialize, Serialize};
use crate::settings::{EmailSettings, LogKeep};
use crate::items::Junk;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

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
/// How many unreadable folders are named in the log for one item (the rest are counted).
const MAX_UNREADABLE_LOGGED: usize = 20;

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
    /// Copy a folder. `patterns` limits it to matching file names; `junk` is what can be left out of it;
    /// `flat` copies only the files directly in the folder (not its subfolders).
    Dir { path: PathBuf, patterns: Option<Vec<String>>, junk: Junk, flat: bool },
    File(PathBuf),
    Report(Report),
    /// Data gathered from this machine into a staging folder, then copied like a folder.
    Generated(Gen),
    /// The same two, read from the registry files of a Windows that isn't running (on a PC
    /// started from a rescue disk, or a drive from the old PC).
    OldReport(Report, OldWindows),
    OldGenerated(Gen, OldWindows),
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
    /// Extra details for some items (the wallpaper's fit: "WallpaperStyle,TileWallpaper").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<String>,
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

/// `path` is `folder` or somewhere inside it (without letter case, as Windows compares).
fn path_within(path: &Path, folder: &Path) -> bool {
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    parts(path).starts_with(&parts(folder))
}

/// Backups made on earlier days that a folder being backed up now would copy again (say, backups
/// kept in Documents): without leaving them out, every backup would hold all the ones before it.
fn earlier_backups(location: &Path, tasks: &[Task]) -> Vec<PathBuf> {
    let sources: Vec<&Path> = tasks
        .iter()
        .filter_map(|t| match &t.source {
            Source::Dir { path, .. } | Source::File(path) => Some(path.as_path()),
            _ => None,
        })
        .collect();
    if !sources.iter().any(|s| path_within(location, s)) {
        return Vec::new();
    }
    // A folder picked from inside an old backup is still copied.
    find_backups(location).into_iter().filter(|b| !sources.iter().any(|s| path_within(s, b))).collect()
}

#[derive(Clone, Debug)]
pub struct JobSpec {
    pub mode: Mode,
    pub tasks: Vec<Task>,
    /// Tasks (by position) that leave out what other tasks already copy: a OneDrive folder holds
    /// the Desktop, Documents and Pictures it took over, and those keep their own place.
    pub no_repeats: Vec<usize>,
    /// Folders that hold a user's files but weren't chosen: (user, folder, how to include it).
    /// Files in them that no task copies get a warning.
    pub not_chosen: Vec<(String, PathBuf, String)>,
    /// The PC the files come from (backup) or go to.
    pub pc: PcInfo,
    pub exclude_files: Vec<String>,
    pub exclude_dirs: Vec<PathBuf>,
    /// Leave out browsers' caches, and chat apps' caches, logs and temporary files.
    pub skip_browser_cache: bool,
    pub on_exists: OnExists,
    pub purge: bool,
    pub keep_folder_dates: bool,
    pub check_size: bool,
    pub remove_source: bool,
    pub after: AfterJob,
    /// Backup folder (backup mode): logs and the index go here.
    pub backup_root: Option<PathBuf>,
    /// The folder the backups are kept in (the dated backup folder is somewhere below it).
    pub backup_location: Option<PathBuf>,
    pub index: Option<BackupIndex>,
    /// Restore/transfer: a wallpaper picture to set as the signed-in user's desktop background
    /// once everything is copied.
    pub set_wallpaper: Option<PathBuf>,
    /// Backup: passwords the person exported from their browsers, and where the backup keeps them.
    pub password_exports: Vec<(Export, PathBuf)>,
    /// Restore: saved settings to put back once their folder is copied (Wi-Fi networks, icon layout).
    pub apply_after: Vec<(Gen, PathBuf)>,
    /// The old PC's wallpaper fit (WallpaperStyle, TileWallpaper), applied with `set_wallpaper`.
    pub wallpaper_style: Option<(String, String)>,
    /// Restore/transfer: Lively Wallpaper data to adjust to this PC once it's copied.
    pub lively: Vec<Moved>,
    /// Restore/transfer: what's put back that an open program could be using.
    pub in_use: Vec<InUse>,
    /// The person agreed to those programs being closed.
    pub close_programs: bool,
    /// Copy files in use from a Volume Shadow Copy snapshot.
    pub use_vss: bool,
    /// Compare every copy with its original byte for byte.
    pub verify_contents: bool,
    /// Give up on a file whose copy makes no progress for this many seconds (0 = never).
    pub copy_timeout: u64,
    /// Folder names (wildcards allowed) left out anywhere; a pattern with "\" matches the full path.
    pub exclude_dir_names: Vec<String>,
    /// Browser profiles: copy only bookmarks.
    pub bookmarks_only: bool,
    pub keep_logs: LogKeep,
    /// Also save the log in this folder (restore / transfer: the signed-in user's desktop).
    pub desktop_log_dir: Option<PathBuf>,
    pub event_log: bool,
    /// Email the log when the job ends (when the settings say so).
    pub email: Option<EmailSettings>,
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
    /// Failed files whose contents are only in the cloud: trying them again here can't help.
    pub online_only_files: u64,
    /// Files counted in `copied_files` that were left alone (already there, or deleted meanwhile).
    pub skipped_files: u64,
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
    /// Files worth trying again: they could not be copied (or didn't match the original afterwards): label, source, target.
    pub failed: Vec<(String, PathBuf, PathBuf)>,
    /// Restore: the folders holding saved passwords (browsers, email), ready to import, then delete.
    pub passwords_dirs: Vec<PathBuf>,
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
            online_only_files: 0,
            skipped_files: 0,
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
            passwords_dirs: Vec::new(),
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
    /// Windows' error code for the last failure (32 / 33: the file is in use).
    last_os_error: Option<i32>,
    /// The last copy attempt gave up because it made no progress (no retries for it).
    timed_out: bool,
    /// The last copy attempt failed because the file's contents are only in the cloud (no retries for it).
    online_only: bool,
    /// Snapshots made for files in use, per drive ("c:\"): (ID, device), or why there's none.
    snapshots: HashMap<String, Result<(String, String), String>>,
    /// Times a program that came back was closed again.
    closed_again: u32,
    /// Numbers the temporary names of watched copies, so a stuck copy never touches a newer one.
    part_counter: u64,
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
    /// No later job copies the same source (one user restored to two accounts reads each file
    /// twice), so "Remove source files" may remove it after this one.
    last_use: bool,
}

pub fn start(spec: JobSpec, repaint: impl Fn() + Send + 'static) -> JobHandle {
    let progress = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctx = Ctx {
        p: progress.clone(),
        cancel: cancel.clone(),
        answers: rx,
        repaint: Box::new(repaint),
        html: Vec::new(),
        last_error: None,
        last_os_error: None,
        timed_out: false,
        online_only: false,
        snapshots: HashMap::new(),
        closed_again: 0,
        part_counter: 0,
    };
    std::thread::spawn(move || run(spec, &mut ctx));
    JobHandle { progress, cancel, answers: tx }
}

/// The folder is one of the excluded folders (or inside one).
fn is_excluded_root(path: &Path, spec: &JobSpec) -> bool {
    let lower = path.to_string_lossy().to_lowercase();
    spec.exclude_dirs.iter().any(|d| {
        let dl = d.to_string_lossy().to_lowercase();
        let dl = dl.trim_end_matches('\\');
        lower == dl || lower.starts_with(&format!("{}\\", dl))
    })
}

fn is_excluded_dir(path: &Path, spec: &JobSpec, junk: Junk) -> bool {
    if is_excluded_root(path, spec) {
        return true;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // Folders left out by name ("node_modules"), or by a path pattern ("*\\Cache\\*").
    if spec.exclude_dir_names.iter().any(|p| if p.contains('\\') { items::wildcard_match(p, &path.to_string_lossy()) } else { items::wildcard_match(p, &name) }) {
        return true;
    }
    if !spec.skip_browser_cache {
        return false;
    }
    let dirs = match junk {
        Junk::None => return false,
        Junk::Browser => items::BROWSER_CACHE_DIRS,
        Junk::Chat => items::CHAT_JUNK_DIRS,
    };
    dirs.iter().any(|c| c.eq_ignore_ascii_case(&name))
}

/// A database journal with nothing left to undo: empty, or its header is blanked out (how SQLite
/// marks it finished). Any other journal is needed to open its database after a crash, so it's
/// copied; so is one that can't be read.
fn is_finished_journal(path: &Path, name: &str, size: u64) -> bool {
    if !name.ends_with("-journal") {
        return false;
    }
    let mut header = [0u8; 28];
    size == 0 || fs::File::open(path).and_then(|mut f| f.read_exact(&mut header)).is_ok_and(|_| header == [0u8; 28])
}

/// Browser files kept by "bookmarks only": Chromium's Bookmarks, Firefox's places database and
/// its backups, and Firefox's profile list (so the profile is found on the new PC).
fn is_bookmark_file(rel: &Path, name: &str) -> bool {
    const NAMES: &[&str] = &["bookmarks", "bookmarks.bak", "places.sqlite", "favicons.sqlite", "profiles.ini", "installs.ini"];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)) || rel.components().any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("bookmarkbackups"))
}

fn is_excluded_file(name: &str, spec: &JobSpec) -> bool {
    spec.exclude_files.iter().any(|p| items::wildcard_match(p, name))
}

/// List the files of a folder (no links or junctions, so profile loops are avoided).
/// Returns the folders that couldn't be read, relative to `dir`.
fn walk(dir: &Path, rel: &Path, spec: &JobSpec, junk: Junk, patterns: &Option<Vec<String>>, out: &mut Vec<(PathBuf, PathBuf, u64)>, cancel: &AtomicBool) -> Vec<PathBuf> {
    let mut unreadable = Vec::new();
    walk_depth(dir, rel, spec, junk, patterns, false, out, &mut unreadable, cancel);
    unreadable
}

#[allow(clippy::too_many_arguments)]
fn walk_depth(dir: &Path, rel: &Path, spec: &JobSpec, junk: Junk, patterns: &Option<Vec<String>>, flat: bool, out: &mut Vec<(PathBuf, PathBuf, u64)>, unreadable: &mut Vec<PathBuf>, cancel: &AtomicBool) {
    // The folder being copied is never left out by the folder exclusions themselves (only what's in it).
    if cancel.load(Ordering::Relaxed) || (!rel.as_os_str().is_empty() && is_excluded_dir(dir, spec, junk)) || (rel.as_os_str().is_empty() && is_excluded_root(dir, spec)) {
        return;
    }
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            // Deleted since its parent was listed: nothing was missed.
            if e.kind() != std::io::ErrorKind::NotFound {
                unreadable.push(rel.to_path_buf());
            }
            return;
        }
    };
    for e in rd {
        let Ok(e) = e else {
            // The listing broke off (a failing disk, a dropped share): the rest of it is missing.
            unreadable.push(rel.to_path_buf());
            break;
        };
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = e.file_name();
        let name_s = name.to_string_lossy();
        if ft.is_dir() {
            if !flat {
                walk_depth(&e.path(), &rel.join(&name), spec, junk, patterns, false, out, unreadable, cancel);
            }
        } else if ft.is_file() {
            if is_excluded_file(&name_s, spec) {
                continue;
            }
            if junk == Junk::Browser && spec.bookmarks_only && !is_bookmark_file(rel, &name_s) {
                continue;
            }
            if let Some(pats) = patterns {
                if !pats.iter().any(|p| items::wildcard_match(p, &name_s)) {
                    continue;
                }
            }
            let meta = e.metadata();
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            if junk == Junk::Chat && spec.skip_browser_cache && (items::is_chat_junk_file(&name_s) || (meta.is_ok() && is_finished_journal(&e.path(), &name_s, size))) {
                continue;
            }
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
    let earlier = spec.backup_location.as_deref().map(|l| earlier_backups(l, &spec.tasks)).unwrap_or_default();
    let mut staging_dirs: Vec<PathBuf> = Vec::new();
    let starting = match spec.mode {
        Mode::Backup => "Starting backup",
        Mode::Restore => "Starting restoration",
        Mode::Transfer => "Starting transfer",
    };
    ctx.log(Level::Title, format!("{} - {} on {}", starting, started.format("%Y/%m/%d %H:%M"), spec.pc.name));
    let details = spec.pc.details();
    if !details.is_empty() {
        ctx.log(Level::Info, format!("{}: {}", spec.pc.name, details));
    }
    if spec.event_log {
        system::write_event("INFORMATION", 1, &format!("SafeHarbor: {} started on {}", spec.mode.log_prefix().to_lowercase(), spec.pc.name));
    }

    for dir in earlier {
        ctx.log(Level::Info, format!("Leaving out the backup already in \"{}\"", dir.display()));
        spec.exclude_dirs.push(dir);
    }

    // 1. Listing files to copy.
    ctx.log(Level::Info, "Listing files to copy");
    let mut jobs: Vec<FileJob> = Vec::new();
    let mut reports: Vec<(usize, Report, PathBuf)> = Vec::new();
    let mut offline_lists: Vec<(usize, Report, OldWindows, PathBuf)> = Vec::new();
    let mut purge_roots: Vec<(PathBuf, usize)> = Vec::new();
    // Where unreadable source folders go: what an earlier backup saved there must survive a purge.
    let mut keep_in_purge: Vec<PathBuf> = Vec::new();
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
            Source::Dir { path, patterns, junk, flat } => {
                if !path.is_dir() {
                    ctx.log(Level::Warning, format!("{}: Not found \"{}\"", task.label, path.display()));
                    continue;
                }
                let mut files = Vec::new();
                let mut unreadable = Vec::new();
                walk_depth(path, Path::new(""), &spec, *junk, patterns, *flat, &mut files, &mut unreadable, &ctx.cancel);
                for rel in unreadable.iter().take(MAX_UNREADABLE_LOGGED) {
                    ctx.log(Level::Warning, format!("{}: Could not read the folder \"{}\", its files are not copied", task.label, path.join(rel).display()));
                }
                if unreadable.len() > MAX_UNREADABLE_LOGGED {
                    ctx.log(Level::Warning, format!("{}: {} more folders could not be read", task.label, unreadable.len() - MAX_UNREADABLE_LOGGED));
                }
                keep_in_purge.extend(unreadable.iter().map(|rel| task.target.join(rel)));
                for (src, rel, size) in files {
                    jobs.push(FileJob { src, dst: task.target.join(&rel), size, label_idx: ti, last_use: true });
                }
                purge_roots.push((task.target.clone(), ti));
                dir_pairs.push((path.clone(), task.target.clone()));
            }
            Source::File(path) => match fs::metadata(path) {
                Ok(m) if m.is_file() => jobs.push(FileJob { src: path.clone(), dst: task.target.clone(), size: m.len(), label_idx: ti, last_use: true }),
                _ => ctx.log(Level::Warning, format!("{}: Not found \"{}\"", task.label, path.display())),
            },
            Source::Report(r) => reports.push((ti, *r, task.target.clone())),
            Source::OldReport(r, old) => offline_lists.push((ti, *r, old.clone(), task.target.clone())),
            Source::OldGenerated(g, old) => {
                ctx.log(Level::Info, format!("{}: reading from \"{}\"", task.label, old.dir.display()));
                match old.gather(*g) {
                    Ok(found) => {
                        for (from, to) in std::iter::once((&found.staging, task.target.clone())).chain(found.folders.iter().map(|(f, t)| (f, task.target.join(t)))) {
                            let mut files = Vec::new();
                            walk(from, Path::new(""), &spec, Junk::None, &None, &mut files, &ctx.cancel);
                            for (src, rel, size) in files {
                                jobs.push(FileJob { src, dst: to.join(&rel), size, label_idx: ti, last_use: true });
                            }
                            dir_pairs.push((from.clone(), to));
                        }
                        staging_dirs.push(found.staging);
                    }
                    Err(e) => ctx.log(Level::Error, format!("{}: {}", task.label, e)),
                }
            }
            Source::Generated(g) => {
                ctx.log(Level::Info, format!("{}: gathering from this machine", task.label));
                match system::gather(*g) {
                    Ok(staging) => {
                        if *g == Gen::BrowserPasswords {
                            add_exports(&spec, &task.label, &staging, ctx);
                        }
                        let mut files = Vec::new();
                        walk(&staging, Path::new(""), &spec, Junk::None, &None, &mut files, &ctx.cancel);
                        if files.is_empty() {
                            ctx.log(Level::Warning, format!("{}: nothing to save", task.label));
                        }
                        for (src, rel, size) in files {
                            jobs.push(FileJob { src, dst: task.target.join(&rel), size, label_idx: ti, last_use: true });
                        }
                        dir_pairs.push((staging.clone(), task.target.clone()));
                        staging_dirs.push(staging);
                    }
                    Err(e) => ctx.log(Level::Error, format!("{}: {}", task.label, e)),
                }
            }
        }
    }
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    // The loose password files (in Downloads, say) are in the backup with the other passwords.
    if !spec.password_exports.is_empty() {
        let loose: HashSet<String> = spec.password_exports.iter().map(|(e, _)| key(&e.original)).collect();
        jobs.retain(|j| !loose.contains(&key(&j.src)));
    }
    if !spec.no_repeats.is_empty() {
        let others: HashSet<String> = jobs.iter().filter(|j| !spec.no_repeats.contains(&j.label_idx)).map(|j| key(&j.src)).collect();
        jobs.retain(|j| !spec.no_repeats.contains(&j.label_idx) || !others.contains(&key(&j.src)));
    }
    if !spec.not_chosen.is_empty() && !ctx.cancelled() {
        let copied: HashSet<String> = jobs.iter().map(|j| key(&j.src)).collect();
        for (user, dir, how) in &spec.not_chosen {
            let mut files = Vec::new();
            walk(dir, Path::new(""), &spec, Junk::None, &None, &mut files, &ctx.cancel);
            files.retain(|(src, rel, _)| !copied.contains(&key(src)) && !is_folder_marker(rel));
            if let Some((_, example, _)) = files.first() {
                ctx.log(Level::Warning, format!("{}: {} file(s) in \"{}\" are not in this {} (for example \"{}\"). {}", user, files.len(), dir.display(), spec.mode.log_prefix().to_lowercase(), example.display(), how));
            }
        }
    }
    if spec.remove_source {
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for job in jobs.iter_mut().rev() {
            job.last_use = seen.insert(job.src.clone());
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
                let needed = space_needed(&jobs, spec.on_exists);
                if free < needed {
                    ctx.log(Level::Error, format!("Not enough free space on target drive ({} needed, {} free)", system::human_size(needed), system::human_size(free)));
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
            walk(root, Path::new(""), &no_excl, Junk::None, &None, &mut existing, &ctx.cancel);
            for (path, _, _) in existing {
                if !wanted.contains(&path.to_string_lossy().to_lowercase()) && !keep_in_purge.iter().any(|k| path.starts_with(k)) {
                    match fs::remove_file(&path) {
                        Ok(_) => ctx.log(Level::Info, format!("{}: Deleting file \"{}\"", spec.tasks[*ti].label, path.display())),
                        Err(e) => ctx.log(Level::Warning, format!("Could not remove existing file \"{}\" ({})", path.display(), e)),
                    }
                }
            }
        }
    }

    // Lively Wallpaper must not run while its files are replaced.
    let lively_originals: Vec<lively::Originals> = spec.lively.iter().map(Moved::originals).collect();
    let reopen_lively = if !ctx.cancelled() && spec.lively.iter().any(|l| l.signed_in) { lively::close() } else { None };
    if reopen_lively.is_some() {
        ctx.log(Level::Info, "Lively Wallpaper was closed while its files are put back");
    }

    // Nor may the other programs. The person agreed to closing them; some may be back since.
    if spec.close_programs && !ctx.cancelled() {
        close_programs(&spec, ctx);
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
                    report_html(&spec.pc, "Installed software", &["Name", "Version", "Publisher", "Installed on"], &csv, Some(3))
                })
            }
            Report::Printers => {
                ctx.log(Level::Info, "Exporting printers list");
                system::printers_csv().map(|csv| report_html(&spec.pc, "Printers", &["Name", "Driver", "Port", "Network", "Shared"], &csv, None))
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

    // The lists of a Windows that isn't running.
    for (ti, r, old, target) in &offline_lists {
        if ctx.cancelled() {
            break;
        }
        let label = &spec.tasks[*ti].label;
        let page = match r {
            Report::InstalledSoftware => {
                ctx.log(Level::Info, "Reading the old drive's installed software list");
                system::installed_software_csv_offline(&old.software_hive(), &old.user_hives)
                    .map(|csv| report_html(&spec.pc, "Installed software (old PC)", &["Name", "Version", "Publisher", "Installed on"], &csv, Some(3)))
            }
            Report::Printers => {
                ctx.log(Level::Info, "Reading the old drive's printers list");
                old.printers_csv().map(|csv| report_html(&spec.pc, "Printers (old PC)", &["Name", "Driver", "Port", "Network", "Shared"], &csv, None))
            }
        };
        match page {
            Ok(html) => {
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                match fs::write(target, html) {
                    Ok(_) => ctx.log(Level::Ok, format!("{}: Done \"{}\"", label, target.display())),
                    Err(e) => ctx.log(Level::Error, format!("{}: Unable to create \"{}\" ({})", label, target.display(), e)),
                }
            }
            Err(e) => ctx.log(Level::Warning, format!("{}: {}", label, e)),
        }
    }

    // Snapshots are only needed while copying.
    for (_, made) in ctx.snapshots.drain() {
        if let Ok((id, _)) = made {
            system::vss_delete(&id);
        }
    }

    // Folders with nothing in them (or only with files left out) are part of the layout too.
    for (ti, task) in spec.tasks.iter().enumerate() {
        if let Source::Dir { path, patterns: None, junk: Junk::None, flat: false } = &task.source {
            let elsewhere: Vec<&Path> = if spec.no_repeats.contains(&ti) {
                spec.tasks.iter().filter_map(|t| match &t.source { Source::Dir { path: p, .. } if p != path => Some(p.as_path()), _ => None }).collect()
            } else {
                Vec::new()
            };
            copy_folders(path, &task.target, &spec, &elsewhere, &ctx.cancel);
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
            match system::set_wallpaper_styled(w, spec.wallpaper_style.as_ref()) {
                Ok(()) => ctx.log(Level::Ok, format!("Desktop wallpaper set to \"{}\"", w.display())),
                Err(e) => ctx.log(Level::Warning, format!("Could not set the desktop wallpaper ({})", e)),
            }
        }
    }

    // Lively Wallpaper: the new user name, folders and screens, then start it again if it was running.
    if !ctx.cancelled() {
        for (l, originals) in spec.lively.iter().zip(&lively_originals) {
            if originals.is_empty() {
                continue;
            }
            let screens = if l.signed_in { lively::screens() } else { Vec::new() };
            match l.adjust(originals, &screens) {
                Ok(n) => ctx.log(Level::Ok, format!("Lively Wallpaper: {} wallpaper(s) and the settings are in \"{}\"", n, l.to.display())),
                Err(e) => ctx.log(Level::Warning, format!("Lively Wallpaper: {e}")),
            }
            if !l.installed {
                ctx.log(Level::Info, "Lively Wallpaper isn't installed here yet. Install it and it will start with these wallpapers.");
            } else if l.signed_in && reopen_lively.is_none() {
                ctx.log(Level::Info, "Open Lively Wallpaper to see the wallpapers again");
            }
        }
    }
    if let Some(what) = &reopen_lively {
        lively::open(what);
    }

    // 8. Put back restored Wi-Fi networks and desktop icon layout.
    if !ctx.cancelled() {
        for (g, dir) in &spec.apply_after {
            if !dir.is_dir() {
                continue;
            }
            // Browsers don't let other programs add passwords: the files are handed to the
            // person to import (SafeHarbor shows how once the job is done), then deleted.
            if matches!(*g, Gen::BrowserPasswords | Gen::MailPasswords) {
                let has_csv = fs::read_dir(dir)
                    .map(|rd| rd.flatten().any(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("csv")).unwrap_or(false)))
                    .unwrap_or(false);
                if has_csv {
                    if *g == Gen::BrowserPasswords {
                        for line in exports::split_for_import(dir, exports::CHROME_IMPORT_LIMIT) {
                            match line {
                                Ok(msg) => ctx.log(Level::Info, msg),
                                Err(e) => ctx.log(Level::Warning, e),
                            }
                        }
                    }
                    let what = if *g == Gen::BrowserPasswords { "Browser passwords are ready to import" } else { "Email account passwords are ready to use" };
                    ctx.log(Level::Info, format!("{} from \"{}\"", what, dir.display()));
                    ctx.p.lock().unwrap().passwords_dirs.push(dir.clone());
                }
                continue;
            }
            match system::apply_restored(*g, dir) {
                Ok(msg) => ctx.log(Level::Ok, msg),
                Err(e) => ctx.log(Level::Warning, e),
            }
        }
    }

    delete_loose_exports(&spec, ctx);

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
        let (copied, failed, online_only) = {
            let p = ctx.p.lock().unwrap();
            (p.copied_files - p.skipped_files, p.failed_files, p.online_only_files)
        };
        if online_only > 0 {
            ctx.log(Level::Error, format!("{} file(s) are only online and were not copied. Sign in to OneDrive (or the cloud service they're in) to download them.", online_only));
        }
        let failed = failed - online_only;
        if failed == 0 && online_only == 0 && copied > 0 {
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
    let keep = spec.keep_logs.keep(warnings, errors);
    let log_path = if keep { save_html_log(&spec, &ctx.html, started) } else { None };
    // Windows event log (for RMM tools): 2 finished, 3 with warnings, 4 with errors, 5 cancelled.
    if spec.event_log {
        let (copied, failed) = {
            let p = ctx.p.lock().unwrap();
            (p.copied_files, p.failed_files)
        };
        let what = spec.mode.log_prefix().to_lowercase();
        let summary = format!("{} files copied, {} failed, {} warning(s), {} error(s)", copied, failed, warnings, errors);
        let place = log_path.as_ref().map(|l| format!(". Log: {}", l.display())).unwrap_or_default();
        if cancelled {
            system::write_event("WARNING", 5, &format!("SafeHarbor: {} cancelled ({}){}", what, summary, place));
        } else if errors > 0 {
            system::write_event("ERROR", 4, &format!("SafeHarbor: {} finished with errors ({}){}", what, summary, place));
        } else if warnings > 0 {
            system::write_event("WARNING", 3, &format!("SafeHarbor: {} finished with warnings ({}){}", what, summary, place));
        } else {
            system::write_event("INFORMATION", 2, &format!("SafeHarbor: {} finished ({}){}", what, summary, place));
        }
    }
    // Email the log.
    if let Some(mail) = &spec.email {
        if mail.should_send(warnings, errors) || (cancelled && mail.when != crate::settings::EmailWhen::Never) {
            let state = if cancelled {
                "cancelled"
            } else if errors > 0 {
                "finished with errors"
            } else if warnings > 0 {
                "finished with warnings"
            } else {
                "finished"
            };
            let subject = format!("SafeHarbor {} on {} {}", spec.mode.log_prefix().to_lowercase(), spec.pc.name, state);
            match system::send_mail(mail, &subject, &log_html(&spec, &ctx.html, started)) {
                Ok(()) => ctx.log(Level::Ok, format!("Log emailed to {}", mail.to.trim())),
                Err(e) => ctx.log(Level::Warning, format!("Could not email the log ({})", e)),
            }
        }
    }
    // Before the job is marked done: a silent run ends the program as soon as it sees that.
    if !cancelled {
        match spec.after {
            AfterJob::Nothing | AfterJob::Quit => {}
            AfterJob::Sound => system::play_sound(),
            AfterJob::Shutdown => system::shutdown(),
        }
    }
    {
        let mut p = ctx.p.lock().unwrap();
        p.quit_requested = !cancelled && spec.after == AfterJob::Quit;
        p.log_file = log_path;
        p.phase = if cancelled { Phase::Cancelled } else { Phase::Done };
        p.current.clear();
    }
    (ctx.repaint)();
}

/// Extra room the copy takes: files that replace (or keep) one already there need less than their
/// full size, so running the same backup again doesn't look like it needs the space twice.
fn space_needed(jobs: &[FileJob], on_exists: OnExists) -> u64 {
    jobs.iter()
        .map(|j| match (on_exists, fs::metadata(&j.dst)) {
            (OnExists::Skip, Ok(_)) => 0,
            (OnExists::Overwrite | OnExists::KeepNewest, Ok(m)) => j.size.saturating_sub(m.len()),
            _ => j.size,
        })
        .sum()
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
    let replacing = dst.exists();
    if replacing {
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

    // The original stays until every account that gets this file has its copy.
    let moving = spec.remove_source && spec.mode != Mode::Backup && job.last_use && !ctx.p.lock().unwrap().failed.iter().any(|f| f.1 == job.src);
    // Same drive and moving: a rename is enough (it replaces a file already there). Not for a cloud
    // file Windows can't open here: moved as it is, it still couldn't be opened.
    if moving && same_drive(&job.src, &dst) && !cloud::is_blocked(&job.src) {
        if fs::rename(&job.src, &dst).is_ok() {
            done(ctx, job.size);
            return;
        }
    }

    // Where the file is read from: the original, or its copy in a snapshot when a program has it open.
    let mut from = job.src.clone();
    let mut ok = try_copy(spec, ctx, &from, &dst, job.size);
    if !ok && !ctx.cancelled() && spec.use_vss && matches!(ctx.last_os_error, Some(32) | Some(33)) {
        if let Some(shadow) = snapshot_for(ctx, &job.src) {
            ctx.log(Level::Info, format!("{}: \"{}\" is in use, copying it from a snapshot", label, job.src.display()));
            from = shadow;
            ok = try_copy(spec, ctx, &from, &dst, job.size);
        }
    }
    // Windows says "access is denied" (5) for replacing a file that's open. A program may have
    // started again by itself; not without end, though: something else can be in the way.
    if !ok && spec.close_programs && matches!(ctx.last_os_error, Some(5) | Some(32) | Some(33)) && ctx.closed_again < 3 && close_programs(spec, ctx) {
        ctx.closed_again += 1;
        ok = try_copy(spec, ctx, &from, &dst, job.size);
    }
    let mut attempt = 0;
    while !ok && attempt < RETRIES && !ctx.cancelled() && !ctx.timed_out && !ctx.online_only {
        attempt += 1;
        if !from.exists() {
            break;
        }
        ctx.log(Level::Warning, format!("Copy error on file \"{}\". Trying again ...", job.src.display()));
        ok = try_copy(spec, ctx, &from, &dst, job.size);
    }
    if ctx.cancelled() && !ok {
        return;
    }
    // Verify: the copy must match the original (its size, or every byte when asked), or it gets one more try.
    if ok && !copy_matches(spec, &from, &dst, job.size) {
        ctx.log(Level::Warning, format!("The copy of \"{}\" doesn't match the original. Copying it again ...", job.src.display()));
        ok = try_copy(spec, ctx, &from, &dst, job.size) && copy_matches(spec, &from, &dst, job.size);
        if !ok {
            ctx.log(Level::Error, format!("The copy of \"{}\" still doesn't match the original", job.src.display()));
        }
    }
    if ok {
        if replacing && spec.mode != Mode::Backup {
            remove_old_journals(&from, &dst);
        }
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
    if ctx.online_only {
        ctx.log(Level::Error, format!("Not copied, only online: \"{}\". Its contents are not on this drive, get it from OneDrive (or the cloud service it's in)", job.src.display()));
    } else {
        ctx.log(Level::Error, format!("Copy failed{}. Skipping to next file \"{}\"", why, job.src.display()));
    }
    {
        let mut p = ctx.p.lock().unwrap();
        p.failed_files += 1;
        p.failed_bytes += job.size;
        p.done_bytes = p.finished_bytes();
        if ctx.online_only {
            p.online_only_files += 1;
        } else {
            p.failed.push((label.clone(), job.src.clone(), dst.clone()));
        }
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

/// Close the programs whose files are being put back. True when any was open.
fn close_programs(spec: &JobSpec, ctx: &mut Ctx) -> bool {
    let open = programs::find(&spec.in_use);
    if open.is_empty() {
        return false;
    }
    let left = programs::close(&spec.in_use);
    if left.is_empty() {
        ctx.log(Level::Info, format!("Closed {}, so the files can be replaced", programs::names(&open)));
    } else {
        ctx.log(Level::Warning, format!("Could not close {}. Files in use will not be replaced", programs::names(&left)));
    }
    true
}

/// A program that was force closed can leave a database's journal behind. It belongs to the file
/// that was just replaced, and opening the new one with it would damage it.
fn remove_old_journals(src: &Path, dst: &Path) {
    for end in ["-journal", "-wal", "-shm"] {
        let beside = |p: &Path| PathBuf::from(format!("{}{end}", p.display()));
        if !beside(src).exists() && beside(dst).is_file() {
            let _ = fs::remove_file(beside(dst));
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
    p.skipped_files += 1;
    p.skipped_bytes += job.size;
    p.done_bytes = p.finished_bytes();
}

fn skip(ctx: &mut Ctx, job: &FileJob, label: &str) {
    ctx.log(Level::Info, format!("{}: Skipping file \"{}\"", label, job.dst.display()));
    let mut p = ctx.p.lock().unwrap();
    p.copied_files += 1;
    p.skipped_files += 1;
    p.skipped_bytes += job.size;
    p.done_bytes = p.finished_bytes();
}

/// A job that copies only the files that failed last time (overwriting any partial copies).
pub fn retry_spec(previous: &JobSpec, failed: &[(String, PathBuf, PathBuf)]) -> JobSpec {
    JobSpec {
        tasks: failed.iter().map(|(label, src, dst)| Task { label: label.clone(), source: Source::File(src.clone()), target: dst.clone() }).collect(),
        no_repeats: vec![],
        not_chosen: vec![],
        exclude_files: vec![],
        exclude_dirs: vec![],
        on_exists: OnExists::Overwrite,
        purge: false,
        check_size: false,
        after: AfterJob::Nothing,
        backup_root: None,
        backup_location: None,
        index: None,
        set_wallpaper: None,
        apply_after: vec![],
        wallpaper_style: None,
        email: None,
        ..previous.clone()
    }
}

/// Put the passwords the person exported with the ones SafeHarbor gathered, and say in the log
/// which browser profiles still have passwords that aren't in the backup.
fn add_exports(spec: &JobSpec, label: &str, staging: &Path, ctx: &mut Ctx) {
    for (export, _) in &spec.password_exports {
        match export.save_in(staging) {
            Ok(()) => ctx.log(Level::Info, format!("{}: {} password(s) exported by the browser, as \"{}\"", label, export.count, export.file_name)),
            Err(e) => ctx.log(Level::Error, format!("{}: Unable to save \"{}\" ({})", label, export.file_name, e)),
        }
    }
    for entry in fs::read_dir(staging).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(profile) = name.strip_suffix(".NOT-EXPORTED.txt") {
            ctx.log(Level::Warning, format!("{label}: {profile} has passwords only the browser itself can export. They are not in this backup"));
        }
    }
}

/// Delete the files the person exported, once the backup has the same passwords.
fn delete_loose_exports(spec: &JobSpec, ctx: &mut Ctx) {
    let results: Vec<_> = spec.password_exports.iter().map(|(export, dir)| (&export.original, export.delete_original(dir))).collect();
    for (export, dir) in &spec.password_exports {
        export.remove_old_notes(dir);
    }
    for (file, result) in results {
        match result {
            Ok(true) => ctx.log(Level::Ok, format!("Deleted the exported password file \"{}\": the backup has it", file.display())),
            // A second export can have replaced the first under the same name, and be deleted by now.
            Err(e) if file.exists() => ctx.log(
                Level::Warning,
                format!("The exported password file \"{}\" is still there ({e}). It holds passwords in plain text: delete it when you no longer need it", file.display()),
            ),
            _ => {}
        }
    }
}

/// The copy is the same size as the original (the original's size when it was listed, if it's gone).
fn sizes_match(src: &Path, dst: &Path, listed: u64) -> bool {
    let src_len = fs::metadata(src).map(|m| m.len()).unwrap_or(listed);
    fs::metadata(dst).map(|m| m.len() == src_len).unwrap_or(false)
}

/// The copy matches its original: same size, and with "compare contents" on, the same bytes.
fn copy_matches(spec: &JobSpec, src: &Path, dst: &Path, listed: u64) -> bool {
    sizes_match(src, dst, listed) && (!spec.verify_contents || same_contents(src, dst).unwrap_or(false))
}

/// Compare two files byte for byte.
fn same_contents(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (mut fa, mut fb) = (cloud::open(a)?, fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

/// Read until the buffer is full or the file ends.
fn read_full(f: &mut fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let got = f.read(&mut buf[n..])?;
        if got == 0 {
            break;
        }
        n += got;
    }
    Ok(n)
}

/// The same file inside a snapshot of its drive (made the first time a file there is in use).
fn snapshot_for(ctx: &mut Ctx, src: &Path) -> Option<PathBuf> {
    let root = drive_root(src)?;
    let volume = root.to_string_lossy().to_string();
    if volume.starts_with("\\\\") {
        return None; // network folders have no snapshots
    }
    let key = volume.to_lowercase();
    if !ctx.snapshots.contains_key(&key) {
        ctx.log(Level::Info, format!("Taking a snapshot of {} to copy files that are in use", volume));
        let made = system::vss_create(&volume);
        if let Err(e) = &made {
            ctx.log(Level::Warning, format!("Could not take a snapshot of {} ({}). Files in use there will be skipped", volume, e));
        }
        ctx.snapshots.insert(key.clone(), made);
    }
    match ctx.snapshots.get(&key) {
        Some(Ok((_, device))) => system::snapshot_path(device, src),
        _ => None,
    }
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

/// A name beside the target to write a copy under until it's complete, so a copy that fails or is
/// cancelled never leaves half a file or costs the good copy that was already there. Short, because
/// the target's own name can already be as long as Windows allows.
fn part_path(ctx: &mut Ctx, dst: &Path) -> PathBuf {
    ctx.part_counter += 1;
    dst.with_file_name(format!("~safeharbor-{}-{}.part", std::process::id(), ctx.part_counter))
}

/// One copy attempt. Returns true when the target exists afterwards.
fn try_copy(spec: &JobSpec, ctx: &mut Ctx, src: &Path, dst: &Path, size: u64) -> bool {
    if copy_once(spec, ctx, src, dst, size) {
        return true;
    }
    // No room for the new copy beside the old one: make room when that's enough.
    let full = ctx.last_os_error.map(|c| std::io::Error::from_raw_os_error(c).kind() == std::io::ErrorKind::StorageFull).unwrap_or(false);
    if !full || ctx.cancelled() {
        return false;
    }
    let old = fs::metadata(dst).map(|m| m.len()).unwrap_or(0);
    let free = system::free_space(dst).unwrap_or(0);
    if old == 0 || free.saturating_add(old) < size {
        return false;
    }
    ctx.log(Level::Info, format!("The drive is nearly full: removing the older copy \"{}\" to make room", dst.display()));
    fs::remove_file(dst).is_ok() && copy_once(spec, ctx, src, dst, size)
}

fn copy_once(spec: &JobSpec, ctx: &mut Ctx, src: &Path, dst: &Path, size: u64) -> bool {
    ctx.last_error = None;
    ctx.last_os_error = None;
    ctx.timed_out = false;
    ctx.online_only = false;
    if spec.copy_timeout > 0 {
        return try_copy_watched(ctx, src, dst, spec.copy_timeout);
    }
    try_copy_direct(ctx, src, dst, size)
}

fn note_error(ctx: &mut Ctx, e: &std::io::Error) {
    ctx.last_error = Some(e.to_string());
    ctx.last_os_error = e.raw_os_error();
    ctx.online_only = cloud::is_online_only(e);
}

fn try_copy_direct(ctx: &mut Ctx, src: &Path, dst: &Path, size: u64) -> bool {
    let part = part_path(ctx, dst);
    let copied = if size <= PROGRESS_COPY_THRESHOLD && !cloud::is_blocked(src) {
        fs::copy(src, &part).map(|_| {
            if let Ok(meta) = fs::metadata(src) {
                keep_hidden(&part, &meta);
            }
            true
        })
    } else {
        let (p, cancel) = (ctx.p.clone(), ctx.cancel.clone());
        copy_stream(src, &part, &cancel, |written| {
            {
                let mut p = p.lock().unwrap();
                p.done_bytes = p.finished_bytes() + written;
            }
            (ctx.repaint)();
        })
    };
    match copied.and_then(|done| if done { fs::rename(&part, dst).map(|_| true) } else { Ok(false) }) {
        Ok(true) => dst.exists(),
        Ok(false) => {
            let _ = fs::remove_file(&part);
            false
        }
        Err(e) => {
            note_error(ctx, &e);
            let _ = fs::remove_file(&part);
            false
        }
    }
}

/// A copy on its own thread, given up when it makes no progress for `timeout` seconds (a failing
/// disk or a dropped network share can block a read for minutes). It writes to a temporary name
/// and only takes the real name once complete, so a copy that's given up never leaves half a file
/// (or touches a later copy of the same file).
fn try_copy_watched(ctx: &mut Ctx, src: &Path, dst: &Path, timeout: u64) -> bool {
    let part = part_path(ctx, dst);
    let written = Arc::new(AtomicU64::new(0));
    let abort = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel::<std::io::Result<bool>>();
    {
        let (src, dst, part, written, abort) = (src.to_path_buf(), dst.to_path_buf(), part.clone(), written.clone(), abort.clone());
        std::thread::spawn(move || {
            let result = copy_stream(&src, &part, &abort, |n| written.store(n, Ordering::Relaxed)).and_then(|done| {
                if !done || abort.load(Ordering::Relaxed) {
                    let _ = fs::remove_file(&part);
                    return Ok(false);
                }
                fs::rename(&part, &dst).map(|_| true)
            });
            if result.is_err() {
                let _ = fs::remove_file(&part);
            }
            let _ = tx.send(result);
        });
    }
    let base = ctx.p.lock().unwrap().finished_bytes();
    let mut last = 0u64;
    let mut last_change = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(done)) => return done && dst.exists(),
            Ok(Err(e)) => {
                note_error(ctx, &e);
                return false;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if ctx.cancelled() {
                    abort.store(true, Ordering::Relaxed);
                    // Let it tidy up its temporary file (not for long: it may be stuck).
                    let _ = rx.recv_timeout(Duration::from_secs(2));
                    return false;
                }
                let now = written.load(Ordering::Relaxed);
                if now != last {
                    last = now;
                    last_change = Instant::now();
                    {
                        let mut p = ctx.p.lock().unwrap();
                        p.done_bytes = base + now;
                    }
                    (ctx.repaint)();
                } else if last_change.elapsed() >= Duration::from_secs(timeout) {
                    abort.store(true, Ordering::Relaxed);
                    ctx.last_error = Some(format!("no progress for {} seconds, gave up", timeout));
                    ctx.timed_out = true;
                    return false;
                }
            }
        }
    }
}

/// Create a file to copy into, hidden and system like the original (Windows).
fn create_like(dst: &Path, original: &fs::Metadata) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
        options.attributes(original.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_ARCHIVE));
    }
    #[cfg(not(windows))]
    let _ = original;
    options.open(dst)
}

/// Make sure a finished copy is hidden / system when its original is (Windows).
fn keep_hidden(dst: &Path, original: &fs::Metadata) {
    #[cfg(windows)]
    {
        use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
        use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
        let wanted = original.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
        let now = fs::metadata(dst).map(|m| m.file_attributes()).unwrap_or(wanted);
        if now & wanted != wanted {
            let path: Vec<u16> = dst.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            unsafe { SetFileAttributesW(path.as_ptr(), now | wanted) };
        }
    }
    #[cfg(not(windows))]
    let _ = (dst, original);
}

/// Copy `src` to `dst` in chunks, reporting the bytes written so far. Ok(false) when aborted.
fn copy_stream(src: &Path, dst: &Path, abort: &AtomicBool, progress: impl Fn(u64)) -> std::io::Result<bool> {
    let mut input = cloud::open(src)?;
    let meta = input.metadata()?;
    let mut output = create_like(dst, &meta)?;
    let mut buf = vec![0u8; CHUNK];
    let mut written = 0u64;
    loop {
        if abort.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n])?;
        written += n as u64;
        progress(written);
    }
    output.flush()?;
    drop(output);
    if let Ok(m) = meta.modified() {
        let _ = filetime::set_file_mtime(dst, filetime::FileTime::from_system_time(m));
    }
    keep_hidden(dst, &meta);
    if meta.permissions().readonly() {
        let mut perm = fs::metadata(dst)?.permissions();
        perm.set_readonly(true);
        let _ = fs::set_permissions(dst, perm);
    }
    Ok(true)
}

/// Make the folders `src` has in `dst`, except excluded ones and those in `elsewhere` (copied to
/// their own place).
fn copy_folders(src: &Path, dst: &Path, spec: &JobSpec, elsewhere: &[&Path], cancel: &AtomicBool) {
    if cancel.load(Ordering::Relaxed) || elsewhere.iter().any(|e| path_within(src, e)) {
        return;
    }
    let Ok(rd) = fs::read_dir(src) else { return };
    if !dst.is_dir() {
        let _ = fs::create_dir_all(dst);
    }
    for e in rd.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) && !is_excluded_dir(&e.path(), spec, Junk::None) {
            copy_folders(&e.path(), &dst.join(e.file_name()), spec, elsewhere, cancel);
        }
    }
}

/// Files Windows and OneDrive keep in a folder for themselves: desktop.ini and `.<GUID>`.
fn is_folder_marker(file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    name.eq_ignore_ascii_case("desktop.ini") || (name.len() == 37 && name.starts_with('.') && name.matches('-').count() == 4)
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
fn report_html(pc: &PcInfo, title: &str, headers: &[&str], csv: &str, date_col: Option<usize>) -> String {
    let mut rows = parse_csv(csv);
    if !rows.is_empty() {
        rows.remove(0);
    }
    let computer = html_escape(&pc.name);
    let details = if pc.details().is_empty() { String::new() } else { format!("<div class=\"meta\">{}</div>", html_escape(&pc.details())) };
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
        "<header><h1>{}</h1><div class=\"meta\">{} &middot; {} &middot; saved by SafeHarbor</div>{}</header><main><div class=\"card\">",
        html_escape(title),
        computer,
        date,
        details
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
        "computer": pc.name,
        "pc": pc.details(),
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
    let body = log_html(spec, lines, started);

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(root) = &spec.backup_root {
        dirs.push(root.clone());
    }
    if let Some(d) = &spec.desktop_log_dir {
        dirs.push(d.clone());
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

/// The log as a web page.
fn log_html(spec: &JobSpec, lines: &[LogLine], started: chrono::DateTime<chrono::Local>) -> String {
    let mut body = String::new();
    body.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>");
    body.push_str(&format!("{} log</title>", spec.mode.log_prefix()));
    body.push_str("<style>body{font-family:Segoe UI,Arial,sans-serif;background:#1C6E8C;color:#1B2B34;margin:0}h1{background:linear-gradient(#0E3A5C,#1C6E8C);color:#fff;margin:0;padding:12px 16px;font-weight:400}table{border-collapse:collapse;width:100%;background:#fff}td{padding:3px 8px;border-bottom:1px solid #C9D3D8;font-size:14px;vertical-align:top}.Title td{background:#93C3D4;font-weight:600}.Warning td{color:#B57A12}.Error td{color:#C03A3A;font-weight:600}.Ok td{color:#128679}</style></head><body>");
    body.push_str(&format!("<h1>{} log - {} - {}</h1><table>", spec.mode.log_prefix(), html_escape(&spec.pc.name), started.format("%Y/%m/%d %H:%M")));
    for l in lines {
        body.push_str(&format!("<tr class=\"{:?}\"><td>{}</td><td>{}</td></tr>", l.level, l.time, html_escape(&l.text)));
    }
    body.push_str("</table></body></html>");
    body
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
            tasks: vec![Task { label: "t".into(), source: Source::Dir { path: src.clone(), patterns: None, junk: Junk::None, flat: false }, target: dst.clone() }],
            exclude_files: vec!["*.tmp".into()],
            no_repeats: vec![],
            not_chosen: vec![],
            pc: PcInfo::default(),
            exclude_dirs: vec![],
            skip_browser_cache: false,
            on_exists: OnExists::KeepBoth,
            purge: false,
            keep_folder_dates: true,
            check_size: false,
            remove_source: false,
            after: AfterJob::Nothing,
            backup_root: None,
            backup_location: None,
            index: None,
            set_wallpaper: None,
            password_exports: vec![],
            apply_after: vec![],
            wallpaper_style: None,
            lively: vec![],
            in_use: vec![],
            close_programs: false,
            use_vss: false,
            verify_contents: false,
            copy_timeout: 0,
            exclude_dir_names: vec![],
            bookmarks_only: false,
            keep_logs: LogKeep::Never,
            desktop_log_dir: None,
            event_log: false,
            email: None,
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
            tasks: vec![Task { label: "t".into(), source: Source::Dir { path: src.to_path_buf(), patterns: None, junk: Junk::None, flat: false }, target: dst.to_path_buf() }],
            exclude_files: vec![],
            no_repeats: vec![],
            not_chosen: vec![],
            pc: PcInfo::default(),
            exclude_dirs: vec![],
            skip_browser_cache: false,
            on_exists: OnExists::Overwrite,
            purge: false,
            keep_folder_dates: false,
            check_size: false,
            remove_source: false,
            after: AfterJob::Nothing,
            backup_root: None,
            backup_location: None,
            index: None,
            set_wallpaper: None,
            password_exports: vec![],
            apply_after: vec![],
            wallpaper_style: None,
            lively: vec![],
            in_use: vec![],
            close_programs: false,
            use_vss: false,
            verify_contents: false,
            copy_timeout: 0,
            exclude_dir_names: vec![],
            bookmarks_only: false,
            keep_logs: LogKeep::Never,
            desktop_log_dir: None,
            event_log: false,
            email: None,
        }
    }

    /// Passwords the person exported to Downloads: in the backup once, with the other passwords,
    /// and gone from Downloads after that. Jobs clear the shared temporary folder when they end,
    /// so run it alone: `cargo test exported_passwords -- --ignored`.
    #[test]
    #[ignore = "other jobs running at the same time clear its temporary files"]
    fn exported_passwords_are_backed_up_then_deleted() {
        let base = std::env::temp_dir().join(format!("sh_exported_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (downloads, out) = (base.join("Downloads"), base.join("out"));
        fs::create_dir_all(&downloads).unwrap();
        let loose = downloads.join("Chrome Passwords.csv");
        let text = "name,url,username,password,note\na,https://a.example,me,s3cret,\n";
        fs::write(&loose, text).unwrap();
        fs::write(downloads.join("other.txt"), "x").unwrap();
        // An earlier backup in the same folder couldn't export them, nor another profile's.
        let saved = out.join("BrowserPasswords");
        fs::create_dir_all(&saved).unwrap();
        for note in ["Chrome_Default.NOT-EXPORTED.txt", "Chrome_Profile_1.NOT-EXPORTED.txt"] {
            fs::write(saved.join(note), "x").unwrap();
        }
        let profile = exports::Profile { browser: exports::Browser::Chrome, dir: "Default".into(), name: "Sam".into() };
        let export = exports::read(&loose, &profile).unwrap();
        let mut spec = spec_for(Mode::Backup, &downloads, &out.join("Downloads"));
        spec.tasks.push(Task { label: "Passwords".into(), source: Source::Generated(Gen::BrowserPasswords), target: out.join("BrowserPasswords") });
        spec.password_exports = vec![(export, out.join("BrowserPasswords"))];
        let run = |spec: JobSpec| {
            let handle = start(spec, || {});
            loop {
                std::thread::sleep(Duration::from_millis(20));
                let p = handle.progress.lock().unwrap();
                if p.phase == Phase::Done {
                    return p.clone();
                }
            }
        };
        let p = run(spec.clone());
        assert_eq!(p.errors, 0, "{:#?}", p.log);
        assert_eq!(fs::read_to_string(out.join("BrowserPasswords").join("Chrome_Default.csv")).unwrap(), text);
        assert!(!saved.join("Chrome_Default.NOT-EXPORTED.txt").exists() && saved.join("Chrome_Profile_1.NOT-EXPORTED.txt").exists());
        assert!(!loose.exists() && downloads.join("other.txt").exists());
        assert!(out.join("Downloads").join("other.txt").exists() && !out.join("Downloads").join("Chrome Passwords.csv").exists());
        assert!(!p.log.iter().any(|l| l.text.contains("s3cret")));

        // Left out of the backup by an exclusion: the loose file stays, with a warning.
        fs::write(&loose, text).unwrap();
        fs::remove_dir_all(&out).unwrap();
        spec.exclude_files = vec!["*.csv".into()];
        let p = run(spec);
        assert!(loose.exists() && p.log.iter().any(|l| l.level == Level::Warning && l.text.contains("is still there")), "{:#?}", p.log);
        let _ = fs::remove_dir_all(&base);
    }

    /// A OneDrive folder next to the Desktop it holds: nothing twice, empty folders kept. When it
    /// isn't chosen, its other files get a warning.
    #[test]
    fn onedrive_beside_its_personal_folders() {
        let base = std::env::temp_dir().join(format!("sh_onedrive_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (one, out) = (base.join("OneDrive"), base.join("out"));
        for d in ["Desktop/Empty", "Attachments", "Nothing/Here"] {
            fs::create_dir_all(one.join(d)).unwrap();
        }
        for f in ["Desktop/a.txt", "Attachments/b.txt", "desktop.ini", ".849C9593-D756-4E56-8D6E-42412F2A707B"] {
            fs::write(one.join(f), "x").unwrap();
        }
        let mut spec = spec_for(Mode::Backup, &one.join("Desktop"), &out.join("Desktop"));
        spec.not_chosen = vec![("Sam".into(), one.clone(), "Tick it.".into())];
        let warned = |p: &Progress| p.log.iter().filter(|l| l.level == Level::Warning && l.text.contains("Sam: 1 file(s)") && l.text.contains("b.txt")).count();
        assert_eq!(warned(&run_to_end(spec.clone())), 1);
        assert!(out.join("Desktop").join("Empty").is_dir());

        spec.tasks.push(Task { label: "o".into(), source: Source::Dir { path: one.clone(), patterns: None, junk: Junk::None, flat: false }, target: out.join("OneDrive") });
        spec.no_repeats = vec![1];
        let p = run_to_end(spec);
        assert_eq!((p.warnings, p.copied_files), (0, 4));
        assert!(out.join("OneDrive").join("Attachments").join("b.txt").is_file() && out.join("OneDrive").join("Nothing").join("Here").is_dir());
        assert!(!out.join("OneDrive").join("Desktop").exists());
        let _ = fs::remove_dir_all(&base);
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
        let mut ctx = test_ctx();
        let spec = spec_for(Mode::Backup, &base, &base.join("out"));
        let job = FileJob { src: base.join("gone.tmp"), dst: base.join("out").join("gone.tmp"), size: 5000, label_idx: 0, last_use: true };
        let mut policy = OnExists::Overwrite;
        copy_one(&spec, &mut ctx, &job, &mut policy);
        let p = ctx.p.lock().unwrap().clone();
        assert_eq!(p.failed_files, 0);
        assert!(p.failed.is_empty());
        assert_eq!(p.skipped_bytes, 5000);
        assert_eq!(p.errors, 0);
        let _ = fs::remove_dir_all(&base);
    }

    fn test_ctx() -> Ctx {
        let (tx, rx) = std::sync::mpsc::channel();
        drop(tx);
        Ctx {
            p: Arc::new(Mutex::new(Progress::default())),
            cancel: Arc::new(AtomicBool::new(false)),
            answers: rx,
            repaint: Box::new(|| {}),
            html: Vec::new(),
            last_error: None,
            last_os_error: None,
            timed_out: false,
            online_only: false,
            snapshots: HashMap::new(),
            closed_again: 0,
            part_counter: 0,
        }
    }

    fn rel_names(files: &[(PathBuf, PathBuf, u64)]) -> Vec<String> {
        let mut v: Vec<String> = files.iter().map(|f| f.1.to_string_lossy().replace('\\', "/")).collect();
        v.sort();
        v
    }

    /// Top-level only, folder names left out anywhere, and browsers' bookmarks only.
    #[test]
    fn walking_options() {
        let base = std::env::temp_dir().join(format!("sh_walk_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("a").join("node_modules")).unwrap();
        fs::create_dir_all(base.join("Default").join("Cache")).unwrap();
        fs::create_dir_all(base.join("prof").join("bookmarkbackups")).unwrap();
        fs::write(base.join("top.txt"), "1").unwrap();
        fs::write(base.join("a").join("keep.txt"), "1").unwrap();
        fs::write(base.join("a").join("node_modules").join("x.js"), "1").unwrap();
        fs::write(base.join("Default").join("Bookmarks"), "1").unwrap();
        fs::write(base.join("Default").join("History"), "1").unwrap();
        fs::write(base.join("prof").join("places.sqlite"), "1").unwrap();
        fs::write(base.join("prof").join("cookies.sqlite"), "1").unwrap();
        fs::write(base.join("prof").join("bookmarkbackups").join("b.jsonlz4"), "1").unwrap();
        let cancel = AtomicBool::new(false);
        let mut spec = spec_for(Mode::Backup, &base, &base);

        let mut flat = Vec::new();
        walk_depth(&base, Path::new(""), &spec, Junk::None, &None, true, &mut flat, &mut Vec::new(), &cancel);
        assert_eq!(rel_names(&flat), vec!["top.txt"]);

        spec.exclude_dir_names = vec!["node_*".into()];
        let mut files = Vec::new();
        walk(&base, Path::new(""), &spec, Junk::None, &None, &mut files, &cancel);
        let names = rel_names(&files);
        assert!(names.contains(&"a/keep.txt".to_string()));
        assert!(!names.iter().any(|n| n.contains("node_modules")));

        spec.bookmarks_only = true;
        let mut files = Vec::new();
        walk(&base, Path::new(""), &spec, Junk::Browser, &None, &mut files, &cancel);
        assert_eq!(rel_names(&files), vec!["Default/Bookmarks", "prof/bookmarkbackups/b.jsonlz4", "prof/places.sqlite"]);
        let _ = fs::remove_dir_all(&base);
    }

    /// Chat apps: caches, logs and temporary files stay behind, settings and databases don't.
    #[test]
    fn chat_app_junk_is_left_out() {
        let base = temp("chat");
        let keep = [
            "Zoom/data/Zoom.us.ini",
            "Zoom/data/busy.enc.db-journal",
            "Zoom/data/zoomus.enc.db",
            "discord/Local Storage/leveldb/000003.log",
            "discord/settings.json",
        ];
        let junk = [
            "Zoom/data/done.enc.db-journal",
            "Zoom/data/empty.enc.db-journal",
            "Zoom/data/zoomus.tmp.enc.db",
            "Zoom/data/zoomus.zmdb.default.noenc.rlock.db",
            "Zoom/data/zoomus.zmdb.default.noenc.rlock.db-journal",
            "Zoom/logs/zoom_feedback/conf/zoom_memlog_1",
            "discord/Cache/Cache_Data/data_0",
            "discord/Crashpad/reports/a.dmp",
            "discord/Local Storage/leveldb/LOG",
        ];
        for f in keep.iter().chain(&junk) {
            let p = base.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        let data = base.join("Zoom").join("data");
        fs::write(data.join("empty.enc.db-journal"), "").unwrap();
        fs::write(data.join("done.enc.db-journal"), [0u8; 512]).unwrap();
        // A change that was cut off: this journal is needed to repair the database.
        fs::write(data.join("busy.enc.db-journal"), [&[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7][..], &[0u8; 504]].concat()).unwrap();
        let cancel = AtomicBool::new(false);
        let mut spec = spec_for(Mode::Backup, &base, &base);
        let list = |spec: &JobSpec, junk: Junk| {
            let mut files = Vec::new();
            walk(&base, Path::new(""), spec, junk, &None, &mut files, &cancel);
            rel_names(&files)
        };
        let all = keep.len() + junk.len();
        assert_eq!(list(&spec, Junk::Chat).len(), all);
        spec.skip_browser_cache = true;
        assert_eq!(list(&spec, Junk::None).len(), all);
        assert_eq!(list(&spec, Junk::Chat), keep);
        let _ = fs::remove_dir_all(&base);
    }

    /// "Compare contents" catches a copy of the right size with different bytes.
    #[test]
    fn contents_are_compared() {
        let base = std::env::temp_dir().join(format!("sh_cmp_{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let (a, b, c) = (base.join("a"), base.join("b"), base.join("c"));
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&a, &data).unwrap();
        fs::write(&b, &data).unwrap();
        let mut other = data.clone();
        other[2_500_000] ^= 1;
        fs::write(&c, &other).unwrap();
        let mut spec = spec_for(Mode::Backup, &base, &base);
        assert!(copy_matches(&spec, &a, &c, 0)); // same size is enough by default
        spec.verify_contents = true;
        assert!(copy_matches(&spec, &a, &b, 0));
        assert!(!copy_matches(&spec, &a, &c, 0));
        let _ = fs::remove_dir_all(&base);
    }

    /// With a timeout set, files are copied on a watched thread through a temporary name.
    #[test]
    fn watched_copy_finishes_and_leaves_no_parts() {
        let base = std::env::temp_dir().join(format!("sh_watch_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        fs::write(base.join("src").join("big.bin"), vec![9u8; 3_000_000]).unwrap();
        fs::write(base.join("src").join("small.txt"), "hi").unwrap();
        let mut spec = spec_for(Mode::Backup, &base.join("src"), &base.join("dst"));
        spec.copy_timeout = 30;
        spec.verify_contents = true;
        let p = run_to_end(spec);
        assert_eq!(p.failed_files, 0);
        assert_eq!(fs::read(base.join("dst").join("big.bin")).unwrap().len(), 3_000_000);
        assert_eq!(fs::read_to_string(base.join("dst").join("small.txt")).unwrap(), "hi");
        let leftovers = fs::read_dir(base.join("dst")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("~safeharbor-")).count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn csv_reports_become_tables() {
        let csv = "\"DisplayName\",\"DisplayVersion\",\"Publisher\",\"InstallDate\"\r\n\"7-Zip 23.01 (x64)\",\"23.01\",\"Igor Pavlov\",\"20240105\"\r\n\"Say \"\"hi\"\", <b>\",\"1,2\",\"\",\"\"\r\n";
        let rows = parse_csv(csv);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2][0], "Say \"hi\", <b>");
        assert_eq!(rows[2][1], "1,2");
        let html = report_html(&PcInfo { name: "PC1".into(), windows: "Windows 11 Home".into(), ..Default::default() }, "Installed software", &["Name", "Version", "Publisher", "Installed on"], csv, Some(3));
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

    fn temp(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("sh_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    /// Cancelling (or failing) while a file is being replaced leaves the copy that was there.
    #[test]
    fn an_unfinished_copy_keeps_the_older_one() {
        let base = temp("keepold");
        let (src, dst) = (base.join("new.bin"), base.join("old.bin"));
        fs::write(&src, vec![1u8; 3_000_000]).unwrap();
        for timeout in [0, 30] {
            fs::write(&dst, "the good copy").unwrap();
            let mut spec = spec_for(Mode::Backup, &base, &base);
            spec.copy_timeout = timeout;
            let mut ctx = test_ctx();
            ctx.cancel.store(true, Ordering::Relaxed);
            let job = FileJob { src: src.clone(), dst: dst.clone(), size: 3_000_000, label_idx: 0, last_use: true };
            copy_one(&spec, &mut ctx, &job, &mut OnExists::Overwrite);
            // The watched copy may have finished before it saw the cancel; it's never half a file.
            let now = fs::read(&dst).unwrap();
            assert!(now == b"the good copy" || (timeout > 0 && now.len() == 3_000_000));
            assert_eq!(fs::read_dir(&base).unwrap().count(), 2);
        }
        let _ = fs::remove_dir_all(&base);
    }

    /// Backups from earlier days, kept inside a folder being backed up, aren't copied again.
    #[test]
    fn earlier_backups_are_left_out() {
        let docs = temp("earlier");
        let old = docs.join("Backups").join("2026-01-01").join("PC");
        let new = docs.join("Backups").join("2026-01-02").join("PC");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(INDEX_FILE), "{}").unwrap();
        fs::write(old.join("big.bin"), "old backup").unwrap();
        fs::write(docs.join("letter.txt"), "hi").unwrap();
        for location in [docs.join("Backups"), docs.clone()] {
            let mut spec = spec_for(Mode::Backup, &docs, &new.join("Documents"));
            spec.backup_root = Some(new.clone());
            spec.backup_location = Some(location);
            assert_eq!(run_to_end(spec).total_files, 1);
        }
        assert!(new.join("Documents").join("letter.txt").exists());
        let _ = fs::remove_dir_all(&docs);
    }

    /// One user moved to two accounts: both get the file, then the original is removed.
    #[test]
    fn moving_to_two_accounts_fills_both() {
        let base = temp("two");
        let src = base.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "hello").unwrap();
        let mut spec = spec_for(Mode::Transfer, &src, &base.join("one"));
        let mut second = spec.tasks[0].clone();
        second.target = base.join("two");
        spec.tasks.push(second);
        spec.remove_source = true;
        run_to_end(spec);
        assert!(base.join("one").join("a.txt").exists());
        assert!(base.join("two").join("a.txt").exists());
        assert!(!src.join("a.txt").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn replacing_files_needs_only_the_difference() {
        let base = temp("space");
        fs::write(base.join("there"), vec![0u8; 900]).unwrap();
        let job = |name: &str| FileJob { src: base.join("x"), dst: base.join(name), size: 1000, label_idx: 0, last_use: true };
        let jobs = [job("there"), job("missing")];
        assert_eq!(space_needed(&jobs, OnExists::Overwrite), 1100);
        assert_eq!(space_needed(&jobs, OnExists::Skip), 1000);
        assert_eq!(space_needed(&jobs, OnExists::KeepBoth), 2000);
        let _ = fs::remove_dir_all(&base);
    }

    /// A folder that can't be read is reported, and a purge keeps what was saved from it before.
    #[cfg(unix)]
    #[test]
    fn unreadable_folders_are_reported_and_not_purged() {
        use std::os::unix::fs::PermissionsExt;
        let base = temp("denied");
        let (src, dst) = (base.join("s"), base.join("d"));
        let locked = src.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::create_dir_all(dst.join("locked")).unwrap();
        fs::write(dst.join("locked").join("saved.txt"), "from last time").unwrap();
        fs::write(dst.join("stale.txt"), "gone from the source").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // The administrator (root) can read it anyway: nothing to test then.
        if fs::read_dir(&locked).is_err() {
            let mut spec = spec_for(Mode::Backup, &src, &dst);
            spec.purge = true;
            let p = run_to_end(spec);
            assert!(p.log.iter().any(|l| l.level == Level::Warning && l.text.contains("Could not read the folder")));
            assert!(dst.join("locked").join("saved.txt").exists());
            assert!(!dst.join("stale.txt").exists());
        }
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    /// A database put back over another one doesn't get that one's journal.
    #[test]
    fn old_journals_go_with_their_database() {
        let base = temp("journal");
        let (src, dst) = (base.join("s"), base.join("d"));
        for (dir, name) in [(&src, "History"), (&src, "Cookies"), (&src, "Cookies-journal"), (&dst, "History"), (&dst, "History-journal"), (&dst, "History-wal"), (&dst, "Cookies"), (&dst, "Cookies-journal"), (&dst, "Other-journal")] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), format!("{}", dir.display())).unwrap();
        }
        assert_eq!(run_to_end(spec_for(Mode::Restore, &src, &dst)).failed_files, 0);
        assert!(!dst.join("History-journal").exists() && !dst.join("History-wal").exists());
        assert_eq!(fs::read(dst.join("Cookies-journal")).unwrap(), fs::read(src.join("Cookies-journal")).unwrap());
        assert!(dst.join("Other-journal").exists());
        let _ = fs::remove_dir_all(&base);
    }

    /// Edge's files can't be replaced while it's open, and can once it's closed. Closes this PC's Edge, so it only runs when asked for.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn edge_files_are_replaced_once_it_is_closed() {
        let base = temp("edge");
        let profile = PathBuf::from(std::env::var("USERPROFILE").unwrap());
        let data = profile.join("AppData\\Local\\Microsoft\\Edge\\User Data");
        let edge = "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe";
        let open = || {
            std::process::Command::new(edge).args(["--no-first-run", "about:blank"]).spawn().unwrap();
            std::thread::sleep(Duration::from_secs(15));
        };
        open();
        let src = base.join("Edge");
        for name in ["Web Data", "History", "Top Sites", "Bookmarks"] {
            fs::create_dir_all(src.join("Default")).unwrap();
            fs::write(src.join("Default").join(name), "from the backup").unwrap();
        }
        let mut spec = spec_for(Mode::Restore, &src, &data);
        spec.in_use = vec![InUse { item: "Edge".into(), profile: Some(profile) }];
        let found = programs::find(&spec.in_use);
        println!("open: {found:?}");
        assert_eq!(found.len(), 1);

        let p = run_to_end(spec.clone());
        for l in &p.log {
            println!("{:?} {}", l.level, l.text);
        }
        assert!(p.failed_files > 0 && p.log.iter().any(|l| l.text.contains("os error 5")));

        // The same after "Retry failed", now closing it.
        spec.close_programs = true;
        let retry = retry_spec(&spec, &p.failed);
        assert!(retry.close_programs && !retry.in_use.is_empty());
        let p = run_to_end(retry);
        for l in &p.log {
            println!("{:?} {}", l.level, l.text);
        }
        assert_eq!((p.failed_files, p.warnings, p.errors), (0, 0, 0));
        assert!(programs::find(&spec.in_use).is_empty());

        // And a whole restore with it open again.
        open();
        assert_eq!(run_to_end(spec).failed_files, 0);
        assert_eq!(fs::read_to_string(data.join("Default").join("Web Data")).unwrap(), "from the backup");
        let _ = fs::remove_dir_all(&base);
    }

    /// Hidden system files (desktop.ini) can be backed up over an earlier copy and stay hidden.
    #[cfg(windows)]
    #[test]
    fn hidden_files_are_replaced_and_stay_hidden() {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let base = temp("hidden");
        let (src, dst) = (base.join("s"), base.join("d"));
        fs::create_dir_all(&src).unwrap();
        for (name, size) in [("small.ini", 100usize), ("large.ini", 5000)] {
            let mut f = fs::OpenOptions::new().write(true).create(true).attributes(0x6).open(src.join(name)).unwrap();
            f.write_all(&vec![1u8; size]).unwrap();
        }
        for _ in 0..2 {
            assert_eq!(run_to_end(spec_for(Mode::Backup, &src, &dst)).failed_files, 0);
        }
        for name in ["small.ini", "large.ini"] {
            let attributes = |dir: &Path| fs::metadata(dir.join(name)).unwrap().file_attributes() & 0x6;
            assert_eq!(attributes(&dst), attributes(&src), "{name}");
        }
        let _ = fs::remove_dir_all(&base);
    }
}
