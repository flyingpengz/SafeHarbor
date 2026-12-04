//! Small Windows helpers: console attach, sound, shutdown.

use crate::config::Job;
use crate::engine::Summary;
use std::process::Command;

/// The release build is a GUI program; when started from a terminal with
/// arguments, attach to that terminal so CLI output is visible.
pub fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn beep() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
        MessageBeep(MB_ICONASTERISK);
    }
}

/// Runs the job's "after backup" options.
pub fn after_backup(job: &Job, summary: &Summary) {
    if job.play_sound {
        beep();
    }
    if job.shutdown_after && !summary.cancelled {
        log::info!("Shutting Windows down in 60 seconds as job '{}' asks", job.name);
        let res = Command::new("shutdown")
            .args([
                "/s",
                "/t",
                "60",
                "/c",
                "SafeHarbor finished a backup. Windows will shut down in 60 seconds (run 'shutdown /a' to cancel).",
            ])
            .status();
        if let Err(e) = res {
            log::warn!("Couldn't schedule the shutdown: {e}");
        }
    }
}
