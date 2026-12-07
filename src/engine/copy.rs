//! Folder-mirror backup: walk each source and copy its files under the destination,
//! preserving the tree, applying exclusions and the conflict policy.

use anyhow::Result;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::config::{Job, OnConflict};
use crate::engine::{Progress, Source, Stats};
use crate::exclusions::Exclusions;
use crate::logging::RunLog;

/// Where a source's files are stored inside the destination: `<dest>\<source-folder-name>\...`.
fn dest_root_for(source: &Source, dest: &Path) -> PathBuf {
    let name = source
        .path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| source.path.as_os_str().to_os_string());
    dest.join(name)
}

/// Pre-count files and bytes so progress has a denominator.
fn tally(sources: &[Source], exclusions: &Exclusions) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    for s in sources {
        if s.path.is_file() {
            if !exclusions.is_excluded(&s.path) {
                files += 1;
                bytes += s.path.metadata().map(|m| m.len()).unwrap_or(0);
            }
            continue;
        }
        let walker = WalkDir::new(&s.path).max_depth(if s.recurse { usize::MAX } else { 1 });
        for e in walker.into_iter().filter_map(|e| e.ok()) {
            if e.file_type().is_file() && !exclusions.is_excluded(e.path()) {
                files += 1;
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (files, bytes)
}

pub fn backup_to_folder(
    sources: &[Source],
    dest: &Path,
    exclusions: &Exclusions,
    job: &Job,
    log: &RunLog,
    progress: &mut Progress<'_>,
) -> Result<Stats> {
    std::fs::create_dir_all(dest)?;
    let (files_total, bytes_total) = tally(sources, exclusions);
    let mut stats = Stats {
        files_total,
        bytes_total,
        ..Default::default()
    };
    log.info(format!(
        "{files_total} files, {} to copy",
        crate::util::human_bytes(bytes_total)
    ));

    for s in sources {
        let root = dest_root_for(s, dest);
        if s.path.is_file() {
            if exclusions.is_excluded(&s.path) {
                continue;
            }
            copy_one(&s.path, dest, job, log, &mut stats, progress);
            continue;
        }
        let depth = if s.recurse { usize::MAX } else { 1 };
        for entry in WalkDir::new(&s.path).max_depth(depth).into_iter().filter_map(|e| e.ok()) {
            let p = entry.path();
            if exclusions.is_excluded(p) {
                continue;
            }
            let rel = match p.strip_prefix(&s.path) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let target = root.join(rel);
            if entry.file_type().is_dir() {
                let _ = std::fs::create_dir_all(&target);
                if job.keep_folder_dates {
                    copy_dir_time(p, &target);
                }
            } else if entry.file_type().is_file() {
                copy_file_into(p, &target, job, log, &mut stats, progress);
            }
        }
    }
    log.info(format!(
        "done: {} copied, {} failed",
        stats.files_copied, stats.files_failed
    ));
    Ok(stats)
}

/// Copy a single top-level file directly under dest (keeps just the file name).
fn copy_one(
    src: &Path,
    dest: &Path,
    job: &Job,
    log: &RunLog,
    stats: &mut Stats,
    progress: &mut Progress<'_>,
) {
    let target = dest.join(src.file_name().unwrap_or_default());
    copy_file_into(src, &target, job, log, stats, progress);
}

fn copy_file_into(
    src: &Path,
    target: &Path,
    job: &Job,
    log: &RunLog,
    stats: &mut Stats,
    progress: &mut Progress<'_>,
) {
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let final_target = match resolve_conflict(src, target, job.on_conflict) {
        ConflictOutcome::Write(p) => p,
        ConflictOutcome::Skip => {
            log.info(format!("skip (exists): {}", target.display()));
            return;
        }
    };
    match std::fs::copy(src, &final_target) {
        Ok(n) => {
            stats.files_copied += 1;
            stats.bytes_copied += n;
            progress(src, stats.files_copied, stats.files_total, stats.bytes_copied, stats.bytes_total);
        }
        Err(e) => {
            stats.files_failed += 1;
            log.error(format!("failed to copy {}: {e}", src.display()));
        }
    }
}

enum ConflictOutcome {
    Write(PathBuf),
    Skip,
}

fn resolve_conflict(src: &Path, target: &Path, policy: OnConflict) -> ConflictOutcome {
    if !target.exists() {
        return ConflictOutcome::Write(target.to_path_buf());
    }
    match policy {
        OnConflict::Overwrite => ConflictOutcome::Write(target.to_path_buf()),
        OnConflict::Skip => ConflictOutcome::Skip,
        OnConflict::KeepNewest => {
            let newer = mtime(src) > mtime(target);
            if newer {
                ConflictOutcome::Write(target.to_path_buf())
            } else {
                ConflictOutcome::Skip
            }
        }
        OnConflict::KeepBoth => ConflictOutcome::Write(unique_name(target)),
    }
}

fn mtime(p: &Path) -> std::time::SystemTime {
    p.metadata()
        .and_then(|m| m.modified())
        .unwrap_or(std::time::UNIX_EPOCH)
}

/// `name.ext` -> `name (1).ext`, `name (2).ext`, ... until free.
fn unique_name(target: &Path) -> PathBuf {
    let stem = target.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = target.extension().map(|s| s.to_string_lossy().to_string());
    let parent = target.parent().unwrap_or(Path::new("."));
    for n in 1..100_000 {
        let name = match &ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let cand = parent.join(name);
        if !cand.exists() {
            return cand;
        }
    }
    target.to_path_buf()
}

fn copy_dir_time(src: &Path, dst: &Path) {
    if let Ok(meta) = src.metadata() {
        if let Ok(mtime) = meta.modified() {
            let _ = filetime_set(dst, mtime);
        }
    }
}

fn filetime_set(path: &Path, when: std::time::SystemTime) -> std::io::Result<()> {
    // Set last-modified via the std file handle (Windows honours this on directories).
    let f = std::fs::OpenOptions::new().write(true).open(path);
    if let Ok(f) = f {
        let _ = f.set_modified(when);
    }
    let _ = when;
    Ok(())
}
