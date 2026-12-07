//! The windowed SafeHarbor interface, built on egui/eframe.
//!
//! Clean-room: the look here — a teal "harbor" palette, a painted gradient banner, a three-tab
//! layout and grouped tick-rows — is SafeHarbor's own design. No art, colour, text or layout is
//! taken from any other program; the only thing borrowed is the idea of a backup tool with a
//! tick-list of well-known locations, which is a feature, not an expression.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use eframe::egui;
use egui::{Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Sense, Stroke, StrokeKind};

use crate::config::{DestKind, Job, KnownItem};
use crate::engine::{self, Stats};
use crate::items::{self, Category};
use crate::logging::{Entry, Level, RunLog, Sink};

// ---- SafeHarbor palette (its own colours) -----------------------------------------------------

const HEADER_TOP: Color32 = Color32::from_rgb(0x0E, 0x3A, 0x5C);
const HEADER_BOT: Color32 = Color32::from_rgb(0x1C, 0x6E, 0x8C);
const ACCENT: Color32 = Color32::from_rgb(0x17, 0x9E, 0x8E);
const ACCENT_HOVER: Color32 = Color32::from_rgb(0x12, 0x86, 0x79);
const BG: Color32 = Color32::from_rgb(0xF2, 0xF5, 0xF7);
const PANEL: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
const CARD: Color32 = Color32::from_rgb(0xFB, 0xFC, 0xFD);
const ROW_HOVER: Color32 = Color32::from_rgb(0xE8, 0xF2, 0xF3);
const ROW_SEL: Color32 = Color32::from_rgb(0xDC, 0xEF, 0xEB);
const TEXT: Color32 = Color32::from_rgb(0x1B, 0x2B, 0x34);
const MUTED: Color32 = Color32::from_rgb(0x62, 0x72, 0x7B);
const BORDER: Color32 = Color32::from_rgb(0xC9, 0xD3, 0xD8);
const SUBTITLE: Color32 = Color32::from_rgb(0xCB, 0xE4, 0xEC);
const WARN_COL: Color32 = Color32::from_rgb(0xB5, 0x7A, 0x12);
const ERR_COL: Color32 = Color32::from_rgb(0xC0, 0x3A, 0x3A);

fn cat_color(c: Category) -> Color32 {
    match c {
        Category::PersonalFolders => Color32::from_rgb(0x3B, 0x82, 0xC4),
        Category::WebBrowsers => Color32::from_rgb(0xE1, 0x7A, 0x2B),
        Category::Mail => Color32::from_rgb(0x8E, 0x5B, 0xC9),
        Category::Cloud => Color32::from_rgb(0x2A, 0x9D, 0xB5),
        Category::Office => Color32::from_rgb(0x3F, 0xA6, 0x5C),
        Category::Misc => Color32::from_rgb(0x7A, 0x86, 0x90),
        Category::Public => Color32::from_rgb(0xB5, 0x7A, 0x2A),
        Category::Credentials => Color32::from_rgb(0xC8, 0x4A, 0x4A),
    }
}

// Category display order for the Items tab.
const CAT_ORDER: &[Category] = &[
    Category::PersonalFolders,
    Category::WebBrowsers,
    Category::Mail,
    Category::Cloud,
    Category::Office,
    Category::Credentials,
    Category::Misc,
    Category::Public,
];

// ---- shared state between the UI and a running worker thread ----------------------------------

#[derive(Default)]
struct Shared {
    running: AtomicBool,
    files_done: AtomicU64,
    files_total: AtomicU64,
    queue: Mutex<Vec<(Level, String)>>,
    finished: Mutex<Option<String>>,
}

/// A log sink that funnels live lines into the shared queue for the UI to drain each frame.
struct GuiSink(Arc<Shared>);
impl Sink for GuiSink {
    fn line(&mut self, entry: Entry<'_>) {
        if let Ok(mut q) = self.0.queue.lock() {
            q.push((entry.level, entry.message.to_string()));
        }
    }
}

// ---- tabs and item rows -----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Items,
    Options,
    Run,
}

struct ItemRow {
    id: &'static str,
    label: &'static str,
    category: Category,
    checked: bool,
}

pub struct SafeHarborApp {
    tab: Tab,
    rows: Vec<ItemRow>,
    job_name: String,
    dest: String,
    as_zip: bool,
    dated: bool,
    exclusions: String,
    shared: Arc<Shared>,
    log_lines: Vec<(Level, String)>,
    status: String,
}

impl SafeHarborApp {
    fn new() -> Self {
        let rows = items::catalog()
            .into_iter()
            .map(|i| ItemRow {
                id: i.id,
                label: i.label,
                category: i.category,
                checked: false,
            })
            .collect();
        let mut app = SafeHarborApp {
            tab: Tab::Items,
            rows,
            job_name: "My backup".to_string(),
            dest: String::new(),
            as_zip: false,
            dated: true,
            exclusions: "*.tmp\n**/node_modules/**".to_string(),
            shared: Arc::new(Shared::default()),
            log_lines: Vec::new(),
            status: "Ready.".to_string(),
        };
        // Sensible first-run defaults so the empty state isn't bleak-empty.
        for r in &mut app.rows {
            if matches!(r.id, "documents" | "desktop" | "pictures") {
                r.checked = true;
            }
        }
        app
    }

    fn is_running(&self) -> bool {
        self.shared.running.load(Relaxed)
    }

    fn checked_count(&self) -> usize {
        self.rows.iter().filter(|r| r.checked).count()
    }

    fn build_job(&self) -> Job {
        let mut job = Job::new(self.job_name.trim(), PathBuf::from(self.dest.trim()));
        job.dest_kind = if self.as_zip { DestKind::Zip } else { DestKind::Folder };
        job.dated_subfolder = self.dated;
        job.known_items = self
            .rows
            .iter()
            .filter(|r| r.checked)
            .map(|r| KnownItem {
                id: r.id.to_string(),
                path_override: String::new(),
            })
            .collect();
        job.exclusions = self
            .exclusions
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        job
    }

    /// Spawn a worker that runs `op` with a fresh RunLog wired to the shared queue.
    fn spawn<F>(&mut self, ctx: &egui::Context, job_name: String, op: F)
    where
        F: FnOnce(&RunLog, &Arc<Shared>) -> anyhow::Result<String> + Send + 'static,
    {
        if self.is_running() {
            return;
        }
        let shared = Arc::new(Shared::default());
        shared.running.store(true, Relaxed);
        self.shared = shared.clone();
        self.log_lines.clear();
        self.status = "Working…".to_string();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<String> {
                let sink = Box::new(GuiSink(shared.clone()));
                let log = RunLog::start(&job_name, sink)?;
                op(&log, &shared)
            };
            let summary = match run() {
                Ok(s) => s,
                Err(e) => format!("Failed: {e:#}"),
            };
            *shared.finished.lock().unwrap() = Some(summary);
            shared.running.store(false, Relaxed);
            ctx.request_repaint();
        });
    }

    fn start_backup(&mut self, ctx: &egui::Context) {
        if self.dest.trim().is_empty() {
            self.status = "Pick a destination on the Options tab first.".to_string();
            self.tab = Tab::Options;
            return;
        }
        let job = self.build_job();
        let name = job.name.clone();
        self.spawn(ctx, name, move |log, shared| {
            let s = shared.clone();
            let mut progress = move |_p: &Path, done: u64, total: u64, _bd: u64, _bt: u64| {
                s.files_done.store(done, Relaxed);
                s.files_total.store(total, Relaxed);
            };
            let stats: Stats = engine::run_backup(&job, log, &mut progress)?;
            Ok(format!(
                "Backup complete — copied {} of {} files ({} warning(s), {} error(s)).",
                stats.files_copied,
                stats.files_total,
                log.warnings(),
                log.errors()
            ))
        });
    }

    fn start_restore(&mut self, ctx: &egui::Context, zip: PathBuf, into: PathBuf) {
        let on_conflict = self.build_job().on_conflict;
        self.spawn(ctx, "restore".to_string(), move |log, _shared| {
            let n = engine::restore::restore_zip(&zip, &into, on_conflict, log)?;
            Ok(format!("Restore complete — {n} file(s) written to {}.", into.display()))
        });
    }

    fn start_verify(&mut self, ctx: &egui::Context, zip: PathBuf) {
        self.spawn(ctx, "verify".to_string(), move |log, _shared| {
            let r = engine::verify::verify_zip(&zip, log)?;
            if r.missing_manifest {
                return Ok("This zip has no SafeHarbor manifest, so it can't be verified.".to_string());
            }
            if r.mismatched.is_empty() {
                Ok(format!("Verify OK — all {} file(s) match their checksums.", r.ok))
            } else {
                Ok(format!(
                    "Verify found problems — {} of {} file(s) failed their checksum.",
                    r.mismatched.len(),
                    r.checked
                ))
            }
        });
    }

    /// Pull finished state and any queued log lines into the UI once per frame.
    fn pump(&mut self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            if !q.is_empty() {
                self.log_lines.append(&mut q);
            }
        }
        if let Ok(mut f) = self.shared.finished.lock() {
            if let Some(summary) = f.take() {
                self.status = summary;
            }
        }
    }
}

// ---- painting helpers -------------------------------------------------------------------------

fn paint_gradient(painter: &egui::Painter, rect: Rect, top: Color32, bot: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bot);
    mesh.colored_vertex(rect.left_bottom(), bot);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// A small "harbor mark": three stacked chevrons suggesting layered, safely-stored copies.
fn paint_logo(painter: &egui::Painter, center: Pos2) {
    for (i, w) in [(0.0, 15.0), (1.0, 11.0), (2.0, 7.0)].iter().map(|&(i, w)| (i, w)) {
        let y = center.y - 9.0 + i * 9.0;
        let s = Stroke::new(2.4, Color32::from_rgb(0x8F, 0xE3, 0xD8));
        painter.line_segment([Pos2::new(center.x - w, y + 4.0), Pos2::new(center.x, y)], s);
        painter.line_segment([Pos2::new(center.x, y), Pos2::new(center.x + w, y + 4.0)], s);
    }
}

/// One tick-row: coloured category chip, label, and a right-aligned check box, with a hover /
/// selected background. Returns true if the row was clicked this frame.
fn item_row(ui: &mut egui::Ui, checked: &mut bool, accent: Color32, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
    let painter = ui.painter();
    if *checked {
        painter.rect_filled(rect, CornerRadius::same(6), ROW_SEL);
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), ROW_HOVER);
    }

    // category chip
    let chip = Rect::from_center_size(Pos2::new(rect.left() + 18.0, rect.center().y), egui::vec2(16.0, 16.0));
    painter.rect_filled(chip, CornerRadius::same(4), accent);

    // label
    painter.text(
        Pos2::new(rect.left() + 34.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        TEXT,
    );

    // check box on the right
    let box_rect = Rect::from_center_size(Pos2::new(rect.right() - 16.0, rect.center().y), egui::vec2(16.0, 16.0));
    if *checked {
        painter.rect_filled(box_rect, CornerRadius::same(4), ACCENT);
        let c = box_rect.center();
        let s = Stroke::new(2.0, Color32::WHITE);
        painter.line_segment([c + egui::vec2(-4.0, 0.0), c + egui::vec2(-1.0, 3.0)], s);
        painter.line_segment([c + egui::vec2(-1.0, 3.0), c + egui::vec2(4.0, -3.5)], s);
    } else {
        painter.rect_stroke(box_rect, CornerRadius::same(4), Stroke::new(1.4, BORDER), StrokeKind::Inside);
    }

    if resp.clicked() {
        *checked = !*checked;
        true
    } else {
        false
    }
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).size(14.0).strong())
        .fill(if enabled { ACCENT } else { Color32::from_rgb(0xA7, 0xC9, 0xC4) })
        .corner_radius(CornerRadius::same(7))
        .min_size(egui::vec2(120.0, 36.0));
    ui.add_enabled(enabled, btn)
}

fn ghost_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(text).color(ACCENT_HOVER).size(14.0))
        .fill(PANEL)
        .stroke(Stroke::new(1.2, ACCENT))
        .corner_radius(CornerRadius::same(7))
        .min_size(egui::vec2(120.0, 36.0));
    ui.add(btn)
}

// ---- the app ----------------------------------------------------------------------------------

impl eframe::App for SafeHarborApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.pump();
        let ctx = ui.ctx().clone();

        // Header banner
        egui::Panel::top("header")
            .resizable(false)
            .exact_size(76.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let rect = ui.max_rect();
                paint_gradient(ui.painter(), rect, HEADER_TOP, HEADER_BOT);
                paint_logo(ui.painter(), Pos2::new(rect.left() + 38.0, rect.center().y));
                let p = ui.painter();
                p.text(
                    Pos2::new(rect.left() + 70.0, rect.center().y - 10.0),
                    Align2::LEFT_CENTER,
                    "SafeHarbor",
                    FontId::proportional(26.0),
                    Color32::WHITE,
                );
                p.text(
                    Pos2::new(rect.left() + 72.0, rect.center().y + 14.0),
                    Align2::LEFT_CENTER,
                    "Back up what matters. Put it back when it counts.",
                    FontId::proportional(13.0),
                    SUBTITLE,
                );
            });

        // Tab strip
        egui::Panel::top("tabs")
            .resizable(false)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(Margin::symmetric(14, 8)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (tab, name) in [(Tab::Items, "Items"), (Tab::Options, "Options"), (Tab::Run, "Run")] {
                        let selected = self.tab == tab;
                        let text = egui::RichText::new(name)
                            .size(15.0)
                            .color(if selected { ACCENT_HOVER } else { MUTED })
                            .strong();
                        let btn = egui::Button::new(text)
                            .fill(if selected { ROW_SEL } else { PANEL })
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(96.0, 32.0));
                        if ui.add(btn).clicked() {
                            self.tab = tab;
                        }
                    }
                });
            });

        // Status bar
        egui::Panel::bottom("status")
            .resizable(false)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(Margin::symmetric(14, 8)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dot = if self.is_running() { WARN_COL } else { ACCENT };
                    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, dot);
                    ui.label(egui::RichText::new(&self.status).color(MUTED).size(13.0));
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG).inner_margin(Margin::same(16)))
            .show(ui, |ui| match self.tab {
                Tab::Items => self.items_tab(ui),
                Tab::Options => self.options_tab(ui),
                Tab::Run => self.run_tab(ui, &ctx),
            });

        if self.is_running() {
            ctx.request_repaint();
        }
    }
}

impl SafeHarborApp {
    fn items_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Tick what you want backed up")
                    .size(16.0)
                    .strong()
                    .color(TEXT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(format!("{} selected", self.checked_count())).color(MUTED));
            });
        });
        ui.add_space(8.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for &cat in CAT_ORDER {
                let any = self.rows.iter().any(|r| r.category == cat);
                if !any {
                    continue;
                }
                egui::Frame::NONE
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .outer_margin(Margin { top: 0, bottom: 10, left: 0, right: 0 })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
                            ui.painter().rect_filled(
                                Rect::from_center_size(r.center(), egui::vec2(12.0, 12.0)),
                                CornerRadius::same(3),
                                cat_color(cat),
                            );
                            ui.label(egui::RichText::new(cat.title()).size(14.0).strong().color(TEXT));
                            if cat == Category::Credentials {
                                ui.label(
                                    egui::RichText::new("· reads only your own machine, stays in your backup")
                                        .size(11.5)
                                        .italics()
                                        .color(MUTED),
                                );
                            }
                        });
                        ui.add_space(6.0);
                        let color = cat_color(cat);
                        for row in self.rows.iter_mut().filter(|r| r.category == cat) {
                            item_row(ui, &mut row.checked, color, row.label);
                        }
                    });
            }
        });
    }

    fn options_tab(&mut self, ui: &mut egui::Ui) {
        egui::Frame::NONE
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("Backup name").size(13.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.add(egui::TextEdit::singleline(&mut self.job_name).desired_width(f32::INFINITY));
                ui.add_space(14.0);

                ui.label(egui::RichText::new("Where it goes").size(13.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dest)
                            .hint_text("e.g. E:\\Backups")
                            .desired_width(ui.available_width() - 110.0),
                    );
                    if ghost_button(ui, "Browse…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.dest = dir.display().to_string();
                        }
                    }
                });
                ui.add_space(14.0);

                ui.label(egui::RichText::new("How it's stored").size(13.0).strong().color(TEXT));
                ui.add_space(6.0);
                styled_check(ui, &mut self.as_zip, "Pack into a single .zip (carries a checksum for every file)");
                styled_check(ui, &mut self.dated, "Make a fresh dated backup each run");
                ui.add_space(14.0);

                ui.label(egui::RichText::new("Skip files matching").size(13.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.label(egui::RichText::new("one glob per line, e.g. *.tmp or **/node_modules/**").size(11.5).color(MUTED));
                ui.add_space(4.0);
                ui.add(egui::TextEdit::multiline(&mut self.exclusions).desired_rows(4).desired_width(f32::INFINITY));
            });
    }

    fn run_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.is_running();
        ui.horizontal(|ui| {
            if primary_button(ui, "Back up now", !running).clicked() {
                self.start_backup(ctx);
            }
            if ghost_button(ui, "Restore…").clicked() && !running {
                if let Some(zip) = rfd::FileDialog::new().add_filter("SafeHarbor zip", &["zip"]).pick_file() {
                    if let Some(into) = rfd::FileDialog::new().set_title("Restore into which folder?").pick_folder() {
                        self.start_restore(ctx, zip, into);
                    }
                }
            }
            if ghost_button(ui, "Verify…").clicked() && !running {
                if let Some(zip) = rfd::FileDialog::new().add_filter("SafeHarbor zip", &["zip"]).pick_file() {
                    self.start_verify(ctx, zip);
                }
            }
        });
        ui.add_space(12.0);

        // progress
        let done = self.shared.files_done.load(Relaxed);
        let total = self.shared.files_total.load(Relaxed);
        let frac = if total > 0 { done as f32 / total as f32 } else if running { 0.0 } else { 0.0 };
        let bar = egui::ProgressBar::new(frac)
            .corner_radius(CornerRadius::same(6))
            .fill(ACCENT)
            .text(if total > 0 {
                egui::RichText::new(format!("{done} / {total} files")).color(Color32::WHITE).size(12.0)
            } else {
                egui::RichText::new(if running { "working…" } else { "idle" }).color(TEXT).size(12.0)
            });
        ui.add(bar);
        ui.add_space(12.0);

        // live log
        egui::Frame::NONE
            .fill(Color32::from_rgb(0x12, 0x1A, 0x1F))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.log_lines.is_empty() {
                            ui.label(egui::RichText::new("The log will appear here when a job runs.").color(Color32::from_rgb(0x6A, 0x7A, 0x82)).monospace().size(12.0));
                        }
                        for (lvl, msg) in &self.log_lines {
                            let col = match lvl {
                                Level::Error => ERR_COL,
                                Level::Warning => Color32::from_rgb(0xE0, 0xB1, 0x4A),
                                Level::Info => Color32::from_rgb(0xC6, 0xD2, 0xD8),
                            };
                            ui.label(egui::RichText::new(msg).monospace().size(12.0).color(col));
                        }
                    });
            });
    }
}

fn styled_check(ui: &mut egui::Ui, value: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
        let painter = ui.painter();
        if *value {
            painter.rect_filled(rect, CornerRadius::same(4), ACCENT);
            let c = rect.center();
            let s = Stroke::new(2.0, Color32::WHITE);
            painter.line_segment([c + egui::vec2(-4.0, 0.0), c + egui::vec2(-1.0, 3.0)], s);
            painter.line_segment([c + egui::vec2(-1.0, 3.0), c + egui::vec2(4.0, -3.5)], s);
        } else {
            painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.4, BORDER), StrokeKind::Inside);
        }
        if resp.clicked() {
            *value = !*value;
        }
        ui.add_space(4.0);
        if ui.label(egui::RichText::new(label).size(13.5).color(TEXT)).clicked() {
            *value = !*value;
        }
    });
    ui.add_space(4.0);
}

/// Launch the window. Returns when the user closes it.
pub fn run() -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 640.0])
            .with_min_inner_size([720.0, 500.0])
            .with_title("SafeHarbor"),
        ..Default::default()
    };
    eframe::run_native(
        "SafeHarbor",
        options,
        Box::new(|cc| {
            install_theme(&cc.egui_ctx);
            Ok(Box::new(SafeHarborApp::new()))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))?;
    Ok(())
}

fn install_theme(ctx: &egui::Context) {
    // Apply to both the light and dark base styles so the look is the same whatever the OS theme.
    ctx.all_styles_mut(|style| {
        let mut v = egui::Visuals::light();
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = PANEL;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.widgets.inactive.bg_fill = PANEL;
        v.widgets.inactive.weak_bg_fill = PANEL;
        v.widgets.hovered.bg_fill = ROW_HOVER;
        v.widgets.hovered.weak_bg_fill = ROW_HOVER;
        v.widgets.active.bg_fill = ROW_SEL;
        v.widgets.inactive.corner_radius = CornerRadius::same(6);
        v.widgets.hovered.corner_radius = CornerRadius::same(6);
        v.widgets.active.corner_radius = CornerRadius::same(6);
        style.visuals = v;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
    });
}
