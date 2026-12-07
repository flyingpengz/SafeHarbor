//! Wi-Fi profile backup. Uses Windows' own `netsh wlan export profile key=clear`, which
//! writes each saved network as an XML file (including its key) that `netsh wlan add profile`
//! can import on the new machine. These are the user's own saved networks.

use anyhow::{Context, Result};
use std::path::Path;
use std::process::Command;

/// Export all WLAN profiles with keys into `dir`. Returns Ok even if there's no wireless
/// adapter (just produces a note), so a job that ticks this on a desktop doesn't fail.
pub fn export_profiles(dir: &Path) -> Result<()> {
    let output = Command::new("netsh")
        .args(["wlan", "export", "profile", "key=clear"])
        .arg(format!("folder={}", dir.display()))
        .output();

    match output {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let msg = String::from_utf8_lossy(&out.stdout);
            // No WLAN service / adapter: leave a readme rather than error out.
            std::fs::write(
                dir.join("README.txt"),
                format!("No Wi-Fi profiles were exported.\nnetsh said:\n{msg}\n"),
            )?;
            Ok(())
        }
        Err(e) => {
            std::fs::write(dir.join("README.txt"), format!("Could not run netsh: {e}\n"))
                .context("writing wifi note")?;
            Ok(())
        }
    }
}
