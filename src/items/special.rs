//! Resolver for the "Passwords & keys" items. Each one gathers the user's own secrets from
//! this machine into a staging folder under `%APPDATA%\SafeHarbor\staging`, then hands that
//! folder to the engine as an ordinary source.
//!
//! Everything here reads only the current machine's own stores for backup/migration; nothing
//! is sent anywhere. The staging folder is inside the user's profile and is overwritten each
//! run.

use anyhow::Result;
use std::path::PathBuf;

use crate::engine::Source;
use crate::items::{Item, Special};
use crate::paths;

fn staging(name: &str) -> Result<PathBuf> {
    let dir = paths::data_dir()?.join("staging").join(name);
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn resolve_special(item: &Item, special: Special) -> Result<Vec<Source>> {
    let dir = staging(item.id)?;
    match special {
        Special::WifiKeys => crate::items::wifi::export_profiles(&dir)?,
        Special::ProductKeys => crate::items::productkeys::export(&dir)?,
        Special::BrowserPasswords => crate::items::credentials::export_browser_passwords(&dir)?,
        Special::EnvVars => crate::items::sysinfo::export_env_vars(&dir)?,
        Special::InstalledPrograms => crate::items::sysinfo::export_installed_programs(&dir)?,
        Special::OutlookProfiles => crate::items::sysinfo::export_outlook_profiles(&dir)?,
        Special::PrintersList => crate::items::sysinfo::export_printers(&dir)?,
    }
    let rel_base = dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    Ok(vec![Source {
        label: item.label.to_string(),
        rel_base,
        path: dir,
        recurse: true,
    }])
}
