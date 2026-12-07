//! Checksum verification for SafeHarbor zips: recompute SHA-256 for each entry and compare
//! against the manifest written at backup time.

use anyhow::{Context, Result};
use std::io::Read;
use std::path::Path;

use crate::engine::archive::{hex, MANIFEST_NAME};
use crate::logging::RunLog;

pub struct VerifyReport {
    pub checked: u64,
    pub ok: u64,
    pub mismatched: Vec<String>,
    pub missing_manifest: bool,
}

/// Verify every file in a SafeHarbor zip against its stored manifest.
pub fn verify_zip(zip_path: &Path, log: &RunLog) -> Result<VerifyReport> {
    use sha2::{Digest, Sha256};
    let file = std::fs::File::open(zip_path)
        .with_context(|| format!("opening {}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)?;

    let manifest: std::collections::BTreeMap<String, String> =
        match archive.by_name(MANIFEST_NAME) {
            Ok(mut m) => {
                let mut s = String::new();
                m.read_to_string(&mut s)?;
                serde_json::from_str(&s).unwrap_or_default()
            }
            Err(_) => {
                return Ok(VerifyReport {
                    checked: 0,
                    ok: 0,
                    mismatched: Vec::new(),
                    missing_manifest: true,
                })
            }
        };

    let mut report = VerifyReport {
        checked: 0,
        ok: 0,
        mismatched: Vec::new(),
        missing_manifest: false,
    };
    let mut buf = vec![0u8; 1 << 16];
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if name == MANIFEST_NAME || entry.is_dir() {
            continue;
        }
        let Some(expected) = manifest.get(&name) else {
            log.warn(format!("no manifest entry for {name}"));
            continue;
        };
        let mut hasher = Sha256::new();
        loop {
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        report.checked += 1;
        if &hex(&hasher.finalize()) == expected {
            report.ok += 1;
        } else {
            log.error(format!("checksum mismatch: {name}"));
            report.mismatched.push(name);
        }
    }
    Ok(report)
}
