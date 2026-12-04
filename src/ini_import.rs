//! Imports the file and folder lists from an INI-style job file:
//! `[FILES] FilesCount=N, File1..FileN` and `[DIRS] DirsCount=N, Dir1..DirN`,
//! where a folder ending in `/S` includes its subfolders and a leading `!:`
//! stands for the source drive.

use crate::config::{ConflictPolicy, Job, SourceEntry};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

type Ini = BTreeMap<String, BTreeMap<String, String>>;

/// Reads UTF-16 (with BOM), UTF-8, or falls back to lossy text.
fn read_text(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("opening {}", path.display()))?;
    let utf16 = |data: &[u8], le: bool| -> String {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    Ok(match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// Section names are upper-cased and keys lower-cased for lookups.
fn parse(text: &str) -> Ini {
    let mut ini = Ini::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_ascii_uppercase();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            ini.entry(section.clone())
                .or_default()
                .insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    ini
}

fn counted(ini: &Ini, section: &str, count_key: &str, prefix: &str) -> Vec<String> {
    let Some(sec) = ini.get(section) else {
        return Vec::new();
    };
    let n: usize = sec
        .get(&count_key.to_ascii_lowercase())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(100_000);
    (1..=n)
        .filter_map(|i| sec.get(&format!("{prefix}{i}").to_ascii_lowercase()))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

fn flag(ini: &Ini, key: &str) -> bool {
    ini.get("CONFIG")
        .and_then(|s| s.get(&key.to_ascii_lowercase()))
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Builds a job from the INI file at `path`.
pub fn import(path: &Path, name: &str) -> Result<Job> {
    let ini = parse(&read_text(path)?);
    let mut job = Job { name: name.to_string(), ..Job::default() };
    for f in counted(&ini, "FILES", "FilesCount", "File") {
        job.sources.push(SourceEntry { path: f, recursive: false });
    }
    for d in counted(&ini, "DIRS", "DirsCount", "Dir") {
        let lower = d.to_ascii_lowercase();
        let (path, recursive) = if lower.ends_with("/s") {
            (d[..d.len() - 2].trim_end().to_string(), true)
        } else {
            (d, false)
        };
        job.sources.push(SourceEntry { path, recursive });
    }
    if job.sources.is_empty() {
        bail!("{} has no [FILES] or [DIRS] entries", path.display());
    }
    job.conflict = if flag(&ini, "AlwaysSkip") {
        ConflictPolicy::Skip
    } else if flag(&ini, "AlwaysKeepNewest") {
        ConflictPolicy::KeepNewest
    } else if flag(&ini, "AlwaysKeepBoth") {
        ConflictPolicy::KeepBoth
    } else {
        ConflictPolicy::Overwrite
    };
    if ini.get("CONFIG").map(|s| s.contains_key("keepfoldersdates")).unwrap_or(false) {
        job.keep_folder_dates = flag(&ini, "KeepFoldersDates");
    }
    Ok(job)
}

/// A job name made from the file name, with characters jobs can't use removed.
pub fn name_from_path(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let cleaned: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') { c } else { '_' })
        .take(48)
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() { "Imported job".into() } else { cleaned }
}
