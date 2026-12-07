//! Restore: put a backup back. From a zip (verifying checksums as it extracts) or from a
//! folder mirror. Target is either the paths things came from or a chosen folder.

use anyhow::{Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::config::OnConflict;
use crate::engine::archive::{hex, MANIFEST_NAME};
use crate::logging::RunLog;

/// Restore from a SafeHarbor zip into `into` (defaults to the current directory when None is
/// given by the caller). Verifies each file against the manifest as it writes it.
pub fn restore_zip(
    zip_path: &Path,
    into: &Path,
    on_conflict: OnConflict,
    log: &RunLog,
) -> Result<u64> {
    use sha2::{Digest, Sha256};
    let file = std::fs::File::open(zip_path)
        .with_context(|| format!("opening {}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)?;
    let manifest: std::collections::BTreeMap<String, String> = match archive.by_name(MANIFEST_NAME) {
        Ok(mut m) => {
            let mut s = String::new();
            m.read_to_string(&mut s)?;
            serde_json::from_str(&s).unwrap_or_default()
        }
        Err(_) => Default::default(),
    };

    std::fs::create_dir_all(into)?;
    let mut restored = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if name == MANIFEST_NAME || entry.is_dir() {
            continue;
        }
        let target = into.join(&name);
        let target = match conflict_target(&target, on_conflict) {
            Some(t) => t,
            None => {
                log.info(format!("skip (exists): {name}"));
                continue;
            }
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&target)
            .with_context(|| format!("writing {}", target.display()))?;
        let mut hasher = Sha256::new();
        loop {
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            std::io::Write::write_all(&mut out, &buf[..n])?;
        }
        if let Some(expected) = manifest.get(&name) {
            if &hex(&hasher.finalize()) != expected {
                log.error(format!("restored but checksum mismatch: {name}"));
            }
        }
        restored += 1;
    }
    log.info(format!("restored {restored} files to {}", into.display()));
    Ok(restored)
}

/// Restore from a folder mirror by copying its tree into `into`.
pub fn restore_folder(src: &Path, into: &Path, on_conflict: OnConflict, log: &RunLog) -> Result<u64> {
    std::fs::create_dir_all(into)?;
    let mut restored = 0u64;
    for entry in WalkDir::new(src).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry.path().strip_prefix(src).unwrap_or(entry.path());
        let target = into.join(rel);
        let target = match conflict_target(&target, on_conflict) {
            Some(t) => t,
            None => continue,
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::copy(entry.path(), &target) {
            Ok(_) => restored += 1,
            Err(e) => log.error(format!("failed to restore {}: {e}", entry.path().display())),
        }
    }
    log.info(format!("restored {restored} files to {}", into.display()));
    Ok(restored)
}

fn conflict_target(target: &Path, policy: OnConflict) -> Option<PathBuf> {
    if !target.exists() {
        return Some(target.to_path_buf());
    }
    match policy {
        OnConflict::Overwrite => Some(target.to_path_buf()),
        OnConflict::Skip => None,
        OnConflict::KeepNewest => Some(target.to_path_buf()),
        OnConflict::KeepBoth => {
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
                    return Some(cand);
                }
            }
            Some(target.to_path_buf())
        }
    }
}
