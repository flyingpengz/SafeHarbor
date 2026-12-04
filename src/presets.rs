//! Built-in locations a job can include with one checkbox.

use crate::config::expand_path;
use std::path::PathBuf;

pub struct PresetInfo {
    pub id: &'static str,
    pub label: &'static str,
}

pub const PRESETS: &[PresetInfo] = &[
    PresetInfo { id: "documents", label: "Documents" },
    PresetInfo { id: "desktop", label: "Desktop" },
    PresetInfo { id: "pictures", label: "Pictures" },
    PresetInfo { id: "music", label: "Music" },
    PresetInfo { id: "videos", label: "Videos" },
    PresetInfo { id: "downloads", label: "Downloads" },
    PresetInfo { id: "chrome", label: "Google Chrome profile" },
    PresetInfo { id: "edge", label: "Microsoft Edge profile" },
    PresetInfo { id: "brave", label: "Brave profile" },
    PresetInfo { id: "firefox", label: "Firefox profiles" },
    PresetInfo { id: "thunderbird", label: "Thunderbird profiles" },
];

pub struct Resolved {
    pub paths: Vec<PathBuf>,
    pub excludes: Vec<String>,
}

/// Where a preset lives on this PC, or the job's override for it.
pub fn resolve(id: &str, override_path: Option<&str>) -> Option<Resolved> {
    let id = id.to_ascii_lowercase();
    if !PRESETS.iter().any(|p| p.id == id) {
        return None;
    }
    let excludes = cache_excludes(&id);
    if let Some(o) = override_path.filter(|s| !s.trim().is_empty()) {
        return Some(Resolved {
            paths: vec![expand_path(o, None)],
            excludes,
        });
    }
    let local = dirs::data_local_dir();
    let roaming = dirs::data_dir();
    let under = |base: &Option<PathBuf>, parts: &[&str]| -> Vec<PathBuf> {
        base.iter()
            .map(|b| parts.iter().fold(b.clone(), |p, part| p.join(part)))
            .collect()
    };
    let paths: Vec<PathBuf> = match id.as_str() {
        "documents" => dirs::document_dir().into_iter().collect(),
        "desktop" => dirs::desktop_dir().into_iter().collect(),
        "pictures" => dirs::picture_dir().into_iter().collect(),
        "music" => dirs::audio_dir().into_iter().collect(),
        "videos" => dirs::video_dir().into_iter().collect(),
        "downloads" => dirs::download_dir().into_iter().collect(),
        "chrome" => under(&local, &["Google", "Chrome", "User Data"]),
        "edge" => under(&local, &["Microsoft", "Edge", "User Data"]),
        "brave" => under(&local, &["BraveSoftware", "Brave-Browser", "User Data"]),
        "firefox" => under(&roaming, &["Mozilla", "Firefox"]),
        "thunderbird" => under(&roaming, &["Thunderbird"]),
        _ => return None,
    };
    Some(Resolved { paths, excludes })
}

/// Browser caches are large and rebuilt automatically, so skip them.
fn cache_excludes(id: &str) -> Vec<String> {
    let list: &[&str] = match id {
        "chrome" | "edge" | "brave" => &[
            "**/Cache/**",
            "**/Code Cache/**",
            "**/GPUCache/**",
            "**/ShaderCache/**",
            "**/GrShaderCache/**",
            "**/Service Worker/CacheStorage/**",
        ],
        "firefox" | "thunderbird" => &["**/cache2/**", "**/startupCache/**", "parent.lock"],
        _ => &[],
    };
    list.iter().map(|s| s.to_string()).collect()
}
