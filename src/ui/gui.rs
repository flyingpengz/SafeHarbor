//! The windowed SafeHarbor interface, built on egui/eframe.
//!
//! Clean-room: the look here — a teal "harbor" palette, a painted gradient banner, a mode chooser
//! and grouped tick-rows with hand-drawn category glyphs — is SafeHarbor's own design. No art,
//! colour, text or layout is taken from any other program; the only things borrowed are features
//! (a backup tool that asks whether you're backing up / restoring / transferring, over a tick-list
//! of well-known locations), which are ideas, not expression.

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
const GLYPH: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

fn cat_color(c: Category) -> Color32 {
    match c {
        Category::PersonalFolders => Color32::from_rgb(0x3B, 0x82, 0xC4),
        Category::WebBrowsers => Color32::from_rgb(0xE1, 0x7A, 0x2B),
        Category::Mail => Color32::from_rgb(0x8E, 0x5B, 0xC9),
        Category::Cloud => Color32::from_rgb(0x2A, 0x9D, 0xB5),
        Category::Office => Color32::from_rgb(0x3F, 0xA6, 0x5C),
        Category::Developer => Color32::from_rgb(0x4E, 0x63, 0x8A),
        Category::Chat => Color32::from_rgb(0x2E, 0xA6, 0x87),
        Category::Games => Color32::from_rgb(0xC9, 0x5C, 0x8A),
        Category::Misc => Color32::from_rgb(0x7A, 0x86, 0x90),
        Category::Public => Color32::from_rgb(0xB5, 0x7A, 0x2A),
        Category::Credentials => Color32::from_rgb(0xC8, 0x4A, 0x4A),
    }
}

const CAT_ORDER: &[Category] = &[
    Category::PersonalFolders,
    Category::WebBrowsers,
    Category::Mail,
    Category::Cloud,
    Category::Office,
    Category::Developer,
    Category::Chat,
    Category::Games,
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

struct GuiSink(Arc<Shared>);
impl Sink for GuiSink {
    fn line(&mut self, entry: Entry<'_>) {
        if let Ok(mut q) = self.0.queue.lock() {
            q.push((entry.level, entry.message.to_string()));
        }
    }
}

// ---- screens and state ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Home,
    Backup,
    Restore,
    Transfer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BackupTab {
    Items,
    Options,
    Run,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Backup,
    Restore,
    Verify,
    Transfer,
}

struct ItemRow {
    id: &'static str,
    label: &'static str,
    category: Category,
    opt_in: bool,
    checked: bool,
}

pub struct SafeHarborApp {
    screen: Screen,
    tab: BackupTab,
    rows: Vec<ItemRow>,
    job_name: String,
    dest: String,
    as_zip: bool,
    dated: bool,
    exclusions: String,
    finish_sound: Option<PathBuf>,
    play_on_finish: bool,

    restore_zip: Option<PathBuf>,
    restore_into: Option<PathBuf>,

    profiles: Vec<String>,
    from_user: String,
    to_user: String,
    to_is_path: bool,

    shared: Arc<Shared>,
    log_lines: Vec<(Level, String)>,
    status: String,
    op: Option<Op>,
    boat: Option<egui::TextureHandle>,
}

impl SafeHarborApp {
    fn new(ctx: &egui::Context) -> Self {
        let boat = boat_rgba().map(|(rgba, w, h)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            ctx.load_texture("boat", img, egui::TextureOptions::LINEAR)
        });
        let rows: Vec<ItemRow> = items::catalog()
            .into_iter()
            .map(|i| ItemRow {
                id: i.id,
                label: i.label,
                category: i.category,
                opt_in: i.opt_in,
                checked: false,
            })
            .collect();

        let profiles = crate::transfer::list_profiles();
        let me = std::env::var("USERNAME").unwrap_or_default();
        let from_user = if profiles.iter().any(|p| p.eq_ignore_ascii_case(&me)) {
            me
        } else {
            profiles.first().cloned().unwrap_or_default()
        };

        let mut app = SafeHarborApp {
            screen: Screen::Home,
            tab: BackupTab::Items,
            rows,
            job_name: "My backup".to_string(),
            dest: String::new(),
            as_zip: false,
            dated: true,
            exclusions: "*.tmp\n*.ost\n**/node_modules/**\n**/Cache/**\n**/GPUCache/**\n**/Code Cache/**".to_string(),
            finish_sound: None,
            play_on_finish: false,
            restore_zip: None,
            restore_into: None,
            profiles,
            from_user,
            to_user: String::new(),
            to_is_path: false,
            shared: Arc::new(Shared::default()),
            log_lines: Vec::new(),
            status: "Ready.".to_string(),
            op: None,
            boat,
        };
        app.auto_select_present();
        app
    }

    /// Tick every ordinary item whose location actually exists on this machine. Passwords & keys
    /// are left for the user to opt into — they're sensitive, and resolving them does real work.
    fn auto_select_present(&mut self) {
        let mut found = 0;
        for r in &mut self.rows {
            if r.category == Category::Credentials || r.opt_in {
                continue;
            }
            let present = items::resolve(r.id, "")
                .map(|sources| sources.iter().any(|s| s.path.exists()))
                .unwrap_or(false);
            if present {
                r.checked = true;
                found += 1;
            }
        }
        self.status = format!("Found {found} thing(s) on this PC and ticked them. Add passwords & keys yourself if you want them.");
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

    fn spawn<F>(&mut self, ctx: &egui::Context, op: Op, job_name: String, work: F)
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
        self.op = Some(op);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<String> {
                let sink = Box::new(GuiSink(shared.clone()));
                let log = RunLog::start(&job_name, sink)?;
                work(&log, &shared)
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
            self.tab = BackupTab::Options;
            return;
        }
        let job = self.build_job();
        let name = job.name.clone();
        self.spawn(ctx, Op::Backup, name, move |log, shared| {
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

    fn start_restore(&mut self, ctx: &egui::Context) {
        let (Some(zip), Some(into)) = (self.restore_zip.clone(), self.restore_into.clone()) else {
            self.status = "Choose a backup zip and a folder to restore into.".to_string();
            return;
        };
        let on_conflict = self.build_job().on_conflict;
        self.spawn(ctx, Op::Restore, "restore".to_string(), move |log, _s| {
            let n = engine::restore::restore_zip(&zip, &into, on_conflict, log)?;
            Ok(format!("Restore complete — {n} file(s) written to {}.", into.display()))
        });
    }

    fn start_verify(&mut self, ctx: &egui::Context) {
        let Some(zip) = self.restore_zip.clone() else {
            self.status = "Choose a backup zip to verify.".to_string();
            return;
        };
        self.spawn(ctx, Op::Verify, "verify".to_string(), move |log, _s| {
            let r = engine::verify::verify_zip(&zip, log)?;
            if r.missing_manifest {
                Ok("This zip has no SafeHarbor manifest, so it can't be verified.".to_string())
            } else if r.mismatched.is_empty() {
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

    fn start_transfer(&mut self, ctx: &egui::Context) {
        if self.from_user.trim().is_empty() || self.to_user.trim().is_empty() {
            self.status = "Pick who to copy from and where to copy to.".to_string();
            return;
        }
        if self.checked_count() == 0 {
            self.status = "Tick at least one thing to transfer.".to_string();
            return;
        }
        let job = self.build_job();
        let from = self.from_user.trim().to_string();
        let to = self.to_user.trim().to_string();
        let is_path = self.to_is_path;
        self.spawn(ctx, Op::Transfer, "transfer".to_string(), move |log, _s| {
            let n = crate::transfer::run_transfer(&job, &from, &to, is_path, log)?;
            Ok(format!("Transfer complete — {n} file(s) copied to {to}."))
        });
    }

    fn pump(&mut self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            if !q.is_empty() {
                self.log_lines.append(&mut q);
            }
        }
        let finished = self.shared.finished.lock().ok().and_then(|mut f| f.take());
        if let Some(summary) = finished {
            let was_backup = self.op == Some(Op::Backup);
            let ok = !summary.starts_with("Failed");
            self.status = summary;
            self.op = None;
            if was_backup && ok && self.play_on_finish {
                if let Some(sound) = self.finish_sound.clone() {
                    play_sound(&sound);
                }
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

fn paint_logo(painter: &egui::Painter, center: Pos2) {
    for i in 0..3 {
        let i = i as f32;
        let w = 15.0 - i * 4.0;
        let y = center.y - 9.0 + i * 9.0;
        let s = Stroke::new(2.4, Color32::from_rgb(0x8F, 0xE3, 0xD8));
        painter.line_segment([Pos2::new(center.x - w, y + 4.0), Pos2::new(center.x, y)], s);
        painter.line_segment([Pos2::new(center.x, y), Pos2::new(center.x + w, y + 4.0)], s);
    }
}

/// Draw a simple line-art glyph for a category inside the coloured chip rect `c`.
fn paint_glyph(p: &egui::Painter, c: Rect, cat: Category) {
    let s = Stroke::new(1.5, GLYPH);
    let cen = c.center();
    let seg = |a: Pos2, b: Pos2| p.line_segment([a, b], s);
    match cat {
        Category::PersonalFolders | Category::Public => {
            // folder
            let body = Rect::from_min_max(c.min + egui::vec2(3.0, 6.0), c.max - egui::vec2(3.0, 3.5));
            p.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Inside);
            seg(c.min + egui::vec2(3.0, 6.0), c.min + egui::vec2(6.0, 4.0));
            seg(c.min + egui::vec2(6.0, 4.0), c.min + egui::vec2(9.0, 6.0));
        }
        Category::WebBrowsers => {
            // globe
            let r = c.width() * 0.30;
            p.circle_stroke(cen, r, s);
            seg(Pos2::new(cen.x - r, cen.y), Pos2::new(cen.x + r, cen.y));
            seg(Pos2::new(cen.x, cen.y - r), Pos2::new(cen.x, cen.y + r));
        }
        Category::Mail => {
            // envelope
            let body = Rect::from_min_max(c.min + egui::vec2(3.0, 5.0), c.max - egui::vec2(3.0, 5.0));
            p.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
            seg(body.left_top(), body.center_top() + egui::vec2(0.0, 2.5));
            seg(body.right_top(), body.center_top() + egui::vec2(0.0, 2.5));
        }
        Category::Cloud => {
            // cloud (three puffs on a flat base)
            p.circle_filled(cen + egui::vec2(-3.0, 0.5), 3.0, GLYPH);
            p.circle_filled(cen + egui::vec2(0.5, -1.5), 4.0, GLYPH);
            p.circle_filled(cen + egui::vec2(3.5, 0.5), 3.0, GLYPH);
            p.rect_filled(
                Rect::from_min_max(cen + egui::vec2(-5.5, 0.5), cen + egui::vec2(6.0, 3.5)),
                CornerRadius::same(1),
                GLYPH,
            );
        }
        Category::Office => {
            // document with lines
            let body = Rect::from_min_max(c.min + egui::vec2(4.5, 3.5), c.max - egui::vec2(4.5, 3.0));
            p.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
            for k in 0..3 {
                let y = body.top() + 3.0 + k as f32 * 3.0;
                seg(Pos2::new(body.left() + 2.0, y), Pos2::new(body.right() - 2.0, y));
            }
        }
        Category::Credentials => {
            // key
            let bow = cen + egui::vec2(-2.5, -2.5);
            p.circle_stroke(bow, 3.0, s);
            seg(bow + egui::vec2(2.0, 2.0), c.max - egui::vec2(3.5, 3.5));
            seg(c.max - egui::vec2(5.0, 3.5), c.max - egui::vec2(5.0, 1.5));
            seg(c.max - egui::vec2(3.5, 3.5), c.max - egui::vec2(3.5, 1.8));
        }
        Category::Misc => {
            // four dots
            for (dx, dy) in [(-2.5, -2.5), (2.5, -2.5), (-2.5, 2.5), (2.5, 2.5)] {
                p.circle_filled(cen + egui::vec2(dx, dy), 1.4, GLYPH);
            }
        }
        Category::Developer => {
            // code brackets < >
            seg(cen + egui::vec2(-2.0, -4.0), cen + egui::vec2(-6.0, 0.0));
            seg(cen + egui::vec2(-6.0, 0.0), cen + egui::vec2(-2.0, 4.0));
            seg(cen + egui::vec2(2.0, -4.0), cen + egui::vec2(6.0, 0.0));
            seg(cen + egui::vec2(6.0, 0.0), cen + egui::vec2(2.0, 4.0));
        }
        Category::Chat => {
            // speech bubble
            let body = Rect::from_min_max(c.min + egui::vec2(3.0, 3.5), c.max - egui::vec2(3.0, 5.5));
            p.rect_stroke(body, CornerRadius::same(3), s, StrokeKind::Inside);
            seg(Pos2::new(body.left() + 3.0, body.bottom()), Pos2::new(body.left() + 1.5, body.bottom() + 3.0));
            seg(Pos2::new(body.left() + 1.5, body.bottom() + 3.0), Pos2::new(body.left() + 6.0, body.bottom()));
        }
        Category::Games => {
            // gamepad
            let body = Rect::from_min_max(c.min + egui::vec2(2.5, 6.0), c.max - egui::vec2(2.5, 5.0));
            p.rect_stroke(body, CornerRadius::same(5), s, StrokeKind::Inside);
            seg(cen + egui::vec2(-5.0, 1.0), cen + egui::vec2(-2.0, 1.0));
            seg(cen + egui::vec2(-3.5, -0.5), cen + egui::vec2(-3.5, 2.5));
            p.circle_filled(cen + egui::vec2(3.0, 2.0), 1.3, GLYPH);
            p.circle_filled(cen + egui::vec2(5.0, 0.5), 1.3, GLYPH);
        }
    }
}

/// Draw a backup (0) / restore (1) / transfer (2) action glyph inside the chip rect `c`.
fn paint_action_glyph(p: &egui::Painter, c: Rect, action: u8) {
    let s = Stroke::new(2.0, GLYPH);
    let cen = c.center();
    let seg = |a: Pos2, b: Pos2| p.line_segment([a, b], s);
    match action {
        0 => {
            // down arrow into a tray
            seg(Pos2::new(cen.x, cen.y - 9.0), Pos2::new(cen.x, cen.y + 2.0));
            seg(Pos2::new(cen.x - 4.0, cen.y - 2.0), Pos2::new(cen.x, cen.y + 2.0));
            seg(Pos2::new(cen.x + 4.0, cen.y - 2.0), Pos2::new(cen.x, cen.y + 2.0));
            seg(Pos2::new(cen.x - 8.0, cen.y + 4.0), Pos2::new(cen.x - 8.0, cen.y + 8.0));
            seg(Pos2::new(cen.x - 8.0, cen.y + 8.0), Pos2::new(cen.x + 8.0, cen.y + 8.0));
            seg(Pos2::new(cen.x + 8.0, cen.y + 8.0), Pos2::new(cen.x + 8.0, cen.y + 4.0));
        }
        1 => {
            // circular restore arrow (up arrow out of a tray)
            seg(Pos2::new(cen.x, cen.y + 9.0), Pos2::new(cen.x, cen.y - 2.0));
            seg(Pos2::new(cen.x - 4.0, cen.y + 2.0), Pos2::new(cen.x, cen.y - 2.0));
            seg(Pos2::new(cen.x + 4.0, cen.y + 2.0), Pos2::new(cen.x, cen.y - 2.0));
            seg(Pos2::new(cen.x - 8.0, cen.y - 8.0), Pos2::new(cen.x - 8.0, cen.y - 4.0));
            seg(Pos2::new(cen.x - 8.0, cen.y - 8.0), Pos2::new(cen.x + 8.0, cen.y - 8.0));
            seg(Pos2::new(cen.x + 8.0, cen.y - 8.0), Pos2::new(cen.x + 8.0, cen.y - 4.0));
        }
        _ => {
            // two arrows (transfer): top → , bottom ←
            seg(Pos2::new(cen.x - 8.0, cen.y - 4.0), Pos2::new(cen.x + 8.0, cen.y - 4.0));
            seg(Pos2::new(cen.x + 8.0, cen.y - 4.0), Pos2::new(cen.x + 4.0, cen.y - 7.5));
            seg(Pos2::new(cen.x + 8.0, cen.y - 4.0), Pos2::new(cen.x + 4.0, cen.y - 0.5));
            seg(Pos2::new(cen.x + 8.0, cen.y + 4.0), Pos2::new(cen.x - 8.0, cen.y + 4.0));
            seg(Pos2::new(cen.x - 8.0, cen.y + 4.0), Pos2::new(cen.x - 4.0, cen.y + 0.5));
            seg(Pos2::new(cen.x - 8.0, cen.y + 4.0), Pos2::new(cen.x - 4.0, cen.y + 7.5));
        }
    }
}

fn checkbox_mark(p: &egui::Painter, rect: Rect, checked: bool) {
    if checked {
        p.rect_filled(rect, CornerRadius::same(4), ACCENT);
        let c = rect.center();
        let s = Stroke::new(2.0, Color32::WHITE);
        p.line_segment([c + egui::vec2(-4.0, 0.0), c + egui::vec2(-1.0, 3.0)], s);
        p.line_segment([c + egui::vec2(-1.0, 3.0), c + egui::vec2(4.0, -3.5)], s);
    } else {
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.4, BORDER), StrokeKind::Inside);
    }
}

/// One tick-row: a coloured category chip with a glyph, a label, and a check box, with hover /
/// selected highlighting. Returns true if clicked this frame.
fn item_row(ui: &mut egui::Ui, checked: &mut bool, accent: Color32, cat: Category, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
    let p = ui.painter();
    if *checked {
        p.rect_filled(rect, CornerRadius::same(6), ROW_SEL);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), ROW_HOVER);
    }
    let chip = Rect::from_center_size(Pos2::new(rect.left() + 17.0, rect.center().y), egui::vec2(18.0, 18.0));
    p.rect_filled(chip, CornerRadius::same(4), accent);
    paint_glyph(p, chip, cat);
    p.text(
        Pos2::new(rect.left() + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        TEXT,
    );
    let box_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), egui::vec2(16.0, 16.0));
    checkbox_mark(p, box_rect, *checked);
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
        .min_size(egui::vec2(120.0, 34.0));
    ui.add_enabled(enabled, btn)
}

fn ghost_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(text).color(ACCENT_HOVER).size(14.0))
        .fill(PANEL)
        .stroke(Stroke::new(1.2, ACCENT))
        .corner_radius(CornerRadius::same(7))
        .min_size(egui::vec2(96.0, 32.0));
    ui.add(btn)
}

fn styled_check(ui: &mut egui::Ui, value: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
        checkbox_mark(ui.painter(), rect, *value);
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

fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

// ---- the app ----------------------------------------------------------------------------------

impl eframe::App for SafeHarborApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.pump();
        let ctx = ui.ctx().clone();

        egui::Panel::top("header")
            .resizable(false)
            .exact_size(72.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let rect = ui.max_rect();
                paint_gradient(ui.painter(), rect, HEADER_TOP, HEADER_BOT);
                if let Some(boat) = &self.boat {
                    let bs = 46.0;
                    let br = Rect::from_center_size(Pos2::new(rect.left() + 38.0, rect.center().y), egui::vec2(bs, bs));
                    ui.painter().image(
                        boat.id(),
                        br,
                        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    paint_logo(ui.painter(), Pos2::new(rect.left() + 36.0, rect.center().y));
                }
                let p = ui.painter();
                p.text(
                    Pos2::new(rect.left() + 70.0, rect.center().y - 9.0),
                    Align2::LEFT_CENTER,
                    "SafeHarbor",
                    FontId::proportional(24.0),
                    Color32::WHITE,
                );
                p.text(
                    Pos2::new(rect.left() + 72.0, rect.center().y + 13.0),
                    Align2::LEFT_CENTER,
                    "Back up what matters. Put it back when it counts.",
                    FontId::proportional(12.5),
                    SUBTITLE,
                );
            });

        // Sub-navigation strip (not on the Home chooser).
        if self.screen != Screen::Home {
            egui::Panel::top("subnav")
                .resizable(false)
                .frame(egui::Frame::NONE.fill(PANEL).inner_margin(Margin::symmetric(14, 7)))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("‹ Home").size(13.5).color(MUTED))
                                    .fill(PANEL)
                                    .corner_radius(CornerRadius::same(7)),
                            )
                            .clicked()
                        {
                            self.screen = Screen::Home;
                        }
                        ui.add_space(6.0);
                        match self.screen {
                            Screen::Backup => {
                                for (tab, name) in
                                    [(BackupTab::Items, "Items"), (BackupTab::Options, "Options"), (BackupTab::Run, "Run")]
                                {
                                    let selected = self.tab == tab;
                                    let b = egui::Button::new(
                                        egui::RichText::new(name)
                                            .size(14.5)
                                            .color(if selected { ACCENT_HOVER } else { MUTED })
                                            .strong(),
                                    )
                                    .fill(if selected { ROW_SEL } else { PANEL })
                                    .corner_radius(CornerRadius::same(7))
                                    .min_size(egui::vec2(84.0, 30.0));
                                    if ui.add(b).clicked() {
                                        self.tab = tab;
                                    }
                                }
                            }
                            Screen::Restore => {
                                ui.label(egui::RichText::new("Restore a backup").size(15.0).strong().color(TEXT));
                            }
                            Screen::Transfer => {
                                ui.label(egui::RichText::new("Transfer to another user").size(15.0).strong().color(TEXT));
                            }
                            Screen::Home => {}
                        }
                    });
                });
        }

        egui::Panel::bottom("status")
            .resizable(false)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(Margin::symmetric(14, 7)))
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
            .show(ui, |ui| match self.screen {
                Screen::Home => self.home_screen(ui),
                Screen::Backup => match self.tab {
                    BackupTab::Items => self.items_tab(ui),
                    BackupTab::Options => self.options_tab(ui),
                    BackupTab::Run => self.run_tab(ui, &ctx),
                },
                Screen::Restore => self.restore_screen(ui, &ctx),
                Screen::Transfer => self.transfer_screen(ui, &ctx),
            });

        if self.is_running() {
            ctx.request_repaint();
        }
    }
}

impl SafeHarborApp {
    fn home_screen(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(egui::RichText::new("What would you like to do?").size(18.0).strong().color(TEXT));
        ui.add_space(14.0);

        let choices = [
            (Screen::Backup, 0u8, ACCENT, "Back up", "Copy your files somewhere safe."),
            (Screen::Restore, 1u8, Color32::from_rgb(0x3B, 0x82, 0xC4), "Restore", "Put a backup back where it belongs."),
            (Screen::Transfer, 2u8, Color32::from_rgb(0xB5, 0x7A, 0x2A), "Transfer", "Move one user's data to another."),
        ];
        for (screen, action, accent, title, sub) in choices {
            if self.choice_row(ui, action, accent, title, sub) {
                self.screen = screen;
            }
            ui.add_space(10.0);
        }
    }

    fn choice_row(&self, ui: &mut egui::Ui, action: u8, accent: Color32, title: &str, sub: &str) -> bool {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 82.0), Sense::click());
        let p = ui.painter();
        let (fill, border) = if resp.hovered() { (ROW_SEL, ACCENT) } else { (CARD, BORDER) };
        p.rect_filled(rect, CornerRadius::same(12), fill);
        p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, border), StrokeKind::Inside);
        let chip = Rect::from_center_size(Pos2::new(rect.left() + 48.0, rect.center().y), egui::vec2(46.0, 46.0));
        p.rect_filled(chip, CornerRadius::same(12), accent);
        paint_action_glyph(p, chip, action);
        p.text(
            Pos2::new(rect.left() + 90.0, rect.center().y - 11.0),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(17.0),
            TEXT,
        );
        p.text(
            Pos2::new(rect.left() + 90.0, rect.center().y + 12.0),
            Align2::LEFT_CENTER,
            sub,
            FontId::proportional(12.5),
            MUTED,
        );
        p.text(
            Pos2::new(rect.right() - 16.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "›",
            FontId::proportional(22.0),
            MUTED,
        );
        resp.clicked()
    }

    fn items_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Tick what you want backed up").size(16.0).strong().color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(ui, "None").clicked() {
                    for r in &mut self.rows {
                        r.checked = false;
                    }
                }
                if ghost_button(ui, "All").clicked() {
                    for r in &mut self.rows {
                        r.checked = true;
                    }
                }
                ui.label(egui::RichText::new(format!("{} selected", self.checked_count())).color(MUTED));
            });
        });
        ui.add_space(8.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for &cat in CAT_ORDER {
                if !self.rows.iter().any(|r| r.category == cat) {
                    continue;
                }
                card_frame()
                    .outer_margin(Margin { top: 0, bottom: 8, left: 0, right: 0 })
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
                        ui.add_space(4.0);
                        let color = cat_color(cat);
                        for row in self.rows.iter_mut().filter(|r| r.category == cat) {
                            item_row(ui, &mut row.checked, color, cat, row.label);
                        }
                    });
            }
        });
    }

    fn options_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card_frame().show(ui, |ui| {
                ui.label(egui::RichText::new("Backup name").size(13.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.add(egui::TextEdit::singleline(&mut self.job_name).desired_width(f32::INFINITY));
                ui.add_space(12.0);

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
                ui.add_space(12.0);

                ui.label(egui::RichText::new("How it's stored").size(13.0).strong().color(TEXT));
                ui.add_space(6.0);
                styled_check(ui, &mut self.as_zip, "Pack into a single .zip (carries a checksum for every file)");
                styled_check(ui, &mut self.dated, "Make a fresh dated backup each run");
                ui.add_space(12.0);

                ui.label(egui::RichText::new("Skip files matching").size(13.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.label(egui::RichText::new("one glob per line, e.g. *.tmp or **/node_modules/**").size(11.5).color(MUTED));
                ui.add_space(4.0);
                ui.add(egui::TextEdit::multiline(&mut self.exclusions).desired_rows(3).desired_width(f32::INFINITY));
            });

            ui.add_space(10.0);
            card_frame().show(ui, |ui| {
                ui.label(egui::RichText::new("Finish sound").size(13.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("Play a .wav when a backup finishes — pick any you like.")
                        .size(11.5)
                        .color(MUTED),
                );
                ui.add_space(6.0);
                styled_check(ui, &mut self.play_on_finish, "Play a sound when a backup finishes");
                ui.horizontal(|ui| {
                    let label = self
                        .finish_sound
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "(no sound chosen)".to_string());
                    if ghost_button(ui, "Choose…").clicked() {
                        if let Some(f) = rfd::FileDialog::new().add_filter("Wave sound", &["wav"]).pick_file() {
                            self.finish_sound = Some(f);
                            self.play_on_finish = true;
                        }
                    }
                    if ghost_button(ui, "Test").clicked() {
                        if let Some(s) = &self.finish_sound {
                            play_sound(s);
                        }
                    }
                    ui.label(egui::RichText::new(label).size(13.0).color(MUTED));
                });
            });
        });
    }

    fn run_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.is_running();
        ui.horizontal(|ui| {
            if primary_button(ui, "Back up now", !running).clicked() {
                self.start_backup(ctx);
            }
            ui.label(
                egui::RichText::new(format!("{} item(s) ticked → {}", self.checked_count(),
                    if self.dest.trim().is_empty() { "no destination yet".to_string() } else { self.dest.trim().to_string() }))
                    .size(13.0)
                    .color(MUTED),
            );
        });
        ui.add_space(10.0);
        self.progress_and_log(ui, running);
    }

    fn restore_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.is_running();
        card_frame().show(ui, |ui| {
            ui.label(egui::RichText::new("Backup to restore").size(13.0).strong().color(TEXT));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let z = self.restore_zip.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "(choose a .zip)".to_string());
                if ghost_button(ui, "Choose zip…").clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("SafeHarbor zip", &["zip"]).pick_file() {
                        self.restore_zip = Some(f);
                    }
                }
                ui.label(egui::RichText::new(z).size(13.0).color(MUTED));
            });
            ui.add_space(10.0);
            ui.label(egui::RichText::new("Restore into").size(13.0).strong().color(TEXT));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let d = self.restore_into.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "(choose a folder)".to_string());
                if ghost_button(ui, "Browse…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.restore_into = Some(dir);
                    }
                }
                ui.label(egui::RichText::new(d).size(13.0).color(MUTED));
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Restore", !running).clicked() {
                    self.start_restore(ctx);
                }
                if ghost_button(ui, "Verify only").clicked() && !running {
                    self.start_verify(ctx);
                }
            });
        });
        ui.add_space(10.0);
        self.progress_and_log(ui, running);
    }

    fn transfer_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.is_running();
        card_frame().show(ui, |ui| {
            ui.label(egui::RichText::new("From this user").size(13.0).strong().color(TEXT));
            ui.add_space(4.0);
            let profiles = self.profiles.clone();
            egui::ComboBox::from_id_salt("from_user")
                .selected_text(if self.from_user.is_empty() { "(choose)".to_string() } else { self.from_user.clone() })
                .show_ui(ui, |ui| {
                    for prof in &profiles {
                        ui.selectable_value(&mut self.from_user, prof.clone(), prof);
                    }
                });
            ui.add_space(10.0);
            ui.label(egui::RichText::new("To").size(13.0).strong().color(TEXT));
            ui.add_space(4.0);
            styled_check(ui, &mut self.to_is_path, "Copy to a folder instead of another user account");
            ui.horizontal(|ui| {
                if self.to_is_path {
                    ui.add(egui::TextEdit::singleline(&mut self.to_user).hint_text("e.g. D:\\NewPC").desired_width(ui.available_width() - 110.0));
                    if ghost_button(ui, "Browse…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.to_user = dir.display().to_string();
                        }
                    }
                } else {
                    ui.add(egui::TextEdit::singleline(&mut self.to_user).hint_text("target user name").desired_width(220.0));
                }
            });
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(format!("Transfers the {} item(s) ticked on the Back up tab.", self.checked_count()))
                    .size(12.5)
                    .color(MUTED),
            );
            ui.add_space(10.0);
            if primary_button(ui, "Transfer", !running).clicked() {
                self.start_transfer(ctx);
            }
        });
        ui.add_space(10.0);
        self.progress_and_log(ui, running);
    }

    fn progress_and_log(&mut self, ui: &mut egui::Ui, running: bool) {
        let done = self.shared.files_done.load(Relaxed);
        let total = self.shared.files_total.load(Relaxed);
        let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
        let bar = egui::ProgressBar::new(frac)
            .corner_radius(CornerRadius::same(6))
            .fill(ACCENT)
            .text(if total > 0 {
                egui::RichText::new(format!("{done} / {total} files")).color(Color32::WHITE).size(12.0)
            } else {
                egui::RichText::new(if running { "working…" } else { "idle" }).color(TEXT).size(12.0)
            });
        ui.add(bar);
        ui.add_space(10.0);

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
                            ui.label(
                                egui::RichText::new("The log will appear here when something runs.")
                                    .color(Color32::from_rgb(0x6A, 0x7A, 0x82))
                                    .monospace()
                                    .size(12.0),
                            );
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

// ---- finish sound -----------------------------------------------------------------------------

#[cfg(windows)]
fn play_sound(path: &Path) {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = PlaySoundW(PCWSTR(wide.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

#[cfg(not(windows))]
fn play_sound(_path: &Path) {}

// ---- assets: boat icon + Inter font -----------------------------------------------------------

/// Decode the bundled boat PNG into (rgba, width, height).
fn boat_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let bytes = include_bytes!("../../assets/safeharbor.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "inter".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fonts/Inter.ttf"))),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".to_owned());
    ctx.set_fonts(fonts);
}

// ---- launch -----------------------------------------------------------------------------------

/// Launch the window. Returns when the user closes it.
pub fn run() -> anyhow::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([900.0, 640.0])
        .with_min_inner_size([720.0, 500.0])
        .with_title("SafeHarbor");
    if let Some((rgba, width, height)) = boat_rgba() {
        viewport = viewport.with_icon(egui::IconData { rgba, width, height });
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "SafeHarbor",
        options,
        Box::new(|cc| {
            install_fonts(&cc.egui_ctx);
            install_theme(&cc.egui_ctx);
            Ok(Box::new(SafeHarborApp::new(&cc.egui_ctx)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))?;
    Ok(())
}

fn install_theme(ctx: &egui::Context) {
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
