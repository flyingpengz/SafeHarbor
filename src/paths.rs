//! Where SafeHarbor keeps its own data. Everything lives under `%APPDATA%\SafeHarbor`.

use anyhow::{Context, Result};
use std::path::PathBuf;

/// `%APPDATA%\SafeHarbor` (created on first use).
pub fn data_dir() -> Result<PathBuf> {
    let base = dirs::config_dir().context("cannot locate %APPDATA%")?;
    let dir = base.join("SafeHarbor");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

/// The main settings file, `%APPDATA%\SafeHarbor\config.toml`.
pub fn config_file() -> Result<PathBuf> {
    Ok(data_dir()?.join("config.toml"))
}

/// Per-run log directory, `%APPDATA%\SafeHarbor\logs`.
pub fn logs_dir() -> Result<PathBuf> {
    let dir = data_dir()?.join("logs");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
