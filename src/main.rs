// Release builds are GUI programs (no console window); see platform::attach_console.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod engine;
mod gui;
mod icon_art;
mod ini_import;
mod logging;
mod platform;
mod presets;
mod schedule;
mod updater;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use config::{ArchiveFormat, Config, ConflictPolicy, Frequency, Job, Schedule, SourceEntry};
use engine::{human_bytes, Progress};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Parser)]
#[command(
    name = "safeharbor",
    version,
    author = "flyingpengz",
    about = "SafeHarbor: back up, restore and schedule backups of your files.\nRun with no arguments to open the window."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open the SafeHarbor window (the default)
    Gui,
    /// Run a saved job, or a one-off backup of --source paths
    Backup(BackupArgs),
    /// Restore a backup (.zip or folder)
    Restore(RestoreArgs),
    /// List saved jobs, or the backups one job has made
    List {
        #[arg(long)]
        job: Option<String>,
    },
    /// Schedule a job with Windows Task Scheduler, or remove its schedule
    Schedule(ScheduleArgs),
    /// Create a job from an INI job file ([FILES]/[DIRS] lists)
    ImportIni {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Destination folder for the new job
        #[arg(long)]
        dest: Option<String>,
    },
    /// Check GitHub for a newer release and optionally install it
    Update {
        /// Download, verify and install the update
        #[arg(long)]
        install: bool,
    },
    /// Show where settings and logs are kept
    Paths,
}

#[derive(Args)]
struct BackupArgs {
    /// Name of a saved job
    #[arg(long, conflicts_with = "source")]
    job: Option<String>,
    /// File or folder to back up (repeatable)
    #[arg(long)]
    source: Vec<PathBuf>,
    /// Destination folder (overrides the job's)
    #[arg(long)]
    dest: Option<String>,
    #[arg(long, value_enum)]
    format: Option<ArchiveFormat>,
    #[arg(long, value_enum)]
    conflict: Option<ConflictPolicy>,
    /// Extra exclusion pattern, e.g. "*.iso" (repeatable)
    #[arg(long)]
    exclude: Vec<String>,
    /// Drive letter used for {drive} and !: in source paths
    #[arg(long)]
    source_drive: Option<String>,
    /// Print nothing but errors
    #[arg(long)]
    silent: bool,
}

#[derive(Args)]
struct RestoreArgs {
    /// The backup .zip or folder
    #[arg(long)]
    from: PathBuf,
    /// Restore under this folder instead of the original locations
    #[arg(long)]
    to: Option<PathBuf>,
    #[arg(long, value_enum, default_value = "keep-newest")]
    conflict: ConflictPolicy,
}

#[derive(Args)]
struct ScheduleArgs {
    /// Name of a saved job
    job: String,
    #[arg(long, value_enum, required_unless_present = "remove")]
    every: Option<Frequency>,
    /// Time of day, 24-hour HH:MM
    #[arg(long, required_unless_present = "remove")]
    time: Option<String>,
    /// Day for weekly runs: MON..SUN
    #[arg(long)]
    day: Option<String>,
    /// Remove the job's schedule
    #[arg(long, conflicts_with_all = ["every", "time", "day"])]
    remove: bool,
}

fn main() {
    if std::env::args_os().len() > 1 {
        platform::attach_console();
    }
    let cli = Cli::parse();
    let code = match run(cli) {
        Ok(code) => code,
        Err(e) => {
            log::error!("{e:#}");
            eprintln!("Error: {e:#}");
            1
        }
    };
    log::logger().flush();
    std::process::exit(code);
}

fn run(cli: Cli) -> Result<i32> {
    let cmd = match cli.command {
        None | Some(Cmd::Gui) => {
            let _ = logging::init(false);
            gui::run()?;
            return Ok(0);
        }
        Some(cmd) => cmd,
    };
    let silent = matches!(&cmd, Cmd::Backup(a) if a.silent);
    if let Err(e) = logging::init(!silent) {
        eprintln!("Warning: logging is off: {e:#}");
    }
    match cmd {
        Cmd::Gui => unreachable!(),
        Cmd::Backup(a) => backup(a),
        Cmd::Restore(a) => restore(a),
        Cmd::List { job } => list(job),
        Cmd::Schedule(a) => schedule_cmd(a),
        Cmd::ImportIni { path, name, dest } => import_ini(path, name, dest),
        Cmd::Update { install } => update(install),
        Cmd::Paths => {
            println!("Settings: {}", config::config_file().display());
            println!("Logs:     {}", config::logs_dir().display());
            Ok(0)
        }
    }
}

fn print_progress(p: &Progress) {
    match p {
        Progress::Message(m) => println!("{m}"),
        Progress::Warning(w) => eprintln!("Warning: {w}"),
        Progress::File { index, total, path } => println!("[{index}/{total}] {path}"),
        Progress::Planned { .. } | Progress::Bytes { .. } => {}
    }
}

fn backup(a: BackupArgs) -> Result<i32> {
    let cfg = Config::load()?;
    let mut job = match &a.job {
        Some(name) => cfg
            .find_job(name)
            .cloned()
            .with_context(|| format!("there's no job named '{name}' (see `safeharbor list`)"))?,
        None => {
            if a.source.is_empty() {
                bail!("give --job NAME, or at least one --source path and --dest");
            }
            if a.dest.is_none() {
                bail!("--dest is needed for a backup without --job");
            }
            Job {
                name: "Quick backup".into(),
                sources: a
                    .source
                    .iter()
                    .map(|p| SourceEntry { path: p.to_string_lossy().into_owned(), recursive: true })
                    .collect(),
                keep_last: 0,
                ..Job::default()
            }
        }
    };
    if let Some(d) = a.dest {
        job.destination = d;
    }
    if let Some(f) = a.format {
        job.format = f;
    }
    if let Some(c) = a.conflict {
        job.conflict = c;
    }
    if a.source_drive.is_some() {
        job.source_drive = a.source_drive;
    }
    job.exclusions.extend(a.exclude);

    let cancel = AtomicBool::new(false);
    let silent = a.silent;
    let summary = engine::run_backup(
        &job,
        &mut |p| {
            if !silent {
                print_progress(&p)
            }
        },
        &cancel,
    )?;
    platform::after_backup(&job, &summary);
    Ok(if summary.failed > 0 { 2 } else { 0 })
}

fn restore(a: RestoreArgs) -> Result<i32> {
    let cancel = AtomicBool::new(false);
    let summary = engine::run_restore(&a.from, a.to.as_deref(), a.conflict, &mut |p| print_progress(&p), &cancel)?;
    Ok(if summary.failed > 0 { 2 } else { 0 })
}

fn list(job: Option<String>) -> Result<i32> {
    let cfg = Config::load()?;
    match job {
        Some(name) => {
            let job = cfg.find_job(&name).with_context(|| format!("there's no job named '{name}'"))?;
            let backups = engine::list_backups(job);
            if backups.is_empty() {
                println!("No backups yet for '{}'.", job.name);
            }
            for b in backups {
                if b.size > 0 {
                    println!("{}  ({})", b.path.display(), human_bytes(b.size));
                } else {
                    println!("{}", b.path.display());
                }
            }
        }
        None => {
            if cfg.jobs.is_empty() {
                println!("No jobs yet. Open SafeHarbor with no arguments to create one.");
            }
            for j in &cfg.jobs {
                let when = j.schedule.as_ref().map(|s| s.describe()).unwrap_or_else(|| "not scheduled".into());
                println!("{}  ->  {}  [{}, {}]", j.name, j.destination, j.format.label(), when);
            }
        }
    }
    Ok(0)
}

fn schedule_cmd(a: ScheduleArgs) -> Result<i32> {
    let mut cfg = Config::load()?;
    let job = cfg.find_job_mut(&a.job).with_context(|| format!("there's no job named '{}'", a.job))?;
    if a.remove {
        schedule::remove(&job.name)?;
        job.schedule = None;
        println!("Removed the schedule for '{}'.", job.name);
    } else {
        let s = Schedule {
            frequency: a.every.unwrap_or_default(),
            time: a.time.unwrap_or_default(),
            day: a.day.map(|d| d.to_ascii_uppercase()),
        };
        schedule::install(&job.name, &s)?;
        println!("Scheduled '{}': {}.", job.name, s.describe());
        job.schedule = Some(s);
    }
    cfg.save()?;
    Ok(0)
}

fn import_ini(path: PathBuf, name: Option<String>, dest: Option<String>) -> Result<i32> {
    let mut cfg = Config::load()?;
    let wanted = name.unwrap_or_else(|| ini_import::name_from_path(&path));
    config::validate_job_name(&wanted)?;
    let mut job = ini_import::import(&path, &cfg.unique_name(&wanted))?;
    if let Some(d) = dest {
        job.destination = d;
    }
    println!(
        "Imported '{}' with {} files and folders. Destination: {}",
        job.name,
        job.sources.len(),
        job.destination
    );
    cfg.jobs.push(job);
    cfg.save()?;
    Ok(0)
}

fn update(install: bool) -> Result<i32> {
    println!("Checking {} for updates...", updater::repo_url());
    let Some(info) = updater::check()? else {
        println!("SafeHarbor {} is up to date.", config::VERSION);
        return Ok(0);
    };
    println!("{} ({}) is available: {}", info.title(), info.latest, info.release.html_url);
    if !install {
        println!("Run `safeharbor update --install` to download and install it.");
        return Ok(0);
    }
    let mut last = 0u64;
    let path = updater::download(&info, &mut |done, total| {
        if done - last >= 1024 * 1024 || done == total {
            last = done;
            print!("\rDownloading {} of {}", human_bytes(done), human_bytes(total));
        }
    })?;
    println!();
    updater::install(&path, false)?;
    println!("Installed {}.", info.latest);
    Ok(0)
}
