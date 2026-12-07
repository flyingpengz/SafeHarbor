//! SafeHarbor library crate: the backup/restore/transfer engine and everything around it.
//! The `safeharbor` binary (src/main.rs) is a thin shell over [`app::run`]; tests drive these
//! modules directly.

pub mod app;
pub mod cli;
pub mod config;
pub mod email;
pub mod engine;
pub mod exclusions;
pub mod iniimport;
pub mod items;
pub mod logging;
pub mod paths;
pub mod schedule;
pub mod transfer;
pub mod ui;
pub mod updater;
pub mod util;
pub mod vss;
