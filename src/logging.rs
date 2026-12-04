//! A small logger: one file per day in `%APPDATA%\SafeHarbor\logs`, kept for
//! 30 days. Lines look like `2026-12-04 21:30:00 [SafeHarbor] INFO  message`.

use crate::config::{logs_dir, APP_NAME};
use anyhow::{Context, Result};
use log::{Level, LevelFilter, Metadata, Record};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const KEEP_DAYS: u64 = 30;

struct Logger {
    file: Mutex<File>,
    console: bool,
}

impl log::Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        // Our own messages from Info up; other crates only when something is wrong.
        if m.target().starts_with("safeharbor") {
            m.level() <= Level::Info
        } else {
            m.level() <= Level::Warn
        }
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!(
            "{} [{APP_NAME}] {:<5} {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            r.level(),
            r.args()
        );
        if self.console && r.level() <= Level::Warn {
            eprint!("{line}");
        }
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        if let Ok(mut f) = self.file.lock() {
            let _ = f.flush();
        }
    }
}

/// Starts logging. Returns the path of today's log file.
pub fn init(console: bool) -> Result<PathBuf> {
    let dir = logs_dir();
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    prune(&dir);
    let path = dir.join(format!("safeharbor_{}.log", chrono::Local::now().format("%Y-%m-%d")));
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    let logger = Logger { file: Mutex::new(file), console };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    Ok(path)
}

fn prune(dir: &std::path::Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let cutoff = SystemTime::now() - Duration::from_secs(KEEP_DAYS * 24 * 3600);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("safeharbor_") && name.ends_with(".log")) {
            continue;
        }
        if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
            if m < cutoff {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}
