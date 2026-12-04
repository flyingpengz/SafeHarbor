//! The SafeHarbor window (egui): a sidebar with pages for Home, Backup,
//! Restore, Schedule, Activity, Settings and About.

use crate::config::{
    self, ArchiveFormat, Config, ConflictPolicy, Frequency, Job, Schedule, SourceEntry, APP_NAME, PUBLISHER,
    VERSION, WEEKDAYS,
};
use crate::engine::{self, human_bytes, BackupInfo, Progress, Summary};
use crate::{icon_art, ini_import, platform, presets, schedule, updater};
use eframe::egui::{self, Color32, FontId, RichText, Rounding, Stroke, TextStyle, Vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

const ACCENT: Color32 = Color32::from_rgb(30, 136, 180);
const ACCENT_DARK: Color32 = Color32::from_rgb(11, 57, 84);
const ACCENT_SOFT: Color32 = Color32::from_rgb(226, 241, 248);
const PANEL: Color32 = Color32::from_rgb(244, 247, 250);
const BORDER: Color32 = Color32::from_rgb(220, 226, 232);
const MUTED: Color32 = Color32::from_rgb(110, 120, 130);
const DANGER: Color32 = Color32::from_rgb(190, 60, 50);

pub fn run() -> anyhow::Result<()> {
    let icon = egui::IconData { rgba: icon_art::render(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{APP_NAME} {VERSION}"))
            .with_inner_size([1040.0, 680.0])
            .with_min_inner_size([820.0, 560.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(APP_NAME, options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
        .map_err(|e| anyhow::anyhow!("couldn't open the window: {e}"))
}

fn apply_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::light();
    v.panel_fill = PANEL;
    v.window_fill = Color32::WHITE;
    v.extreme_bg_color = Color32::WHITE;
    v.faint_bg_color = Color32::from_rgb(248, 250, 252);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT_SOFT;
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT_DARK);
    v.window_rounding = Rounding::same(10.0);
    v.menu_rounding = Rounding::same(8.0);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.rounding = Rounding::same(6.0);
    }
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(234, 238, 242);
    v.widgets.hovered.weak_bg_fill = ACCENT_SOFT;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    v.extreme_bg_color = Color32::from_rgb(250, 251, 253);
    ctx.set_visuals(v);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size.y = 26.0;
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(24.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.5));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.5));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
    ctx.set_style(style);
}

/// A white rounded panel.
fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::none()
        .fill(Color32::WHITE)
        .rounding(Rounding::same(10.0))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::same(16.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn section_title(ui: &mut egui::Ui, step: Option<&str>, title: &str) {
    ui.horizontal(|ui| {
        if let Some(s) = step {
            ui.label(RichText::new(s).color(Color32::WHITE).background_color(ACCENT).strong());
        }
        ui.label(RichText::new(title).size(17.0).strong().color(ACCENT_DARK));
    });
}

fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(16.0).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .min_size(Vec2::new(170.0, 40.0))
}

fn preset_icon(id: &str) -> &'static str {
    match id {
        "documents" => "📄",
        "desktop" => "🖥",
        "pictures" => "🖼",
        "music" => "🎵",
        "videos" => "🎞",
        "downloads" => "📥",
        "thunderbird" => "📧",
        _ => "🌐",
    }
}

enum Msg {
    Progress(Progress),
    BackupDone(Result<Summary, String>),
    RestoreDone(Result<Summary, String>),
    UpdateChecked { manual: bool, result: Result<Option<updater::UpdateInfo>, String> },
    UpdateBytes(u64, u64),
    UpdateDownloaded(Result<PathBuf, String>),
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Home,
    Backup,
    Restore,
    Schedule,
    Activity,
    Settings,
    About,
}

const PAGES: [(Page, &str, &str); 7] = [
    (Page::Home, "🏠", "Home"),
    (Page::Backup, "💾", "Back up"),
    (Page::Restore, "🔃", "Restore"),
    (Page::Schedule, "🕓", "Schedule"),
    (Page::Activity, "📋", "Activity"),
    (Page::Settings, "⚙", "Settings"),
    (Page::About, "ℹ", "About"),
];

enum Action {
    Select(usize),
    New,
    Import,
    Save,
    Run,
    Delete,
    ApplySchedule,
    RemoveSchedule,
    OpenDestination,
    Go(Page),
}

struct App {
    config: Config,
    saved: Config,
    selected: usize,
    page: Page,
    exclusions_buf: String,
    buf_for: Option<usize>,
    confirm_delete: bool,
    logo: egui::TextureHandle,

    ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    busy: Option<&'static str>,
    cancel: Arc<AtomicBool>,
    files_total: usize,
    files_done: usize,
    bytes_total: u64,
    bytes_done: u64,
    current_file: String,

    log: Vec<String>,
    status: String,
    last_result: Option<(bool, String)>,

    restore_from: String,
    restore_to: String,
    restore_original: bool,
    restore_conflict: ConflictPolicy,
    backups: Vec<BackupInfo>,

    update: Option<updater::UpdateInfo>,
    update_status: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let logo = cc.egui_ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied([128, 128], &icon_art::render(128)),
            egui::TextureOptions::LINEAR,
        );
        let (tx, rx) = channel();
        let (mut config, status) = match Config::load() {
            Ok(c) => (c, "Ready".to_string()),
            Err(e) => (Config::default(), format!("Couldn't read your settings, starting fresh: {e:#}")),
        };
        let saved = config.clone();
        if config.jobs.is_empty() {
            config.jobs.push(Job { presets: vec!["documents".into(), "desktop".into()], ..Job::default() });
        }
        let mut app = App {
            config,
            saved,
            selected: 0,
            page: Page::Home,
            exclusions_buf: String::new(),
            buf_for: None,
            confirm_delete: false,
            logo,
            ctx: cc.egui_ctx.clone(),
            tx,
            rx,
            busy: None,
            cancel: Arc::new(AtomicBool::new(false)),
            files_total: 0,
            files_done: 0,
            bytes_total: 0,
            bytes_done: 0,
            current_file: String::new(),
            log: Vec::new(),
            status,
            last_result: None,
            restore_from: String::new(),
            restore_to: String::new(),
            restore_original: true,
            restore_conflict: ConflictPolicy::KeepNewest,
            backups: Vec::new(),
            update: None,
            update_status: String::new(),
        };
        app.refresh_backups();
        if app.config.settings.check_for_updates {
            app.check_updates(false);
        }
        app
    }

    fn push_log(&mut self, line: String) {
        let stamp = chrono::Local::now().format("%H:%M:%S");
        self.log.push(format!("{stamp}  {line}"));
        if self.log.len() > 5000 {
            self.log.drain(..1000);
        }
    }

    fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Progress(p) => match p {
                    Progress::Message(m) => self.push_log(m),
                    Progress::Warning(w) => self.push_log(format!("Warning: {w}")),
                    Progress::Planned { files, bytes } => {
                        self.files_total = files;
                        self.bytes_total = bytes;
                    }
                    Progress::File { index, path, .. } => {
                        self.files_done = index;
                        self.current_file = path;
                    }
                    Progress::Bytes { done, total } => {
                        self.bytes_done = done;
                        self.bytes_total = self.bytes_total.max(total);
                    }
                },
                Msg::BackupDone(r) | Msg::RestoreDone(r) => {
                    self.busy = None;
                    let (ok, text) = match r {
                        Ok(s) => (s.failed == 0 && !s.cancelled, s.describe()),
                        Err(e) => {
                            self.push_log(format!("Error: {e}"));
                            (false, format!("Failed: {e}"))
                        }
                    };
                    self.status = text.clone();
                    self.last_result = Some((ok, text));
                    self.refresh_backups();
                }
                Msg::UpdateChecked { manual, result } => match result {
                    Ok(Some(info)) => {
                        let skipped = self.config.settings.skipped_version.as_deref() == Some(&info.latest.to_string());
                        self.update_status = format!("Version {} is available.", info.latest);
                        if manual || !skipped {
                            self.update = Some(info);
                        }
                    }
                    Ok(None) => self.update_status = format!("SafeHarbor {VERSION} is up to date."),
                    Err(e) => {
                        self.update_status = format!("Update check failed: {e}");
                        if manual {
                            self.status = self.update_status.clone();
                        }
                    }
                },
                Msg::UpdateBytes(done, total) => {
                    self.bytes_done = done;
                    self.bytes_total = total;
                }
                Msg::UpdateDownloaded(r) => {
                    self.busy = None;
                    match r.and_then(|p| updater::install(&p, true).map_err(|e| format!("{e:#}"))) {
                        Ok(()) => {
                            log::logger().flush();
                            std::process::exit(0);
                        }
                        Err(e) => {
                            self.update_status = format!("Update failed: {e}");
                            self.status = self.update_status.clone();
                        }
                    }
                }
            }
        }
    }

    fn reset_progress(&mut self, what: &'static str) {
        self.busy = Some(what);
        self.cancel.store(false, Ordering::Relaxed);
        self.files_total = 0;
        self.files_done = 0;
        self.bytes_total = 0;
        self.bytes_done = 0;
        self.current_file.clear();
        self.status = format!("{what}...");
    }

    fn check_updates(&mut self, manual: bool) {
        self.update_status = "Checking for updates...".into();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = updater::check().map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::UpdateChecked { manual, result });
            ctx.request_repaint();
        });
    }

    fn download_update(&mut self) {
        let Some(info) = self.update.clone() else { return };
        self.reset_progress("Downloading update");
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = updater::download(&info, &mut |d, t| {
                let _ = tx.send(Msg::UpdateBytes(d, t));
                ctx.request_repaint();
            });
            let _ = tx.send(Msg::UpdateDownloaded(result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn start_backup(&mut self, job: Job) {
        self.reset_progress("Backing up");
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            let result = engine::run_backup(
                &job,
                &mut |p| {
                    let _ = tx.send(Msg::Progress(p));
                    ctx.request_repaint();
                },
                &cancel,
            );
            if let Ok(s) = &result {
                platform::after_backup(&job, s);
            }
            let _ = tx.send(Msg::BackupDone(result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn start_restore(&mut self) {
        let from = PathBuf::from(self.restore_from.trim());
        if from.as_os_str().is_empty() {
            self.status = "Pick a backup to restore first.".into();
            return;
        }
        let to = (!self.restore_original).then(|| PathBuf::from(self.restore_to.trim()));
        if matches!(&to, Some(t) if t.as_os_str().is_empty()) {
            self.status = "Pick a folder to restore into, or choose the original locations.".into();
            return;
        }
        let conflict = self.restore_conflict;
        self.reset_progress("Restoring");
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            let result = engine::run_restore(
                &from,
                to.as_deref(),
                conflict,
                &mut |p| {
                    let _ = tx.send(Msg::Progress(p));
                    ctx.request_repaint();
                },
                &cancel,
            );
            let _ = tx.send(Msg::RestoreDone(result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn refresh_backups(&mut self) {
        self.backups = self.config.jobs.get(self.selected).map(engine::list_backups).unwrap_or_default();
    }

    fn save(&mut self) -> bool {
        match self.config.save() {
            Ok(()) => {
                self.saved = self.config.clone();
                self.status = "Saved".into();
                true
            }
            Err(e) => {
                self.status = format!("Not saved: {e:#}");
                false
            }
        }
    }

    fn handle(&mut self, action: Action) {
        if !matches!(action, Action::Delete) {
            self.confirm_delete = false;
        }
        match action {
            Action::Go(p) => {
                self.page = p;
                if p == Page::Restore {
                    self.refresh_backups();
                }
            }
            Action::Select(i) => {
                self.selected = i;
                self.refresh_backups();
            }
            Action::New => {
                let name = self.config.unique_name("New job");
                self.config.jobs.push(Job { name, ..Job::default() });
                self.selected = self.config.jobs.len() - 1;
            }
            Action::Import => {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("INI job file", &["ini"])
                    .set_title("Import an INI job file")
                    .pick_file()
                else {
                    return;
                };
                let name = self.config.unique_name(&ini_import::name_from_path(&path));
                match ini_import::import(&path, &name) {
                    Ok(job) => {
                        self.status = format!("Imported '{}' with {} entries; check it and save.", job.name, job.sources.len());
                        self.config.jobs.push(job);
                        self.selected = self.config.jobs.len() - 1;
                    }
                    Err(e) => self.status = format!("Import failed: {e:#}"),
                }
            }
            Action::Save => {
                self.save();
            }
            Action::Run => {
                if self.busy.is_some() || !self.save() {
                    return;
                }
                if let Some(job) = self.config.jobs.get(self.selected).cloned() {
                    self.start_backup(job);
                }
            }
            Action::Delete => {
                if !self.confirm_delete {
                    self.confirm_delete = true;
                    return;
                }
                self.confirm_delete = false;
                if self.selected < self.config.jobs.len() {
                    let job = self.config.jobs.remove(self.selected);
                    if job.schedule.is_some() {
                        if let Err(e) = schedule::remove(&job.name) {
                            self.push_log(format!("Couldn't remove the schedule for '{}': {e:#}", job.name));
                        }
                    }
                    self.selected = 0;
                    self.buf_for = None;
                    if self.save() {
                        self.status = format!("Deleted job '{}' (its backups were kept).", job.name);
                    }
                }
            }
            Action::ApplySchedule => {
                if !self.save() {
                    return;
                }
                let Some(job) = self.config.jobs.get(self.selected) else { return };
                let name = job.name.clone();
                self.status = match &job.schedule {
                    Some(s) => match schedule::install(&name, s) {
                        Ok(()) => format!("'{name}' will run {}.", s.describe().to_lowercase()),
                        Err(e) => format!("Couldn't schedule '{name}': {e:#}"),
                    },
                    None => match schedule::remove(&name) {
                        Ok(()) => format!("'{name}' is no longer scheduled."),
                        Err(e) => format!("Couldn't remove the schedule: {e:#}"),
                    },
                };
            }
            Action::RemoveSchedule => {
                if let Some(job) = self.config.jobs.get_mut(self.selected) {
                    job.schedule = None;
                }
                self.handle(Action::ApplySchedule);
            }
            Action::OpenDestination => {
                if let Some(job) = self.config.jobs.get(self.selected) {
                    let p = config::expand_path(&job.destination, job.source_drive.as_deref());
                    let _ = std::fs::create_dir_all(&p);
                    if let Err(e) = open::that(&p) {
                        self.status = format!("Couldn't open {}: {e}", p.display());
                    }
                }
            }
        }
    }

    // ---------- shared pieces ----------

    fn sidebar(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut action = None;
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(38.0)));
            ui.vertical(|ui| {
                ui.label(RichText::new(APP_NAME).size(19.0).strong().color(Color32::WHITE));
                ui.label(RichText::new(format!("v{VERSION}")).small().color(Color32::from_gray(190)));
            });
        });
        ui.add_space(18.0);
        for (page, icon, label) in PAGES {
            let selected = self.page == page;
            let text = RichText::new(format!("{icon}   {label}"))
                .size(15.0)
                .color(if selected { ACCENT_DARK } else { Color32::from_gray(225) });
            let button = egui::Button::new(text)
                .fill(if selected { Color32::WHITE } else { Color32::TRANSPARENT })
                .stroke(Stroke::NONE)
                .min_size(Vec2::new(ui.available_width(), 38.0));
            if ui.add(button).clicked() {
                action = Some(Action::Go(page));
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(10.0);
            ui.label(RichText::new(format!("by {PUBLISHER}")).small().color(Color32::from_gray(170)));
            if self.update.is_some() && ui.add(egui::Button::new(RichText::new("⬆ Update ready").color(Color32::WHITE)).fill(ACCENT)).clicked() {
                action = Some(Action::Go(Page::Settings));
            }
        });
        action
    }

    fn job_picker(&mut self, ui: &mut egui::Ui, with_tools: bool) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Job").color(MUTED));
            let current = self.config.jobs.get(self.selected).map(|j| j.name.clone()).unwrap_or_default();
            egui::ComboBox::from_id_salt("job_picker")
                .width(220.0)
                .selected_text(RichText::new(current).strong())
                .show_ui(ui, |ui| {
                    for (i, j) in self.config.jobs.iter().enumerate() {
                        if ui.selectable_label(i == self.selected, &j.name).clicked() {
                            action = Some(Action::Select(i));
                        }
                    }
                });
            if with_tools {
                if ui.button("+  New").clicked() {
                    action = Some(Action::New);
                }
                if ui.button("Import INI...").clicked() {
                    action = Some(Action::Import);
                }
                let (label, color) = if self.confirm_delete {
                    ("Click again to delete", DANGER)
                } else {
                    ("Delete", MUTED)
                };
                if ui
                    .add_enabled(self.busy.is_none(), egui::Button::new(RichText::new(label).color(color)))
                    .clicked()
                {
                    action = Some(Action::Delete);
                }
            }
        });
        action
    }

    fn progress_card(&mut self, ui: &mut egui::Ui) {
        let Some(what) = self.busy else { return };
        card(ui, |ui| {
            let frac = if self.bytes_total > 0 {
                self.bytes_done as f32 / self.bytes_total as f32
            } else if self.files_total > 0 {
                self.files_done as f32 / self.files_total as f32
            } else {
                0.0
            };
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().color(ACCENT));
                ui.label(RichText::new(what).size(17.0).strong().color(ACCENT_DARK));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if what != "Downloading update" && ui.button("Cancel").clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                        self.status = "Cancelling...".into();
                    }
                });
            });
            ui.add(
                egui::ProgressBar::new(frac.clamp(0.0, 1.0))
                    .fill(ACCENT)
                    .show_percentage()
                    .desired_height(14.0),
            );
            ui.label(
                RichText::new(format!(
                    "{} of {} files  ·  {} of {}",
                    self.files_done,
                    self.files_total,
                    human_bytes(self.bytes_done),
                    human_bytes(self.bytes_total)
                ))
                .color(MUTED),
            );
            if !self.current_file.is_empty() {
                ui.add(egui::Label::new(RichText::new(&self.current_file).small().color(MUTED)).truncate());
            }
        });
        ui.add_space(10.0);
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let Some(info) = &self.update else { return };
        let text = format!("{} ({}) is available.", info.title(), info.latest);
        let latest = info.latest.to_string();
        let (mut install, mut page, mut skip) = (false, false, false);
        egui::Frame::none()
            .fill(ACCENT_SOFT)
            .rounding(Rounding::same(10.0))
            .inner_margin(egui::Margin::same(12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("⬆  {text}")).strong().color(ACCENT_DARK));
                    install = ui.add_enabled(self.busy.is_none(), primary_button("Download and install")).clicked();
                    page = ui.button("Release page").clicked();
                    skip = ui.button("Skip this version").clicked();
                });
            });
        ui.add_space(10.0);
        if install {
            self.download_update();
        }
        if page {
            if let Some(info) = &self.update {
                updater::open_release_page(info);
            }
        }
        if skip {
            self.config.settings.skipped_version = Some(latest);
            self.saved.settings.skipped_version = self.config.settings.skipped_version.clone();
            let mut on_disk = Config::load().unwrap_or_default();
            on_disk.settings.skipped_version = self.config.settings.skipped_version.clone();
            let _ = on_disk.save();
            self.update = None;
        }
    }

    fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
        ui.add_space(4.0);
        ui.label(RichText::new(title).heading().strong().color(ACCENT_DARK));
        ui.label(RichText::new(subtitle).color(MUTED));
        ui.add_space(10.0);
    }

    // ---------- pages ----------

    fn home_page(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut action = None;
        Self::page_header(ui, "Keep your files safe", "Pick what matters, choose where it goes, and let SafeHarbor handle the rest.");
        let job = self.config.jobs.get(self.selected).cloned();
        ui.columns(2, |cols| {
            card(&mut cols[0], |ui| {
                ui.label(RichText::new("💾").size(34.0));
                ui.label(RichText::new("Back up").size(20.0).strong().color(ACCENT_DARK));
                ui.label(RichText::new("Copy your files to a folder or a zip archive.").color(MUTED));
                if let Some(j) = &job {
                    ui.label(format!(
                        "{}: {} locations, {} files and folders",
                        j.name,
                        j.presets.len(),
                        j.sources.len()
                    ));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.busy.is_none(), primary_button("Start backup")).clicked() {
                        action = Some(Action::Run);
                    }
                    if ui.button("Choose what to back up").clicked() {
                        action = Some(Action::Go(Page::Backup));
                    }
                });
            });
            card(&mut cols[1], |ui| {
                ui.label(RichText::new("🔃").size(34.0));
                ui.label(RichText::new("Restore").size(20.0).strong().color(ACCENT_DARK));
                ui.label(RichText::new("Put files back where they were, or anywhere you like.").color(MUTED));
                ui.label(format!("{} backups found for this job", self.backups.len()));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.busy.is_none(), primary_button("Restore files")).clicked() {
                        action = Some(Action::Go(Page::Restore));
                    }
                });
            });
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            section_title(ui, None, "Last result");
            match &self.last_result {
                Some((ok, text)) => {
                    let (mark, color) = if *ok { ("✔", ACCENT) } else { ("⚠", DANGER) };
                    ui.label(RichText::new(format!("{mark}  {text}")).color(color));
                }
                None => {
                    ui.label(RichText::new("Nothing has run yet in this session.").color(MUTED));
                }
            }
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            section_title(ui, None, "Your jobs");
            egui::Grid::new("home_jobs").num_columns(3).spacing([24.0, 6.0]).show(ui, |ui| {
                for j in &self.config.jobs {
                    ui.label(RichText::new(&j.name).strong());
                    ui.label(RichText::new(&j.destination).color(MUTED));
                    ui.label(j.schedule.as_ref().map(|s| s.describe()).unwrap_or_else(|| "Not scheduled".into()));
                    ui.end_row();
                }
            });
        });
        action
    }

    fn backup_page(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        Self::page_header(ui, "Back up", "Tick what you want to keep, then pick where it goes.");
        let mut action = self.job_picker(ui, true);
        ui.add_space(6.0);

        if self.selected >= self.config.jobs.len() {
            self.selected = 0;
        }
        if self.buf_for != Some(self.selected) {
            self.exclusions_buf = self.config.jobs.get(self.selected).map(|j| j.exclusions.join("\n")).unwrap_or_default();
            self.buf_for = Some(self.selected);
        }
        let busy = self.busy.is_some();
        let dirty = self.config != self.saved;
        let Some(job) = self.config.jobs.get_mut(self.selected) else {
            ui.label("Create a job to get started.");
            return action;
        };
        let exclusions_buf = &mut self.exclusions_buf;

        card(ui, |ui| {
            section_title(ui, Some(" 1 "), "What to back up");
            let gap = 8.0;
            let cols = ((ui.available_width() + gap) / (200.0 + gap)).floor().max(1.0) as usize;
            let tile_w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
            for row in presets::PRESETS.chunks(cols) {
                ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for p in row {
                    let on = job.presets.iter().any(|x| x == p.id);
                    let hint = presets::resolve(p.id, job.preset_overrides.get(p.id).map(|s| s.as_str()))
                        .and_then(|r| r.paths.into_iter().next());
                    let found = hint.as_ref().map(|h| h.exists()).unwrap_or(false);
                    let resp = egui::Frame::none()
                        .fill(if on { ACCENT_SOFT } else { Color32::WHITE })
                        .stroke(Stroke::new(if on { 1.5_f32 } else { 1.0 }, if on { ACCENT } else { BORDER }))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(tile_w - 23.0);
                            ui.set_height(40.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(preset_icon(p.id)).size(22.0));
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(RichText::new(p.label).strong());
                                    let sub = if found { "Found on this PC" } else { "Not found" };
                                    ui.label(RichText::new(sub).small().color(MUTED));
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let (mark, color) = if on { ("✔", ACCENT) } else { ("○", BORDER) };
                                    ui.label(RichText::new(mark).size(16.0).color(color));
                                });
                            });
                        })
                        .response
                        .interact(egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let resp = match &hint {
                        Some(h) => resp.on_hover_text(h.display().to_string()),
                        None => resp,
                    };
                    if resp.clicked() {
                        if on {
                            job.presets.retain(|x| x != p.id);
                        } else {
                            job.presets.push(p.id.to_string());
                        }
                    }
                }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }

            ui.add_space(8.0);
            ui.label(RichText::new("Your own files and folders").strong());
            let mut remove = None;
            if job.sources.is_empty() {
                ui.label(RichText::new("None yet. Add any folder or file that isn't covered above.").color(MUTED));
            }
            egui::Grid::new("sources").num_columns(3).striped(true).show(ui, |ui| {
                for (i, s) in job.sources.iter_mut().enumerate() {
                    ui.add(egui::TextEdit::singleline(&mut s.path).desired_width(460.0));
                    ui.checkbox(&mut s.recursive, "Include subfolders");
                    if ui.small_button("✖").on_hover_text("Remove").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = remove {
                job.sources.remove(i);
            }
            ui.horizontal(|ui| {
                if ui.button("📁  Add folders...").clicked() {
                    for p in rfd::FileDialog::new().pick_folders().unwrap_or_default() {
                        job.sources.push(SourceEntry { path: p.to_string_lossy().into_owned(), recursive: true });
                    }
                }
                if ui.button("📄  Add files...").clicked() {
                    for p in rfd::FileDialog::new().pick_files().unwrap_or_default() {
                        job.sources.push(SourceEntry { path: p.to_string_lossy().into_owned(), recursive: false });
                    }
                }
            });
            egui::CollapsingHeader::new("Skip these files").id_salt("exclusions").show(ui, |ui| {
                ui.label(RichText::new("One pattern per line, like *.iso or **/node_modules/**").small().color(MUTED));
                if ui
                    .add(egui::TextEdit::multiline(exclusions_buf).desired_rows(3).desired_width(f32::INFINITY))
                    .changed()
                {
                    job.exclusions = exclusions_buf
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect();
                }
            });
        });

        ui.add_space(10.0);
        card(ui, |ui| {
            section_title(ui, Some(" 2 "), "Where to save it");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut job.destination).desired_width(460.0).hint_text("E:\\Backups"));
                if ui.button("Browse...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        job.destination = p.to_string_lossy().into_owned();
                    }
                }
                if ui.button("Open").clicked() {
                    action = Some(Action::OpenDestination);
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Save as").color(MUTED));
                for f in ArchiveFormat::ALL {
                    ui.selectable_value(&mut job.format, f, f.label());
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut job.timestamped, "New dated backup every run");
                if job.timestamped {
                    ui.label(RichText::new("keep the last").color(MUTED));
                    ui.add(egui::Slider::new(&mut job.keep_last, 0..=50));
                    ui.label(RichText::new("(0 keeps all)").small().color(MUTED));
                }
            });
            egui::CollapsingHeader::new("More options").id_salt("more_options").show(ui, |ui| {
                egui::Grid::new("more").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    ui.label("Job name");
                    ui.text_edit_singleline(&mut job.name);
                    ui.end_row();

                    ui.label("If a file is already there");
                    egui::ComboBox::from_id_salt("conflict")
                        .selected_text(job.conflict.label())
                        .show_ui(ui, |ui| {
                            for c in ConflictPolicy::ALL {
                                ui.selectable_value(&mut job.conflict, c, c.label());
                            }
                        });
                    ui.end_row();

                    ui.label("Source drive");
                    ui.horizontal(|ui| {
                        let mut sd = job.source_drive.clone().unwrap_or_default();
                        if ui.add(egui::TextEdit::singleline(&mut sd).desired_width(40.0)).changed() {
                            job.source_drive = (!sd.trim().is_empty()).then(|| sd.trim().to_string());
                        }
                        ui.label(RichText::new("used for {drive} and !: in paths").small().color(MUTED));
                    });
                    ui.end_row();

                    ui.label("When it's done");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut job.keep_folder_dates, "Keep folder dates");
                        ui.checkbox(&mut job.play_sound, "Play a sound");
                        ui.checkbox(&mut job.shutdown_after, "Shut down the PC");
                    });
                    ui.end_row();
                });
            });
        });

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, primary_button("Start backup")).clicked() {
                action = Some(Action::Run);
            }
            if ui.add_enabled(dirty, egui::Button::new("Save changes").min_size(Vec2::new(120.0, 40.0))).clicked() {
                action = Some(Action::Save);
            }
            if dirty {
                ui.label(RichText::new("Unsaved changes").color(MUTED));
            }
        });
        action
    }

    fn restore_page(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        Self::page_header(ui, "Restore", "Pick a backup and where the files should go.");
        let action = self.job_picker(ui, false);
        ui.add_space(6.0);
        card(ui, |ui| {
            section_title(ui, Some(" 1 "), "Choose a backup");
            let mut pick = None;
            egui::ScrollArea::vertical().max_height(170.0).id_salt("backups").show(ui, |ui| {
                if self.backups.is_empty() {
                    ui.label(RichText::new("No backups found for this job. You can also browse for one below.").color(MUTED));
                }
                for b in self.backups.iter().rev() {
                    let name = b.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let label = match b.size {
                        0 => format!("📁  {name}"),
                        n => format!("🗜  {name}   ({})", human_bytes(n)),
                    };
                    let selected = self.restore_from == b.path.to_string_lossy();
                    if ui.selectable_label(selected, label).on_hover_text(b.path.display().to_string()).clicked() {
                        pick = Some(b.path.to_string_lossy().into_owned());
                    }
                }
            });
            if let Some(p) = pick {
                self.restore_from = p;
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.restore_from).desired_width(420.0).hint_text("Backup .zip or folder"));
                if ui.button("Zip file...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Zip backup", &["zip"]).pick_file() {
                        self.restore_from = p.to_string_lossy().into_owned();
                    }
                }
                if ui.button("Folder...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.restore_from = p.to_string_lossy().into_owned();
                    }
                }
                if ui.button("Refresh").clicked() {
                    self.refresh_backups();
                }
            });
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            section_title(ui, Some(" 2 "), "Where should the files go?");
            ui.radio_value(&mut self.restore_original, true, "Back where they came from");
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.restore_original, false, "Into this folder:");
                ui.add_enabled(!self.restore_original, egui::TextEdit::singleline(&mut self.restore_to).desired_width(320.0));
                if ui.add_enabled(!self.restore_original, egui::Button::new("Browse...")).clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.restore_to = p.to_string_lossy().into_owned();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("If a file is already there").color(MUTED));
                egui::ComboBox::from_id_salt("restore_conflict")
                    .selected_text(self.restore_conflict.label())
                    .show_ui(ui, |ui| {
                        for c in ConflictPolicy::ALL {
                            ui.selectable_value(&mut self.restore_conflict, c, c.label());
                        }
                    });
            });
        });
        ui.add_space(12.0);
        if ui.add_enabled(self.busy.is_none(), primary_button("Start restore")).clicked() {
            self.start_restore();
        }
        action
    }

    fn schedule_page(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        Self::page_header(ui, "Schedule", "Let Windows run your backups for you, even when SafeHarbor is closed.");
        let mut action = self.job_picker(ui, false);
        ui.add_space(6.0);
        let Some(job) = self.config.jobs.get_mut(self.selected) else { return action };
        card(ui, |ui| {
            let mut enabled = job.schedule.is_some();
            if ui.checkbox(&mut enabled, RichText::new("Run this job automatically").strong()).changed() {
                job.schedule = enabled.then(Schedule::default);
            }
            if let Some(s) = job.schedule.as_mut() {
                ui.horizontal(|ui| {
                    for f in Frequency::ALL {
                        ui.selectable_value(&mut s.frequency, f, f.label());
                    }
                    if s.frequency == Frequency::Weekly {
                        ui.label(RichText::new("on").color(MUTED));
                        let day = s.day.get_or_insert_with(|| "MON".into());
                        egui::ComboBox::from_id_salt("day").width(70.0).selected_text(day.as_str()).show_ui(ui, |ui| {
                            for d in WEEKDAYS {
                                ui.selectable_value(day, d.to_string(), d);
                            }
                        });
                    }
                    ui.label(RichText::new("at").color(MUTED));
                    ui.add(egui::TextEdit::singleline(&mut s.time).desired_width(54.0).hint_text("21:00"));
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(primary_button("Apply schedule")).clicked() {
                    action = Some(Action::ApplySchedule);
                }
                if ui.button("Turn off").clicked() {
                    action = Some(Action::RemoveSchedule);
                }
            });
            ui.label(
                RichText::new("Schedules are saved in Windows Task Scheduler under the SafeHarbor folder.")
                    .small()
                    .color(MUTED),
            );
        });
        action
    }

    fn activity_page(&mut self, ui: &mut egui::Ui) {
        Self::page_header(ui, "Activity", "What SafeHarbor has been doing.");
        ui.horizontal(|ui| {
            if ui.button("Open log folder").clicked() {
                let dir = config::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = open::that(dir);
            }
            if ui.button("Clear").clicked() {
                self.log.clear();
            }
        });
        card(ui, |ui| {
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .auto_shrink([false, true])
                .max_height(440.0)
                .show(ui, |ui| {
                if self.log.is_empty() {
                    ui.label(RichText::new("Nothing yet. Run a backup and it'll show up here.").color(MUTED));
                }
                for line in &self.log {
                    let color = if line.contains("Warning:") || line.contains("Error:") { DANGER } else { Color32::from_gray(60) };
                    ui.label(RichText::new(line).monospace().color(color));
                }
            });
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        Self::page_header(ui, "Settings", "Updates and where SafeHarbor keeps its files.");
        card(ui, |ui| {
            section_title(ui, None, "Updates");
            if ui
                .checkbox(&mut self.config.settings.check_for_updates, "Check for updates when SafeHarbor starts")
                .changed()
            {
                self.save();
            }
            ui.horizontal(|ui| {
                if ui.button("Check now").clicked() {
                    self.check_updates(true);
                }
                ui.label(RichText::new(&self.update_status).color(MUTED));
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Updates come from").color(MUTED));
                ui.hyperlink(updater::repo_url());
            });
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            section_title(ui, None, "Settings and logs");
            ui.horizontal(|ui| {
                ui.label(config::data_dir().display().to_string());
                if ui.button("Open").clicked() {
                    let dir = config::data_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = open::that(dir);
                }
            });
        });
    }

    fn about_page(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(96.0)));
            ui.add_space(8.0);
            ui.label(RichText::new(APP_NAME).size(28.0).strong().color(ACCENT_DARK));
            ui.label(RichText::new(format!("Version {VERSION}  ·  by {PUBLISHER}")).color(MUTED));
            ui.add_space(12.0);
            ui.label("Back up your files to a folder or a zip, restore them, and run backups on a schedule.");
            ui.add_space(8.0);
            ui.hyperlink(updater::repo_url());
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        let mut action = None;

        egui::SidePanel::left("nav")
            .exact_width(190.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(ACCENT_DARK).inner_margin(egui::Margin::symmetric(12.0, 8.0)))
            .show(ctx, |ui| {
                if let Some(a) = self.sidebar(ui) {
                    action = Some(a);
                }
            });

        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::none().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(14.0, 6.0)).stroke(Stroke::new(1.0_f32, BORDER)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let text = match self.busy {
                        Some(what) => format!("{what}..."),
                        None => self.status.clone(),
                    };
                    ui.add(egui::Label::new(RichText::new(text).color(MUTED)).truncate());
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(PANEL).inner_margin(egui::Margin::same(22.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    self.update_banner(ui);
                    self.progress_card(ui);
                    let a = match self.page {
                        Page::Home => self.home_page(ui),
                        Page::Backup => self.backup_page(ui),
                        Page::Restore => self.restore_page(ui),
                        Page::Schedule => self.schedule_page(ui),
                        Page::Activity => {
                            self.activity_page(ui);
                            None
                        }
                        Page::Settings => {
                            self.settings_page(ui);
                            None
                        }
                        Page::About => {
                            self.about_page(ui);
                            None
                        }
                    };
                    if a.is_some() {
                        action = a;
                    }
                });
            });

        if let Some(a) = action {
            self.handle(a);
        }
        if self.busy.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}
