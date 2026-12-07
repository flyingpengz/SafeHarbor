//! Volume Shadow Copy support (reading locked files during a backup).
//!
//! Status: not yet wired into the engine. Creating a shadow copy means driving the VSS COM
//! API (IVssBackupComponents) — a sizeable piece that belongs in its own stage. Until then a
//! job with `use_vss = true` still runs; locked files are reported as copy failures in the log
//! rather than silently skipped. This module is the placeholder that stage will fill.

use anyhow::{bail, Result};
use std::path::PathBuf;

/// A mounted shadow copy of a volume, exposing a device path to read from.
#[allow(dead_code)] // filled in by the VSS stage
pub struct Snapshot {
    pub device_path: PathBuf,
}

/// Create a shadow copy of the volume holding `_any_path`. Not implemented yet.
#[allow(dead_code)]
pub fn snapshot_for(_any_path: &std::path::Path) -> Result<Snapshot> {
    bail!("Volume Shadow Copy is not implemented yet (planned); locked files are logged as errors")
}
