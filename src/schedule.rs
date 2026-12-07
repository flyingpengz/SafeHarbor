//! Scheduling via the Windows Task Scheduler (`schtasks`). A scheduled task runs
//! `safeharbor backup --job "<name>"` at the chosen cadence.

use anyhow::{anyhow, Context, Result};
use std::process::Command;

#[derive(Debug, Clone, Copy)]
pub enum Cadence {
    Daily,
    Weekly,
}

fn task_name(job: &str) -> String {
    format!("SafeHarbor - {job}")
}

/// Create or replace a scheduled task for `job`. `day` is a 3-letter day (MON..SUN) for weekly.
pub fn create(job: &str, cadence: Cadence, time_hhmm: &str, day: Option<&str>) -> Result<()> {
    let exe = std::env::current_exe().context("finding own path")?;
    let run = format!("\"{}\" backup --job \"{job}\"", exe.display());

    let mut cmd = Command::new("schtasks");
    cmd.args(["/Create", "/F", "/TN", &task_name(job), "/TR", &run, "/ST", time_hhmm, "/RL", "HIGHEST"]);
    match cadence {
        Cadence::Daily => {
            cmd.args(["/SC", "DAILY"]);
        }
        Cadence::Weekly => {
            let d = day.ok_or_else(|| anyhow!("weekly schedule needs a day (e.g. SUN)"))?;
            cmd.args(["/SC", "WEEKLY", "/D", d]);
        }
    }
    run_schtasks(cmd)
}

/// Remove a job's scheduled task.
pub fn remove(job: &str) -> Result<()> {
    let mut cmd = Command::new("schtasks");
    cmd.args(["/Delete", "/F", "/TN", &task_name(job)]);
    run_schtasks(cmd)
}

/// List SafeHarbor tasks (names only).
pub fn list() -> Result<Vec<String>> {
    let out = Command::new("schtasks")
        .args(["/Query", "/FO", "LIST"])
        .output()
        .context("running schtasks")?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text
        .lines()
        .filter_map(|l| l.strip_prefix("TaskName:"))
        .map(|t| t.trim().to_string())
        .filter(|t| t.contains("SafeHarbor"))
        .collect())
}

fn run_schtasks(mut cmd: Command) -> Result<()> {
    let out = cmd.output().context("running schtasks")?;
    if out.status.success() {
        Ok(())
    } else {
        Err(anyhow!(
            "schtasks failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}
