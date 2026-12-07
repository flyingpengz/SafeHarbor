//! Import a legacy `AutoBackup.ini` job file into a SafeHarbor [`Job`].
//!
//! Format (a plain Windows INI used as an answer file):
//!   `[FILES] FilesCount=N`, then `File1..FileN`
//!   `[DIRS]  DirsCount=N`,  then `Dir1..DirN`
//! A value may begin with `!:\` — a placeholder for the source drive, substituted at import
//! time. A directory value ending in `/S` means "include subfolders".

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::config::Job;

/// A minimal case-insensitive INI: section -> (key -> value), preserving nothing else.
struct Ini {
    sections: HashMap<String, HashMap<String, String>>,
}

impl Ini {
    fn parse(text: &str) -> Self {
        let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut current = String::new();
        for raw in text.lines() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                current = line[1..line.len() - 1].to_ascii_uppercase();
                sections.entry(current.clone()).or_default();
                continue;
            }
            if let Some(eq) = line.find('=') {
                let key = line[..eq].trim().to_ascii_uppercase();
                let val = line[eq + 1..].trim().to_string();
                sections.entry(current.clone()).or_default().insert(key, val);
            }
        }
        Ini { sections }
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections
            .get(&section.to_ascii_uppercase())?
            .get(&key.to_ascii_uppercase())
            .map(|s| s.as_str())
    }

    fn count(&self, section: &str, key: &str) -> usize {
        self.get(section, key).and_then(|v| v.parse().ok()).unwrap_or(0)
    }
}

/// Import an `AutoBackup.ini`. `source_drive` replaces a leading `!:\` (e.g. `D:`); when None,
/// the drive of the ini file itself is used.
pub fn import(ini_path: &Path, dest: &Path, source_drive: Option<&str>) -> Result<Job> {
    let text = std::fs::read_to_string(ini_path)
        .with_context(|| format!("reading {}", ini_path.display()))?;
    let ini = Ini::parse(&text);

    let drive = source_drive
        .map(|d| d.trim_end_matches('\\').trim_end_matches(':').to_string())
        .or_else(|| drive_of(ini_path))
        .unwrap_or_else(|| "C".into());

    let name = ini_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Imported job".into());
    let mut job = Job::new(name, dest.to_path_buf());

    // [FILES]
    let files_n = ini.count("FILES", "FilesCount");
    for i in 1..=files_n {
        if let Some(v) = ini.get("FILES", &format!("File{i}")) {
            job.sources.push(PathBuf::from(substitute(v, &drive).0));
        }
    }
    // [DIRS] — a trailing /S means recurse; without it, top-level only (recorded as a note).
    let dirs_n = ini.count("DIRS", "DirsCount");
    let mut shallow = Vec::new();
    for i in 1..=dirs_n {
        if let Some(v) = ini.get("DIRS", &format!("Dir{i}")) {
            let (path, recurse) = substitute(v, &drive);
            if !recurse {
                shallow.push(path.clone());
            }
            job.sources.push(PathBuf::from(path));
        }
    }

    // Carry over a couple of [CONFIG] behaviours if present.
    if let Some(v) = ini.get("CONFIG", "AlwaysOverWrite") {
        if v == "1" {
            job.on_conflict = crate::config::OnConflict::Overwrite;
        }
    }
    if ini.get("CONFIG", "VSSEnabled") == Some("1") {
        job.use_vss = true;
    }
    if ini.get("CONFIG", "KeepFoldersDates") == Some("1") {
        job.keep_folder_dates = true;
    }

    if !shallow.is_empty() {
        // Note shallow dirs in the job name's absence of per-source flags; the engine treats
        // all sources as recursive, so flag this for the user.
        eprintln!(
            "note: {} directory(ies) had no /S flag (top-level only in the original); \
             SafeHarbor will back them up fully",
            shallow.len()
        );
    }
    Ok(job)
}

/// Replace a leading `!:\` with `<drive>:\`. Returns (path, recurse) and strips a trailing `/S`.
fn substitute(value: &str, drive: &str) -> (String, bool) {
    let mut v = value.to_string();
    let recurse = v.ends_with("/S") || v.ends_with("/s");
    if recurse {
        v.truncate(v.len() - 2);
    }
    if let Some(rest) = v.strip_prefix("!:\\") {
        v = format!("{drive}:\\{rest}");
    } else if let Some(rest) = v.strip_prefix("!:/") {
        v = format!("{drive}:\\{rest}");
    }
    (v, recurse)
}

fn drive_of(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' {
        Some((b[0] as char).to_string())
    } else {
        None
    }
}
