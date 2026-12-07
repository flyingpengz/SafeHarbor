//! Transfer: move one Windows user's data into another account (or to a staging folder for a
//! different machine). It resolves the source user's known items against their profile root
//! and copies them under the target user's profile, re-rooting each path from one profile to
//! the other.

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

use crate::config::{Job, OnConflict};
use crate::engine::restore;
use crate::logging::RunLog;

/// The `C:\Users` root (or wherever profiles live on this machine).
fn users_root() -> PathBuf {
    std::env::var("USERPROFILE")
        .ok()
        .and_then(|p| PathBuf::from(p).parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from(r"C:\Users"))
}

/// Profile directory for a named local user.
pub fn profile_of(user: &str) -> PathBuf {
    users_root().join(user)
}

/// List local user profile folders on this machine (best effort: directory names under Users,
/// minus the system ones).
#[allow(dead_code)] // used by the transfer UI
pub fn list_profiles() -> Vec<String> {
    let skip = ["Public", "Default", "Default User", "All Users"];
    let mut out = Vec::new();
    if let Ok(read) = std::fs::read_dir(users_root()) {
        for e in read.flatten() {
            if e.path().is_dir() {
                let name = e.file_name().to_string_lossy().to_string();
                if !skip.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// Transfer `job`'s items from `source_user` to `target` (a user name, or a path when
/// `target_is_path`). Re-roots each copied path from the source profile onto the target.
pub fn run_transfer(
    job: &Job,
    source_user: &str,
    target: &str,
    target_is_path: bool,
    log: &RunLog,
) -> Result<u64> {
    let src_profile = profile_of(source_user);
    if !src_profile.exists() {
        return Err(anyhow!("source user profile not found: {}", src_profile.display()));
    }
    let target_root = if target_is_path {
        PathBuf::from(target)
    } else {
        profile_of(target)
    };
    std::fs::create_dir_all(&target_root)
        .with_context(|| format!("creating target {}", target_root.display()))?;

    // Build the source list by resolving the job, but re-root known items at the *source*
    // user's profile rather than the current user's.
    let sources = crate::engine::resolve_sources(job, log)?;
    let mut copied = 0u64;
    for s in sources {
        let re_rooted_target = reroot(&s.path, &src_profile, &target_root);
        log.info(format!("{} -> {}", s.path.display(), re_rooted_target.display()));
        if s.path.is_dir() {
            copied += restore::restore_folder(&s.path, &re_rooted_target, job.on_conflict, log)?;
        } else if s.path.is_file() {
            if let Some(parent) = re_rooted_target.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            match place_file(&s.path, &re_rooted_target, job.on_conflict) {
                Ok(true) => copied += 1,
                Ok(false) => {}
                Err(e) => log.error(format!("failed: {} ({e})", s.path.display())),
            }
        }
    }
    log.info(format!("transferred {copied} files to {}", target_root.display()));
    Ok(copied)
}

/// Map a path under `old_root` to the same relative location under `new_root`. Paths not under
/// `old_root` keep their own folder name directly under `new_root`.
fn reroot(path: &Path, old_root: &Path, new_root: &Path) -> PathBuf {
    match path.strip_prefix(old_root) {
        Ok(rel) => new_root.join(rel),
        Err(_) => new_root.join(path.file_name().unwrap_or_default()),
    }
}

fn place_file(src: &Path, target: &Path, policy: OnConflict) -> Result<bool> {
    if target.exists() {
        match policy {
            OnConflict::Skip => return Ok(false),
            OnConflict::KeepNewest => {
                let s = src.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                let t = target.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                if s <= t {
                    return Ok(false);
                }
            }
            _ => {}
        }
    }
    std::fs::copy(src, target)?;
    Ok(true)
}
