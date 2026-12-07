//! Chromium-family profile discovery. A "User Data" root holds `Default`, `Profile 1`, ...;
//! each is backed up but the big cache folders are left out so the backup stays sensible.

use std::path::PathBuf;

use crate::engine::Source;
use crate::util::expand_env;

/// Subfolders inside a Chromium profile that are pure cache / re-downloadable.
#[allow(dead_code)]
const SKIP_IN_PROFILE: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "Service Worker",
    "GrShaderCache",
    "ShaderCache",
];

/// Return one [`Source`] per browser profile directory under `root`.
pub fn profile_sources(label: &str, root_tmpl: &str) -> Vec<Source> {
    let root = PathBuf::from(expand_env(root_tmpl));
    let mut out = Vec::new();
    if !root.exists() {
        return out;
    }
    if let Ok(read) = std::fs::read_dir(&root) {
        for entry in read.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let is_profile = name == "Default" || name.starts_with("Profile ");
            if !is_profile {
                continue;
            }
            out.push(Source {
                label: format!("{label} — {name}"),
                rel_base: root.clone(),
                path: entry.path(),
                recurse: true,
            });
        }
    }
    out
}

/// Whether a path inside a browser profile is cache that should be excluded. Callers can add
/// these to a job's exclusions; exposed for the UI to show what's skipped.
#[allow(dead_code)] // surfaced by the UI
pub fn cache_globs() -> Vec<String> {
    SKIP_IN_PROFILE.iter().map(|s| format!("**/{s}/**")).collect()
}
