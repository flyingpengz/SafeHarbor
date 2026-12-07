//! The backup/restore engine: resolves a job's items to real paths, then copies them to the
//! destination as a folder mirror or a zip, honouring exclusions, conflict policy, dated
//! subfolders and retention. Verify and restore live in sibling modules.

pub mod archive;
pub mod copy;
pub mod restore;
pub mod verify;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use crate::config::{DestKind, Job};
use crate::exclusions::Exclusions;
use crate::items;
use crate::logging::RunLog;

/// One resolved source: an absolute path plus the base it should be stored relative to, so
/// restore can put it back. `label` names it in the log.
#[derive(Debug, Clone)]
#[allow(dead_code)] // rel_base/label used by restore/transfer mapping & UI
pub struct Source {
    pub path: PathBuf,
    /// The folder the stored tree is relative to (usually the source's own parent).
    pub rel_base: PathBuf,
    pub label: String,
    pub recurse: bool,
}

/// Totals a run reports back.
#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub files_total: u64,
    pub files_copied: u64,
    pub files_failed: u64,
    pub bytes_total: u64,
    pub bytes_copied: u64,
}

/// Progress callback: (current file, files done, files total, bytes done, bytes total).
pub type Progress<'a> = dyn FnMut(&Path, u64, u64, u64, u64) + 'a;

/// Resolve every source and known item in a job to concrete [`Source`] entries.
pub fn resolve_sources(job: &Job, log: &RunLog) -> Result<Vec<Source>> {
    let mut out = Vec::new();
    for p in &job.sources {
        if p.exists() {
            let rel_base = p.parent().unwrap_or(Path::new("")).to_path_buf();
            out.push(Source {
                path: p.clone(),
                rel_base,
                label: p.display().to_string(),
                recurse: true,
            });
        } else {
            log.warn(format!("source not found, skipping: {}", p.display()));
        }
    }
    for ki in &job.known_items {
        match items::resolve(&ki.id, &ki.path_override) {
            Ok(resolved) => {
                for r in resolved {
                    if r.path.exists() {
                        out.push(r);
                    } else {
                        log.info(format!("known item '{}' has nothing at {}", ki.id, r.path.display()));
                    }
                }
            }
            Err(e) => log.warn(format!("known item '{}' could not be resolved: {e}", ki.id)),
        }
    }
    Ok(out)
}

/// Work out the final destination directory (or zip path) for this run, creating a dated
/// subfolder when requested and pruning old ones per `keep_last`.
pub fn resolve_destination(job: &Job, log: &RunLog) -> Result<PathBuf> {
    std::fs::create_dir_all(&job.dest)
        .with_context(|| format!("creating destination {}", job.dest.display()))?;
    if !job.dated_subfolder {
        return Ok(match job.dest_kind {
            DestKind::Folder => job.dest.clone(),
            DestKind::Zip => job.dest.join(format!("{}.zip", sanitize(&job.name))),
        });
    }
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
    let base = format!("{}_{stamp}", sanitize(&job.name));
    let target = match job.dest_kind {
        DestKind::Folder => job.dest.join(&base),
        DestKind::Zip => job.dest.join(format!("{base}.zip")),
    };
    if job.keep_last > 0 {
        prune_old(job, log)?;
    }
    Ok(target)
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect()
}

/// Delete the oldest dated backups so at most `keep_last - 1` remain before this run adds one.
fn prune_old(job: &Job, log: &RunLog) -> Result<()> {
    let prefix = format!("{}_", sanitize(&job.name));
    let mut dated: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(&job.dest)?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(&prefix) {
            if let Ok(meta) = entry.metadata() {
                let t = meta.created().or_else(|_| meta.modified()).unwrap_or(std::time::UNIX_EPOCH);
                dated.push((t, entry.path()));
            }
        }
    }
    dated.sort_by_key(|(t, _)| *t);
    let keep = job.keep_last.saturating_sub(1) as usize;
    while dated.len() > keep {
        let (_, old) = dated.remove(0);
        log.info(format!("pruning old backup {}", old.display()));
        if old.is_dir() {
            let _ = std::fs::remove_dir_all(&old);
        } else {
            let _ = std::fs::remove_file(&old);
        }
    }
    Ok(())
}

/// Run a backup job to completion. `progress` is called as files are processed.
pub fn run_backup(job: &Job, log: &RunLog, progress: &mut Progress<'_>) -> Result<Stats> {
    if job.dest.as_os_str().is_empty() {
        anyhow::bail!("job '{}' has no destination set", job.name);
    }
    let exclusions = Exclusions::compile(&job.exclusions)?;
    let sources = resolve_sources(job, log)?;
    if sources.is_empty() {
        anyhow::bail!("nothing to back up: no existing sources or known items");
    }
    let dest = resolve_destination(job, log)?;
    log.info(format!("destination: {}", dest.display()));

    match job.dest_kind {
        DestKind::Folder => copy::backup_to_folder(&sources, &dest, &exclusions, job, log, progress),
        DestKind::Zip => archive::backup_to_zip(&sources, &dest, &exclusions, job, log, progress),
    }
}
