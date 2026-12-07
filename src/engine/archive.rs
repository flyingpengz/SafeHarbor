//! Zip backup: pack every source into one `.zip`, laid out the same way the folder mirror
//! would be (`<source-folder-name>\...`), with a manifest of SHA-256 checksums so a restore
//! can verify what it extracts.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;

use crate::config::Job;
use crate::engine::{Progress, Source, Stats};
use crate::exclusions::Exclusions;
use crate::logging::RunLog;

/// Name of the checksum manifest stored inside every SafeHarbor zip.
pub const MANIFEST_NAME: &str = ".safeharbor-manifest.json";

pub fn backup_to_zip(
    sources: &[Source],
    dest_zip: &Path,
    exclusions: &Exclusions,
    _job: &Job,
    log: &RunLog,
    progress: &mut Progress<'_>,
) -> Result<Stats> {
    if let Some(parent) = dest_zip.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(dest_zip)
        .with_context(|| format!("creating {}", dest_zip.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut stats = Stats::default();
    let mut manifest: BTreeMap<String, String> = BTreeMap::new();
    let mut buf = vec![0u8; 1 << 16];

    for s in sources {
        let base_name = s
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "item".into());

        if s.path.is_file() {
            if exclusions.is_excluded(&s.path) {
                continue;
            }
            add_file(&mut zip, &opts, &s.path, &base_name, &mut manifest, &mut buf, log, &mut stats)?;
            progress(&s.path, stats.files_copied, stats.files_total, stats.bytes_copied, stats.bytes_total);
            continue;
        }

        let depth = if s.recurse { usize::MAX } else { 1 };
        for entry in WalkDir::new(&s.path).max_depth(depth).into_iter().filter_map(|e| e.ok()) {
            let p = entry.path();
            if exclusions.is_excluded(p) {
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let rel = p.strip_prefix(&s.path).unwrap_or(p);
            let name = format!("{base_name}/{}", rel.to_string_lossy().replace('\\', "/"));
            add_file(&mut zip, &opts, p, &name, &mut manifest, &mut buf, log, &mut stats)?;
            progress(p, stats.files_copied, stats.files_total, stats.bytes_copied, stats.bytes_total);
        }
    }

    // Write the manifest last.
    zip.start_file(MANIFEST_NAME, opts)?;
    let json = serde_json::to_vec_pretty(&manifest)?;
    zip.write_all(&json)?;
    zip.finish()?;
    stats.files_total = stats.files_copied;
    log.info(format!(
        "zipped {} files, {} failed",
        stats.files_copied, stats.files_failed
    ));
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
fn add_file(
    zip: &mut zip::ZipWriter<std::fs::File>,
    opts: &SimpleFileOptions,
    src: &Path,
    zip_name: &str,
    manifest: &mut BTreeMap<String, String>,
    buf: &mut [u8],
    log: &RunLog,
    stats: &mut Stats,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let mut f = match std::fs::File::open(src) {
        Ok(f) => f,
        Err(e) => {
            stats.files_failed += 1;
            log.error(format!("cannot open {}: {e}", src.display()));
            return Ok(());
        }
    };
    if zip.start_file(zip_name, *opts).is_err() {
        stats.files_failed += 1;
        return Ok(());
    }
    let mut hasher = Sha256::new();
    loop {
        let n = match f.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                stats.files_failed += 1;
                log.error(format!("read error on {}: {e}", src.display()));
                return Ok(());
            }
        };
        hasher.update(&buf[..n]);
        zip.write_all(&buf[..n])?;
        stats.bytes_copied += n as u64;
    }
    manifest.insert(zip_name.to_string(), hex(&hasher.finalize()));
    stats.files_copied += 1;
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}
