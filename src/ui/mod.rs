//! The windowed app. SafeHarbor's interface is built with egui/eframe (see `gui`).

use anyhow::Result;

mod gui;

/// Launch the GUI. Returns when the user closes the window.
pub fn run() -> Result<()> {
    gui::run()
}
