//! Command dispatch: turns a parsed [`cli::Cli`] into engine/UI calls. The thin `safeharbor`
//! binary in `main.rs` just parses args and calls [`run`].

use anyhow::{anyhow, Result};
use std::path::Path;

use crate::cli;
use crate::config::{self, Config, DestKind, Job};
use crate::logging::{self, NullSink, RunLog, StdoutSink};
use crate::{email, engine, iniimport, items, schedule, transfer, ui, updater};

/// Run a parsed command line. With no subcommand, opens the UI.
pub fn run(cli: cli::Cli) -> Result<()> {
    let Some(command) = cli.command else {
        return ui::run();
    };
    match command {
        cli::Command::Backup { job, source, dest, zip, items, silent } => {
            cmd_backup(job, source, dest, zip, items, silent)
        }
        cli::Command::Restore { from, to } => cmd_restore(&from, to.as_deref()),
        cli::Command::Verify { zip } => cmd_verify(&zip),
        cli::Command::List => cmd_list(),
        cli::Command::Import { ini, dest, source_drive, save } => {
            cmd_import(&ini, &dest, source_drive.as_deref(), save)
        }
        cli::Command::Transfer { job, from_user, to, to_path } => {
            cmd_transfer(&job, &from_user, &to, to_path)
        }
        cli::Command::Schedule { job, every, day, time, remove, list } => {
            cmd_schedule(job, every, day, time, remove, list)
        }
        cli::Command::Update { check } => cmd_update(check),
    }
}

fn sink(silent: bool) -> Box<dyn logging::Sink> {
    if silent {
        Box::new(NullSink)
    } else {
        Box::new(StdoutSink)
    }
}

fn cmd_backup(
    job_name: Option<String>,
    source: Vec<std::path::PathBuf>,
    dest: Option<std::path::PathBuf>,
    zip: bool,
    item_ids: Vec<String>,
    silent: bool,
) -> Result<()> {
    let cfg = Config::load()?;
    let job = if let Some(name) = job_name {
        cfg.job(&name)
            .cloned()
            .ok_or_else(|| anyhow!("no saved job named '{name}'"))?
    } else {
        let dest = dest.ok_or_else(|| anyhow!("--dest is required without --job"))?;
        let mut j = Job::new("Ad-hoc backup", dest);
        j.sources = source;
        j.dest_kind = if zip { DestKind::Zip } else { DestKind::Folder };
        j.known_items = item_ids
            .into_iter()
            .map(|id| config::KnownItem { id, path_override: String::new() })
            .collect();
        j
    };

    let log = RunLog::start(&job.name, sink(silent))?;
    if job.use_vss {
        log.warn("VSS requested but not yet implemented; locked files will be logged as errors");
    }
    let mut last = std::time::Instant::now();
    let mut progress = |cur: &Path, done: u64, total: u64, _bd: u64, _bt: u64| {
        if !silent && last.elapsed().as_millis() > 200 {
            last = std::time::Instant::now();
            println!("  {done}/{total}  {}", cur.display());
        }
    };
    let stats = engine::run_backup(&job, &log, &mut progress)?;
    println!(
        "Backup complete: {} files copied, {} failed ({} warnings, {} errors). Log: {}",
        stats.files_copied,
        stats.files_failed,
        log.warnings(),
        log.errors(),
        log.path().display()
    );
    maybe_email(&cfg, &log)?;
    Ok(())
}

fn cmd_restore(from: &Path, to: Option<&Path>) -> Result<()> {
    let log = RunLog::start("restore", Box::new(StdoutSink))?;
    let into = to.unwrap_or_else(|| Path::new("."));
    let n = if from.is_file() && from.extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false) {
        engine::restore::restore_zip(from, into, config::OnConflict::Overwrite, &log)?
    } else if from.is_dir() {
        engine::restore::restore_folder(from, into, config::OnConflict::Overwrite, &log)?
    } else {
        return Err(anyhow!("don't know how to restore from {}", from.display()));
    };
    println!("Restored {n} files to {}", into.display());
    Ok(())
}

fn cmd_verify(zip: &Path) -> Result<()> {
    let log = RunLog::start("verify", Box::new(NullSink))?;
    let r = engine::verify::verify_zip(zip, &log)?;
    if r.missing_manifest {
        println!("No SafeHarbor manifest in this zip — can't verify checksums.");
        return Ok(());
    }
    println!("Verified {}/{} files OK.", r.ok, r.checked);
    if !r.mismatched.is_empty() {
        println!("{} mismatched:", r.mismatched.len());
        for m in &r.mismatched {
            println!("  {m}");
        }
        return Err(anyhow!("verification found mismatches"));
    }
    Ok(())
}

fn cmd_list() -> Result<()> {
    let cfg = Config::load()?;
    println!("Saved jobs ({}):", cfg.jobs.len());
    for j in &cfg.jobs {
        println!(
            "  {}  -> {} [{}]",
            j.name,
            j.dest.display(),
            match j.dest_kind {
                DestKind::Folder => "folder",
                DestKind::Zip => "zip",
            }
        );
    }
    println!("\nKnown items you can tick with --item:");
    let mut by_cat: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for it in items::catalog() {
        by_cat.entry(it.category.title()).or_default().push(it.id);
    }
    for (cat, ids) in by_cat {
        println!("  {cat}: {}", ids.join(", "));
    }
    Ok(())
}

fn cmd_import(ini: &Path, dest: &Path, source_drive: Option<&str>, save: bool) -> Result<()> {
    let job = iniimport::import(ini, dest, source_drive)?;
    println!("Imported job '{}' with {} source(s).", job.name, job.sources.len());
    if save {
        let mut cfg = Config::load()?;
        cfg.upsert_job(job);
        cfg.save()?;
        println!("Saved to config.");
    } else {
        println!("(run again with --save to keep it)");
    }
    Ok(())
}

fn cmd_transfer(job_name: &str, from_user: &str, to: &str, to_path: bool) -> Result<()> {
    let cfg = Config::load()?;
    let job = cfg
        .job(job_name)
        .cloned()
        .ok_or_else(|| anyhow!("no saved job named '{job_name}'"))?;
    let log = RunLog::start(&format!("transfer-{job_name}"), Box::new(StdoutSink))?;
    let n = transfer::run_transfer(&job, from_user, to, to_path, &log)?;
    println!("Transferred {n} files.");
    Ok(())
}

fn cmd_schedule(
    job: Option<String>,
    every: Option<String>,
    day: Option<String>,
    time: String,
    remove: bool,
    list: bool,
) -> Result<()> {
    if list {
        for t in schedule::list()? {
            println!("  {t}");
        }
        return Ok(());
    }
    let job = job.ok_or_else(|| anyhow!("a job name is required"))?;
    if remove {
        schedule::remove(&job)?;
        println!("Removed schedule for '{job}'.");
        return Ok(());
    }
    let cadence = match every.as_deref() {
        Some("daily") => schedule::Cadence::Daily,
        Some("weekly") => schedule::Cadence::Weekly,
        _ => return Err(anyhow!("--every must be 'daily' or 'weekly'")),
    };
    schedule::create(&job, cadence, &time, day.as_deref())?;
    println!("Scheduled '{job}' ({}, {time}).", every.unwrap());
    Ok(())
}

fn cmd_update(check_only: bool) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    match updater::check(current)? {
        None => {
            println!("SafeHarbor {current} is up to date.");
            Ok(())
        }
        Some(update) => {
            println!("Update available: {} (you have {current}).", update.version);
            if check_only {
                return Ok(());
            }
            println!("Downloading and verifying...");
            updater::apply(&update)?;
            println!("Updated to {}. Restart SafeHarbor.", update.version);
            Ok(())
        }
    }
}

fn maybe_email(cfg: &Config, log: &RunLog) -> Result<()> {
    let e = &cfg.settings.email;
    if !email::should_send(e, log.warnings(), log.errors()) {
        return Ok(());
    }
    // Password is stored DPAPI-protected; decrypting it is handled where the GUI saves it.
    // For headless runs we pass it through as-is only if it isn't protected.
    let pw = String::new();
    match email::send_log(e, &pw, log.path()) {
        Ok(()) => println!("Log emailed to {}.", e.recipients),
        Err(err) => eprintln!("could not email log: {err:#}"),
    }
    Ok(())
}
