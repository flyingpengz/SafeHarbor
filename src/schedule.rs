//! Scheduled backups through Windows Task Scheduler (`schtasks.exe`).
//! Tasks live in a `SafeHarbor` folder and run
//! `safeharbor.exe backup --job "<name>" --silent`.

use crate::config::{validate_job_name, Frequency, Schedule};
use anyhow::{bail, Context, Result};
use std::process::Command;

fn task_name(job: &str) -> String {
    format!(r"SafeHarbor\{job}")
}

#[cfg(windows)]
fn schtasks(args: &str) -> Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("schtasks")
        .raw_arg(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("running schtasks")?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        let err = text(&out.stderr);
        bail!("Task Scheduler refused: {}", if err.is_empty() { text(&out.stdout) } else { err })
    }
}

#[cfg(not(windows))]
fn schtasks(_args: &str) -> Result<String> {
    let _ = Command::new("true");
    bail!("scheduled backups are only available on Windows")
}

/// Creates or replaces the scheduled task for a job.
pub fn install(job: &str, s: &Schedule) -> Result<()> {
    validate_job_name(job)?;
    s.validate()?;
    let exe = std::env::current_exe().context("finding safeharbor.exe")?;
    let exe = exe.to_string_lossy();
    if exe.contains('"') {
        bail!("the program path contains a quote character");
    }
    let run = format!(r#"\"{exe}\" backup --job \"{job}\" --silent"#);
    if run.len() > 261 {
        bail!("the program path is too long for Task Scheduler; move SafeHarbor to a shorter folder");
    }
    let mut args = format!(r#"/Create /F /TN "{}" /TR "{run}" /ST {}"#, task_name(job), s.time);
    match s.frequency {
        Frequency::Daily => args.push_str(" /SC DAILY"),
        Frequency::Weekly => {
            args.push_str(" /SC WEEKLY /D ");
            args.push_str(s.day.as_deref().unwrap_or("MON"));
        }
    }
    schtasks(&args)?;
    log::info!("Scheduled job '{job}': {}", s.describe());
    Ok(())
}

pub fn exists(job: &str) -> bool {
    validate_job_name(job).is_ok() && schtasks(&format!(r#"/Query /TN "{}""#, task_name(job))).is_ok()
}

/// Removes a job's scheduled task. Does nothing if there isn't one.
pub fn remove(job: &str) -> Result<()> {
    validate_job_name(job)?;
    if !exists(job) {
        return Ok(());
    }
    schtasks(&format!(r#"/Delete /F /TN "{}""#, task_name(job)))?;
    log::info!("Removed the schedule for job '{job}'");
    Ok(())
}
