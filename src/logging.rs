//! Run logging. Two sinks:
//!  - a live callback the UI/CLI shows as the job runs, and
//!  - a timestamped file under `%APPDATA%\SafeHarbor\logs` kept for later.

use anyhow::Result;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warning => "WARN",
            Level::Error => "ERROR",
        }
    }
}

/// A line handed to the live sink.
pub struct Entry<'a> {
    pub level: Level,
    pub message: &'a str,
}

/// Where live log lines go while a job runs.
pub trait Sink: Send {
    fn line(&mut self, entry: Entry<'_>);
}

/// Discards live lines (used for non-interactive runs that only want the file).
pub struct NullSink;
impl Sink for NullSink {
    fn line(&mut self, _entry: Entry<'_>) {}
}

/// Prints to stdout/stderr (the CLI).
pub struct StdoutSink;
impl Sink for StdoutSink {
    fn line(&mut self, entry: Entry<'_>) {
        match entry.level {
            Level::Error => eprintln!("[{}] {}", entry.level.tag(), entry.message),
            _ => println!("[{}] {}", entry.level.tag(), entry.message),
        }
    }
}

/// Collects log lines and writes them to a file, counts warnings/errors, and forwards
/// each line to a live sink. One `RunLog` per job run.
pub struct RunLog {
    file: Mutex<File>,
    path: PathBuf,
    sink: Mutex<Box<dyn Sink>>,
    warnings: std::sync::atomic::AtomicU32,
    errors: std::sync::atomic::AtomicU32,
}

impl RunLog {
    /// Start a new log file named for the job and the current time.
    pub fn start(job_name: &str, sink: Box<dyn Sink>) -> Result<Self> {
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
        let safe: String = job_name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let path = paths::logs_dir()?.join(format!("{safe}_{stamp}.log"));
        let mut file = File::create(&path)?;
        writeln!(file, "SafeHarbor log — job \"{job_name}\" — {stamp}")?;
        Ok(Self {
            file: Mutex::new(file),
            path,
            sink: Mutex::new(sink),
            warnings: 0.into(),
            errors: 0.into(),
        })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn log(&self, level: Level, message: impl AsRef<str>) {
        use std::sync::atomic::Ordering::Relaxed;
        let message = message.as_ref();
        match level {
            Level::Warning => {
                self.warnings.fetch_add(1, Relaxed);
            }
            Level::Error => {
                self.errors.fetch_add(1, Relaxed);
            }
            Level::Info => {}
        }
        let ts = chrono::Local::now().format("%H:%M:%S");
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{ts} [{}] {message}", level.tag());
        }
        if let Ok(mut s) = self.sink.lock() {
            s.line(Entry { level, message });
        }
    }

    pub fn info(&self, m: impl AsRef<str>) {
        self.log(Level::Info, m);
    }
    pub fn warn(&self, m: impl AsRef<str>) {
        self.log(Level::Warning, m);
    }
    pub fn error(&self, m: impl AsRef<str>) {
        self.log(Level::Error, m);
    }

    pub fn warnings(&self) -> u32 {
        self.warnings.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn errors(&self) -> u32 {
        self.errors.load(std::sync::atomic::Ordering::Relaxed)
    }
}
