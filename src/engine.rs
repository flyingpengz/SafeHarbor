//! The backup and restore engine.
//!
//! A backup stores each file under a path that records where it came from:
//! `C:\Users\Ann\file.txt` is stored as `C/Users/Ann/file.txt`, and
//! `\\server\share\x` as `UNC/server/share/x`. That lets restore put files
//! back where they were, or anywhere else. Every backup carries a
//! `safeharbor-manifest.json` with each file's size, date and SHA-256, which
//! restore uses to verify what it writes.

use crate::config::{expand_path, validate_job_name, ArchiveFormat, ConflictPolicy, Job, APP_NAME, VERSION};
use crate::presets;
use anyhow::{bail, Context, Result};
use chrono::{Datelike, Local, Timelike};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

pub const MANIFEST_NAME: &str = "safeharbor-manifest.json";
const STAMP_FORMAT: &str = "%Y-%m-%d_%H%M%S";

#[derive(Debug, Clone)]
pub enum Progress {
    Message(String),
    Warning(String),
    Planned { files: usize, bytes: u64 },
    File { index: usize, total: usize, path: String },
    Bytes { done: u64, total: u64 },
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub output: PathBuf,
    pub seconds: f64,
    pub cancelled: bool,
}

impl Summary {
    pub fn describe(&self) -> String {
        let state = if self.cancelled { "Cancelled" } else { "Finished" };
        format!(
            "{state}: {} copied ({}), {} skipped, {} failed in {:.1}s. Location: {}",
            self.copied,
            human_bytes(self.bytes),
            self.skipped,
            self.failed,
            self.seconds,
            self.output.display()
        )
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Manifest {
    pub app: String,
    pub version: String,
    pub job: String,
    pub created: String,
    pub entries: Vec<ManifestEntry>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ManifestEntry {
    /// Path inside the backup, `/`-separated.
    pub path: String,
    /// Where the file was backed up from.
    pub source: String,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: u64,
    pub sha256: String,
}

pub fn human_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// Sends progress events, throttling the byte counter.
struct Reporter<'a> {
    f: &'a mut dyn FnMut(Progress),
    done: u64,
    total: u64,
    last: u64,
}

impl<'a> Reporter<'a> {
    fn new(f: &'a mut dyn FnMut(Progress)) -> Self {
        Reporter { f, done: 0, total: 0, last: 0 }
    }
    fn msg(&mut self, s: impl Into<String>) {
        let s = s.into();
        log::info!("{s}");
        (self.f)(Progress::Message(s));
    }
    fn warn(&mut self, s: impl Into<String>) {
        let s = s.into();
        log::warn!("{s}");
        (self.f)(Progress::Warning(s));
    }
    fn planned(&mut self, files: usize, bytes: u64) {
        self.total = bytes;
        (self.f)(Progress::Planned { files, bytes });
    }
    fn file(&mut self, index: usize, total: usize, path: &Path) {
        (self.f)(Progress::File { index, total, path: path.display().to_string() });
    }
    fn bytes(&mut self, n: u64) {
        self.done += n;
        if self.done - self.last >= 4 * 1024 * 1024 || self.done >= self.total {
            self.last = self.done;
            (self.f)(Progress::Bytes { done: self.done, total: self.total });
        }
    }
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// Copies `r` to `w`, returning the byte count and SHA-256.
fn copy_hashing<R: Read, W: Write>(
    mut r: R,
    w: &mut W,
    cancel: &AtomicBool,
    rep: &mut Reporter,
) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        if cancelled(cancel) {
            return Err(io::Error::new(io::ErrorKind::Other, "cancelled"));
        }
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        w.write_all(&buf[..n])?;
        total += n as u64;
        rep.bytes(n as u64);
    }
    Ok((total, to_hex(&hasher.finalize())))
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The `/`-separated path a file is stored under. `None` for paths that
/// can't be represented (relative paths with `..`, device paths).
pub fn archive_rel(path: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                    parts.push((d as char).to_ascii_uppercase().to_string())
                }
                Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                    parts.push("UNC".into());
                    parts.push(server.to_string_lossy().into_owned());
                    parts.push(share.to_string_lossy().into_owned());
                }
                _ => return None,
            },
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => return None,
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Splits a stored path, refusing anything that could escape the target.
fn safe_parts(rel: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    let bad = parts.is_empty()
        || parts
            .iter()
            .any(|p| *p == "." || *p == ".." || p.contains(':') || p.contains('\\'));
    (!bad).then_some(parts)
}

/// Where a stored file originally lived.
pub fn original_location(rel: &str) -> Option<PathBuf> {
    let parts = safe_parts(rel)?;
    let (mut base, rest) = match parts.as_slice() {
        [d, rest @ ..] if d.len() == 1 && d.chars().all(|c| c.is_ascii_alphabetic()) => {
            (PathBuf::from(format!("{d}:\\")), rest)
        }
        ["UNC", server, share, rest @ ..] => (PathBuf::from(format!(r"\\{server}\{share}\")), rest),
        _ => return None,
    };
    if rest.is_empty() {
        return None;
    }
    for r in rest {
        base.push(r);
    }
    Some(base)
}

fn join_rel(base: &Path, rel: &str) -> Option<PathBuf> {
    let parts = safe_parts(rel)?;
    Some(parts.iter().fold(base.to_path_buf(), |p, part| p.join(part)))
}

fn build_excludes(patterns: &[String]) -> Result<GlobSet> {
    let mut b = GlobSetBuilder::new();
    for p in patterns.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let glob = GlobBuilder::new(p)
            .case_insensitive(true)
            .literal_separator(false)
            .build()
            .with_context(|| format!("the exclusion pattern '{p}' is not valid"))?;
        b.add(glob);
    }
    Ok(b.build()?)
}

fn is_excluded(set: &GlobSet, path: &Path) -> bool {
    if set.is_empty() {
        return false;
    }
    let full = path.to_string_lossy().replace('\\', "/");
    set.is_match(full.as_str())
        || path
            .file_name()
            .map(|n| set.is_match(n.to_string_lossy().as_ref()))
            .unwrap_or(false)
}

struct PlanItem {
    source: PathBuf,
    rel: String,
    size: u64,
    modified: SystemTime,
}

/// Lists every file the job will back up.
fn plan(job: &Job, skip_under: &Path, rep: &mut Reporter, cancel: &AtomicBool) -> Result<Vec<PlanItem>> {
    let mut patterns = job.exclusions.clone();
    let mut roots: Vec<(PathBuf, bool)> = job
        .sources
        .iter()
        .map(|s| (expand_path(&s.path, job.source_drive.as_deref()), s.recursive))
        .collect();
    for id in &job.presets {
        let over = job.preset_overrides.get(id).map(|s| s.as_str());
        match presets::resolve(id, over) {
            Some(r) => {
                roots.extend(r.paths.into_iter().map(|p| (p, true)));
                patterns.extend(r.excludes);
            }
            None => rep.warn(format!("Unknown preset '{id}', skipping it")),
        }
    }
    if roots.is_empty() {
        bail!("the job '{}' has nothing to back up: add files, folders or presets", job.name);
    }
    let excludes = build_excludes(&patterns)?;
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut items = Vec::new();
    let mut add = |path: &Path, meta: &fs::Metadata, rep: &mut Reporter| {
        if !seen.insert(path.to_path_buf()) {
            return;
        }
        match archive_rel(path) {
            Some(rel) => items.push(PlanItem {
                source: path.to_path_buf(),
                rel,
                size: meta.len(),
                modified: meta.modified().unwrap_or(UNIX_EPOCH),
            }),
            None => rep.warn(format!("Can't store {}, skipping it", path.display())),
        }
    };

    for (root, recursive) in roots {
        if cancelled(cancel) {
            break;
        }
        let meta = match fs::metadata(&root) {
            Ok(m) => m,
            Err(e) => {
                rep.warn(format!("Skipping {}: {e}", root.display()));
                continue;
            }
        };
        if meta.is_file() {
            add(&root, &meta, rep);
            continue;
        }
        rep.msg(format!("Scanning {}", root.display()));
        let mut walker = WalkDir::new(&root).follow_links(false);
        if !recursive {
            walker = walker.max_depth(1);
        }
        let mut it = walker.into_iter();
        while let Some(next) = it.next() {
            if cancelled(cancel) {
                break;
            }
            let entry = match next {
                Ok(e) => e,
                Err(e) => {
                    rep.warn(format!("Can't read {e}"));
                    continue;
                }
            };
            let path = entry.path();
            let is_dir = entry.file_type().is_dir();
            let inside_dest = !skip_under.as_os_str().is_empty() && path.starts_with(skip_under);
            if inside_dest || is_excluded(&excludes, path) {
                if is_dir {
                    it.skip_current_dir();
                }
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            match entry.metadata() {
                Ok(m) => add(path, &m, rep),
                Err(e) => rep.warn(format!("Can't read {}: {e}", path.display())),
            }
        }
    }
    Ok(items)
}

fn backup_stem(job: &Job, now: chrono::DateTime<Local>) -> String {
    if job.timestamped {
        format!("{}_{}", job.name, now.format(STAMP_FORMAT))
    } else {
        job.name.clone()
    }
}

/// Runs a backup job.
pub fn run_backup(job: &Job, progress: &mut dyn FnMut(Progress), cancel: &AtomicBool) -> Result<Summary> {
    validate_job_name(&job.name)?;
    if job.destination.trim().is_empty() {
        bail!("the job '{}' has no destination folder", job.name);
    }
    let start = Instant::now();
    let now = Local::now();
    let mut rep = Reporter::new(progress);
    let dest_base = expand_path(&job.destination, job.source_drive.as_deref());
    rep.msg(format!("Starting backup '{}' to {}", job.name, dest_base.display()));

    let items = plan(job, &dest_base, &mut rep, cancel)?;
    let total: u64 = items.iter().map(|i| i.size).sum();
    rep.msg(format!("{} files to back up ({})", items.len(), human_bytes(total)));
    rep.planned(items.len(), total);

    fs::create_dir_all(&dest_base).with_context(|| format!("creating {}", dest_base.display()))?;
    let stem = backup_stem(job, now);
    let mut summary = Summary::default();
    let manifest = Manifest {
        app: APP_NAME.into(),
        version: VERSION.into(),
        job: job.name.clone(),
        created: now.to_rfc3339(),
        entries: Vec::new(),
    };
    match job.format {
        ArchiveFormat::Folder => {
            summary.output = dest_base.join(&stem);
            backup_to_folder(job, &items, &summary.output.clone(), manifest, &mut rep, cancel, &mut summary)?;
        }
        ArchiveFormat::Zip => {
            summary.output = dest_base.join(format!("{stem}.zip"));
            backup_to_zip(&items, &summary.output.clone(), manifest, &mut rep, cancel, &mut summary)?;
        }
    }
    if cancelled(cancel) {
        summary.cancelled = true;
    }
    if job.timestamped && job.keep_last > 0 && !summary.cancelled {
        purge_old(job, &dest_base, &mut rep);
    }
    summary.seconds = start.elapsed().as_secs_f64();
    rep.msg(summary.describe());
    Ok(summary)
}

fn tmp_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".safeharbor-tmp");
    target.with_file_name(name)
}

/// Writes `reader` to `target` through a temporary file, then sets its date.
fn write_file<R: Read>(
    reader: R,
    target: &Path,
    modified: Option<SystemTime>,
    expected_sha: Option<&str>,
    cancel: &AtomicBool,
    rep: &mut Reporter,
) -> Result<(u64, String)> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let tmp = tmp_path(target);
    let result = (|| -> Result<(u64, String)> {
        let mut out = BufWriter::new(File::create(&tmp)?);
        let (size, sha) = copy_hashing(reader, &mut out, cancel, rep)?;
        let file = out.into_inner().map_err(|e| e.into_error())?;
        if let Some(expected) = expected_sha {
            if !expected.eq_ignore_ascii_case(&sha) {
                bail!("the restored data doesn't match its checksum");
            }
        }
        if let Some(t) = modified {
            file.set_modified(t)?;
        }
        drop(file);
        fs::rename(&tmp, target)?;
        Ok((size, sha))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Applies the conflict policy. Returns the path to write, or `None` to skip.
fn resolve_conflict(target: PathBuf, policy: ConflictPolicy, incoming: Option<SystemTime>) -> Option<PathBuf> {
    if !target.exists() {
        return Some(target);
    }
    match policy {
        ConflictPolicy::Overwrite => Some(target),
        ConflictPolicy::Skip => None,
        ConflictPolicy::KeepNewest => {
            let existing = fs::metadata(&target).and_then(|m| m.modified()).ok();
            match (incoming, existing) {
                (Some(new), Some(old)) if new <= old => None,
                _ => Some(target),
            }
        }
        ConflictPolicy::KeepBoth => Some(unique_path(&target)),
    }
}

/// `name (2).ext`, `name (3).ext`...
fn unique_path(target: &Path) -> PathBuf {
    let stem = target.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| target.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("a free name exists")
}

fn backup_to_folder(
    job: &Job,
    items: &[PlanItem],
    out: &Path,
    mut manifest: Manifest,
    rep: &mut Reporter,
    cancel: &AtomicBool,
    summary: &mut Summary,
) -> Result<()> {
    fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let mut dirs: HashMap<PathBuf, PathBuf> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        if cancelled(cancel) {
            break;
        }
        rep.file(i + 1, items.len(), &item.source);
        let Some(target) = join_rel(out, &item.rel) else {
            summary.failed += 1;
            rep.warn(format!("Can't store {}", item.source.display()));
            continue;
        };
        let Some(target) = resolve_conflict(target, job.conflict, Some(item.modified)) else {
            summary.skipped += 1;
            rep.bytes(item.size);
            continue;
        };
        let copied = File::open(&item.source)
            .map_err(anyhow::Error::from)
            .and_then(|f| write_file(BufReader::new(f), &target, Some(item.modified), None, cancel, rep));
        match copied {
            Ok((size, sha)) => {
                summary.copied += 1;
                summary.bytes += size;
                if let (Some(t), Some(s)) = (target.parent(), item.source.parent()) {
                    dirs.entry(t.to_path_buf()).or_insert_with(|| s.to_path_buf());
                }
                let rel = target
                    .strip_prefix(out)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| item.rel.clone());
                manifest.entries.push(ManifestEntry {
                    path: rel,
                    source: item.source.display().to_string(),
                    size,
                    modified: unix_secs(item.modified),
                    sha256: sha,
                });
            }
            Err(_) if cancelled(cancel) => break,
            Err(e) => {
                summary.failed += 1;
                rep.warn(format!("Couldn't copy {}: {e:#}", item.source.display()));
            }
        }
    }
    let manifest_path = out.join(MANIFEST_NAME);
    let text = serde_json::to_vec_pretty(&manifest)?;
    fs::write(&manifest_path, text).with_context(|| format!("writing {}", manifest_path.display()))?;
    if job.keep_folder_dates {
        let mut list: Vec<(PathBuf, PathBuf)> = dirs.into_iter().collect();
        list.sort_by_key(|(t, _)| std::cmp::Reverse(t.components().count()));
        for (target, source) in list {
            if let Ok(t) = fs::metadata(&source).and_then(|m| m.modified()) {
                if let Err(e) = set_dir_mtime(&target, t) {
                    log::warn!("Couldn't set the date of {}: {e}", target.display());
                }
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn set_dir_mtime(dir: &Path, t: SystemTime) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    let f = fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)?;
    f.set_modified(t)
}

#[cfg(not(windows))]
fn set_dir_mtime(_dir: &Path, _t: SystemTime) -> io::Result<()> {
    Ok(())
}

fn zip_time(t: SystemTime) -> Option<zip::DateTime> {
    let dt: chrono::DateTime<Local> = t.into();
    zip::DateTime::from_date_and_time(
        u16::try_from(dt.year()).ok()?,
        dt.month() as u8,
        dt.day() as u8,
        dt.hour() as u8,
        dt.minute() as u8,
        dt.second() as u8,
    )
    .ok()
}

fn backup_to_zip(
    items: &[PlanItem],
    out: &Path,
    mut manifest: Manifest,
    rep: &mut Reporter,
    cancel: &AtomicBool,
    summary: &mut Summary,
) -> Result<()> {
    let tmp = tmp_path(out);
    let result = (|| -> Result<()> {
        let file = File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        let mut zip = zip::ZipWriter::new(BufWriter::new(file));
        for (i, item) in items.iter().enumerate() {
            if cancelled(cancel) {
                break;
            }
            rep.file(i + 1, items.len(), &item.source);
            let src = match File::open(&item.source) {
                Ok(f) => f,
                Err(e) => {
                    summary.failed += 1;
                    rep.warn(format!("Couldn't open {}: {e}", item.source.display()));
                    rep.bytes(item.size);
                    continue;
                }
            };
            let mut opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .large_file(item.size >= u32::MAX as u64);
            if let Some(dt) = zip_time(item.modified) {
                opts = opts.last_modified_time(dt);
            }
            zip.start_file(item.rel.as_str(), opts)?;
            match copy_hashing(BufReader::new(src), &mut zip, cancel, rep) {
                Ok((size, sha)) => {
                    summary.copied += 1;
                    summary.bytes += size;
                    manifest.entries.push(ManifestEntry {
                        path: item.rel.clone(),
                        source: item.source.display().to_string(),
                        size,
                        modified: unix_secs(item.modified),
                        sha256: sha,
                    });
                }
                Err(e) => {
                    zip.abort_file()?;
                    if cancelled(cancel) {
                        break;
                    }
                    summary.failed += 1;
                    rep.warn(format!("Couldn't read {}: {e}", item.source.display()));
                }
            }
        }
        if cancelled(cancel) {
            bail!("cancelled");
        }
        zip.start_file(MANIFEST_NAME, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated))?;
        serde_json::to_writer_pretty(&mut zip, &manifest)?;
        let writer = zip.finish()?;
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            fs::rename(&tmp, out).with_context(|| format!("saving {}", out.display()))?;
            Ok(())
        }
        Err(_) if cancelled(cancel) => {
            let _ = fs::remove_file(&tmp);
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// A backup a job has made.
#[derive(Debug, Clone)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub timestamped: bool,
    pub size: u64,
}

/// The backups a job has written to its destination, oldest first.
pub fn list_backups(job: &Job) -> Vec<BackupInfo> {
    let base = expand_path(&job.destination, job.source_drive.as_deref());
    let Ok(rd) = fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut out: Vec<BackupInfo> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_zip = name.to_ascii_lowercase().ends_with(".zip");
            let stem = if is_zip { &name[..name.len() - 4] } else { name.as_str() };
            let meta = e.metadata().ok()?;
            if is_zip != meta.is_file() {
                return None;
            }
            let timestamped = stem
                .strip_prefix(job.name.as_str())
                .and_then(|r| r.strip_prefix('_'))
                .map(|r| chrono::NaiveDateTime::parse_from_str(r, STAMP_FORMAT).is_ok())
                .unwrap_or(false);
            if !timestamped && !stem.eq_ignore_ascii_case(&job.name) {
                return None;
            }
            Some(BackupInfo { path: e.path(), timestamped, size: if is_zip { meta.len() } else { 0 } })
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Removes the oldest timestamped backups beyond `keep_last`.
fn purge_old(job: &Job, base: &Path, rep: &mut Reporter) {
    let mut olds: Vec<BackupInfo> = list_backups(job).into_iter().filter(|b| b.timestamped).collect();
    let keep = job.keep_last as usize;
    if olds.len() <= keep {
        return;
    }
    let remove = olds.len() - keep;
    for b in olds.drain(..remove) {
        if !b.path.starts_with(base) {
            continue;
        }
        let res = if b.path.is_dir() { fs::remove_dir_all(&b.path) } else { fs::remove_file(&b.path) };
        match res {
            Ok(()) => rep.msg(format!("Removed old backup {}", b.path.display())),
            Err(e) => rep.warn(format!("Couldn't remove old backup {}: {e}", b.path.display())),
        }
    }
}

/// Restores a backup (a `.zip` or a folder) to where it came from, or under
/// `target` when given.
pub fn run_restore(
    backup: &Path,
    target: Option<&Path>,
    conflict: ConflictPolicy,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<Summary> {
    let start = Instant::now();
    let mut rep = Reporter::new(progress);
    let mut summary = Summary {
        output: target.map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("original locations")),
        ..Default::default()
    };
    rep.msg(format!("Restoring {} to {}", backup.display(), summary.output.display()));
    let meta = fs::metadata(backup).with_context(|| format!("opening {}", backup.display()))?;
    if meta.is_dir() {
        restore_folder(backup, target, conflict, &mut rep, cancel, &mut summary)?;
    } else {
        restore_zip(backup, target, conflict, &mut rep, cancel, &mut summary)?;
    }
    summary.cancelled = cancelled(cancel);
    summary.seconds = start.elapsed().as_secs_f64();
    rep.msg(summary.describe());
    Ok(summary)
}

fn manifest_map(m: Option<Manifest>) -> HashMap<String, ManifestEntry> {
    m.map(|m| m.entries.into_iter().map(|e| (e.path.clone(), e)).collect())
        .unwrap_or_default()
}

fn restore_destination(rel: &str, target: Option<&Path>) -> Option<PathBuf> {
    match target {
        Some(t) => join_rel(t, rel),
        None => original_location(rel),
    }
}

fn restore_one<R: Read>(
    reader: R,
    rel: &str,
    size: u64,
    target: Option<&Path>,
    conflict: ConflictPolicy,
    entries: &HashMap<String, ManifestEntry>,
    rep: &mut Reporter,
    cancel: &AtomicBool,
    summary: &mut Summary,
) {
    let entry = entries.get(rel);
    let modified = entry.map(|e| UNIX_EPOCH + Duration::from_secs(e.modified));
    let Some(dest) = restore_destination(rel, target) else {
        summary.failed += 1;
        rep.warn(format!("Skipping '{rel}': it has no usable location"));
        rep.bytes(size);
        return;
    };
    let Some(dest) = resolve_conflict(dest, conflict, modified) else {
        summary.skipped += 1;
        rep.bytes(size);
        return;
    };
    match write_file(reader, &dest, modified, entry.map(|e| e.sha256.as_str()), cancel, rep) {
        Ok((n, _)) => {
            summary.copied += 1;
            summary.bytes += n;
        }
        Err(_) if cancelled(cancel) => {}
        Err(e) => {
            summary.failed += 1;
            rep.warn(format!("Couldn't restore {}: {e:#}", dest.display()));
        }
    }
}

fn restore_zip(
    backup: &Path,
    target: Option<&Path>,
    conflict: ConflictPolicy,
    rep: &mut Reporter,
    cancel: &AtomicBool,
    summary: &mut Summary,
) -> Result<()> {
    let file = File::open(backup).with_context(|| format!("opening {}", backup.display()))?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file)).context("this file isn't a readable zip archive")?;
    let manifest: Option<Manifest> = match archive.by_name(MANIFEST_NAME) {
        Ok(f) => serde_json::from_reader(f).ok(),
        Err(_) => None,
    };
    if manifest.is_none() {
        rep.warn("This backup has no SafeHarbor manifest; files won't be verified");
    }
    let entries = manifest_map(manifest);
    let total_files = archive.len();
    rep.planned(total_files, entries.values().map(|e| e.size).sum());
    for i in 0..total_files {
        if cancelled(cancel) {
            break;
        }
        let f = archive.by_index(i)?;
        if f.is_dir() || f.name() == MANIFEST_NAME {
            continue;
        }
        let rel = f.name().to_string();
        if f.enclosed_name().is_none() {
            summary.failed += 1;
            rep.warn(format!("Skipping unsafe entry '{rel}'"));
            continue;
        }
        rep.file(i + 1, total_files, Path::new(&rel));
        let size = f.size();
        restore_one(f, &rel, size, target, conflict, &entries, rep, cancel, summary);
    }
    Ok(())
}

fn restore_folder(
    backup: &Path,
    target: Option<&Path>,
    conflict: ConflictPolicy,
    rep: &mut Reporter,
    cancel: &AtomicBool,
    summary: &mut Summary,
) -> Result<()> {
    let manifest: Option<Manifest> = fs::read(backup.join(MANIFEST_NAME))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    if manifest.is_none() {
        rep.warn("This backup has no SafeHarbor manifest; files won't be verified");
    }
    let entries = manifest_map(manifest);
    let files: Vec<walkdir::DirEntry> = WalkDir::new(backup)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    rep.planned(files.len(), files.iter().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum());
    for (i, e) in files.iter().enumerate() {
        if cancelled(cancel) {
            break;
        }
        let Ok(relp) = e.path().strip_prefix(backup) else { continue };
        let rel = relp.to_string_lossy().replace('\\', "/");
        if rel == MANIFEST_NAME || rel.ends_with(".safeharbor-tmp") {
            continue;
        }
        rep.file(i + 1, files.len(), e.path());
        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
        match File::open(e.path()) {
            Ok(f) => restore_one(BufReader::new(f), &rel, size, target, conflict, &entries, rep, cancel, summary),
            Err(err) => {
                summary.failed += 1;
                rep.warn(format!("Couldn't open {}: {err}", e.path().display()));
            }
        }
    }
    Ok(())
}
