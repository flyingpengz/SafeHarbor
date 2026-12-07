//! The windowed app. On Windows this opens the native SafeHarbor window; elsewhere it prints
//! a pointer to the CLI.

use anyhow::Result;

#[cfg(windows)]
mod win32;

/// Launch the GUI. Returns when the user closes it.
pub fn run() -> Result<()> {
    #[cfg(windows)]
    {
        win32::run_app()
    }
    #[cfg(not(windows))]
    {
        println!("SafeHarbor {} — the window is Windows-only; use `safeharbor --help`.", env!("CARGO_PKG_VERSION"));
        Ok(())
    }
}
