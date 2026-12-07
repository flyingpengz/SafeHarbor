//! SafeHarbor — a backup, restore and transfer tool for Windows.
//!
//! With no arguments it opens the windowed interface; with a subcommand it runs headless.
//! Clean-room implementation: the file formats and feature set are informed by a functional
//! analysis of the original, but no original code, layout, art or text is used.

// Release builds are GUI-subsystem (no console window flashes when double-clicked). When run
// from a terminal with arguments we re-attach to the parent console so CLI output still shows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use clap::Parser;

fn main() {
    attach_console_for_cli();
    let cli = safeharbor::cli::Cli::parse();
    let code = match safeharbor::app::run(cli) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    };
    std::process::exit(code);
}

/// In a GUI-subsystem build, attach to the launching terminal's console (if any) when the user
/// passed command-line arguments, so `safeharbor <cmd>` prints where they typed it.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_console_for_cli() {
    if std::env::args_os().count() > 1 {
        unsafe {
            use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
fn attach_console_for_cli() {}
