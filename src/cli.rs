//! Command-line surface. Mirrors the kinds of unattended runs the original's switch grammar
//! allowed (backup, restore, transfer, schedule, import, update), in a modern subcommand form.

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "safeharbor", version, about = "Back up, restore, transfer and schedule backups of your files")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Run a backup — either a saved job, or an ad-hoc source/dest.
    Backup {
        /// Name of a saved job to run.
        #[arg(long)]
        job: Option<String>,
        /// Ad-hoc source path (repeatable).
        #[arg(long)]
        source: Vec<PathBuf>,
        /// Ad-hoc destination folder.
        #[arg(long)]
        dest: Option<PathBuf>,
        /// Pack into a zip instead of a folder mirror.
        #[arg(long)]
        zip: bool,
        /// Tick a built-in item by id (repeatable), e.g. `--item desktop --item chrome`.
        #[arg(long = "item")]
        items: Vec<String>,
        /// Run quietly (no live log lines).
        #[arg(long)]
        silent: bool,
    },
    /// Restore a backup.
    Restore {
        /// A `.zip` backup or a backup folder.
        #[arg(long)]
        from: PathBuf,
        /// Where to restore (defaults to the current folder).
        #[arg(long)]
        to: Option<PathBuf>,
    },
    /// Verify a `.zip` backup against its stored checksums.
    Verify {
        #[arg(long)]
        zip: PathBuf,
    },
    /// List saved jobs and known-item ids.
    List,
    /// Import a legacy AutoBackup.ini as a job.
    Import {
        #[arg(long)]
        ini: PathBuf,
        #[arg(long)]
        dest: PathBuf,
        /// Drive letter to substitute for the `!:\` placeholder (e.g. D).
        #[arg(long = "source-drive")]
        source_drive: Option<String>,
        /// Save the imported job to the config.
        #[arg(long)]
        save: bool,
    },
    /// Transfer one user's data to another account or folder.
    Transfer {
        #[arg(long)]
        job: String,
        #[arg(long = "from-user")]
        from_user: String,
        /// Target user name, or a path when --to-path is given.
        #[arg(long)]
        to: String,
        #[arg(long = "to-path")]
        to_path: bool,
    },
    /// Create, list or remove a scheduled run.
    Schedule {
        /// Job name to schedule (omit with --list).
        job: Option<String>,
        #[arg(long)]
        every: Option<String>, // daily | weekly
        #[arg(long)]
        day: Option<String>, // MON..SUN for weekly
        #[arg(long, default_value = "21:00")]
        time: String,
        #[arg(long)]
        remove: bool,
        #[arg(long = "list")]
        list: bool,
    },
    /// Check for and apply an update from GitHub Releases.
    Update {
        /// Only check; don't download.
        #[arg(long)]
        check: bool,
    },
}
