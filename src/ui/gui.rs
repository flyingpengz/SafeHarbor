//! The windowed SafeHarbor interface, built on egui/eframe.
//!
//! Clean-room: the look here — a teal "harbor" palette, a painted gradient banner, a mode chooser
//! and a numbered source → items → review wizard — is SafeHarbor's own design. No art, colour,
//! text or layout is taken from any other program; the only things borrowed are features (a tech's
//! backup tool that asks whether you're backing up / restoring / transferring, picks a source drive
//! and user profile, and copies a tick-list of well-known locations), which are ideas, not
//! expression.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use eframe::egui;
use egui::{Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Sense, Stroke, StrokeKind};

use crate::config::{DestKind, Job, KnownItem, OnConflict};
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
const STEP_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xC4);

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

/// The numbered steps of the backup wizard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Source,
    Items,
    Review,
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
    /// A manual path override typed/browsed on the item card (empty = use the default location).
    path_override: String,
}

/// The four item tabs, matching the reference grid.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemTab {
    Users,
    Public,
    Extra,
    Optional,
}

impl ItemTab {
    fn title(self) -> &'static str {
        match self {
            ItemTab::Users => "User's data",
            ItemTab::Public => "Public data",
            ItemTab::Extra => "Extra files and folders",
            ItemTab::Optional => "Optional items",
        }
    }
}

/// Items whose "source" is a generated export rather than a folder — no path field on their card.
const SPECIAL_IDS: &[&str] = &[
    "browser_passwords",
    "wifi_keys",
    "product_keys",
    "env_vars",
    "installed_programs",
    "outlook_profiles",
    "printers_list",
];

fn is_special(id: &str) -> bool {
    SPECIAL_IDS.contains(&id)
}

/// Which tab an item belongs on.
fn tab_of(row: &ItemRow) -> ItemTab {
    match row.id {
        "product_keys" | "wifi_keys" => ItemTab::Public,
        _ if row.category == Category::Public => ItemTab::Public,
        _ if row.category == Category::Credentials || row.opt_in => ItemTab::Optional,
        _ => ItemTab::Users,
    }
}

/// A profile found under the chosen source drive, with its tick state (step ②).
struct ProfilePick {
    name: String,
    checked: bool,
}

pub struct SafeHarborApp {
    screen: Screen,
    step: Step,
    item_tab: ItemTab,
    rows: Vec<ItemRow>,
    extra_files: Vec<String>,
    extra_folders: Vec<String>,

    // Step ① — source
    drives: Vec<String>,
    src_drive: String,
    windows_dir: String,

    // Step ② — profiles
    profiles: Vec<ProfilePick>,

    // Step ③ — destination + options
    dest: String,
    sub_enabled: bool,
    sub_template: String,
    use_vss: bool,
    keep_dates: bool,
    purge: bool,
    on_conflict: OnConflict,
    show_total_size: bool,
    sound_choice: usize,
    finish_sound: Option<PathBuf>,

    job_name: String,

    // Restore
    restore_zip: Option<PathBuf>,
    restore_into: Option<PathBuf>,

    // Transfer (A → B)
    from_user: String,
    to_user: String,
    to_is_path: bool,

    // Cached resolution so we don't hit the disk every frame. `scan` maps a profile name to a map
    // of item id -> (resolved path, exists); it's rebuilt only when `scan_sig` changes (drive,
    // ticked profiles or manual overrides). `free_cache` caches the destination's free space.
    scan: HashMap<String, HashMap<&'static str, (String, bool)>>,
    scan_sig: String,
    free_cache: Option<(String, Option<u64>)>,

    shared: Arc<Shared>,
    log_lines: Vec<(Level, String)>,
    status: String,
    op: Option<Op>,
    boat: Option<egui::TextureHandle>,
}

/// Built-in finish sounds (Windows ships these .wav files). Index 0 = none.
const SOUND_PRESETS: &[(&str, &str)] = &[
    ("No sound", ""),
    ("Chime", r"C:\Windows\Media\chimes.wav"),
    ("Ding", r"C:\Windows\Media\ding.wav"),
    ("Notify", r"C:\Windows\Media\Windows Notify System Generic.wav"),
    ("Tada", r"C:\Windows\Media\tada.wav"),
];
const SOUND_CUSTOM: usize = usize::MAX;

/// Sensible skip patterns applied to every GUI backup (there's no exclusions box in this flow, to
/// match the reference wizard, but routine backups still shouldn't drag in OST caches or the big
/// Electron/Chromium cache folders).
const DEFAULT_EXCLUSIONS: &[&str] = &[
    "*.tmp",
    "*.ost",
    "**/node_modules/**",
    "**/Cache/**",
    "**/GPUCache/**",
    "**/Code Cache/**",
];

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
                path_override: String::new(),
            })
            .collect();

        let drives = available_drives();
        let src_drive = current_drive_root();
        let windows_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());

        let mut app = SafeHarborApp {
            screen: Screen::Home,
            step: Step::Source,
            item_tab: ItemTab::Users,
            rows,
            extra_files: Vec::new(),
            extra_folders: Vec::new(),
            drives,
            src_drive,
            windows_dir,
            profiles: Vec::new(),
            dest: String::new(),
            sub_enabled: false,
            sub_template: r"#DATE#\#COMPUTERNAME#\#PROFILENAME#".to_string(),
            use_vss: true,
            keep_dates: true,
            purge: false,
            on_conflict: OnConflict::Overwrite,
            show_total_size: false,
            sound_choice: 1,
            finish_sound: None,
            job_name: "SafeHarbor backup".to_string(),
            restore_zip: None,
            restore_into: None,
            from_user: String::new(),
            to_user: String::new(),
            to_is_path: false,
            scan: HashMap::new(),
            scan_sig: String::new(),
            free_cache: None,
            shared: Arc::new(Shared::default()),
            log_lines: Vec::new(),
            status: "Ready.".to_string(),
            op: None,
            boat,
        };
        app.reload_profiles();
        app.auto_select_present();
        let a = app.profiles.first().map(|p| p.name.clone()).unwrap_or_default();
        app.from_user = a;
        app
    }

    /// Re-read the user profiles under the chosen source drive, keeping any that were already
    /// ticked. The current user is ticked by default on first load.
    fn reload_profiles(&mut self) {
        let root = self.users_root();
        let me = std::env::var("USERNAME").unwrap_or_default();
        let previously: std::collections::HashMap<String, bool> =
            self.profiles.iter().map(|p| (p.name.clone(), p.checked)).collect();
        let mut found = list_profiles_under(&root);
        found.sort_by_key(|n| n.to_lowercase());
        self.profiles = found
            .into_iter()
            .map(|name| {
                let checked = previously
                    .get(&name)
                    .copied()
                    .unwrap_or_else(|| name.eq_ignore_ascii_case(&me));
                ProfilePick { name, checked }
            })
            .collect();
    }

    /// `<drive>\Users` — the folder the source profiles live under.
    fn users_root(&self) -> PathBuf {
        PathBuf::from(&self.src_drive).join("Users")
    }

    /// Profile root for a named profile on the chosen source drive.
    fn profile_root(&self, name: &str) -> PathBuf {
        self.users_root().join(name)
    }

    /// True when (drive, profile) is this live machine's current user — the fast path where items
    /// resolve against the environment directly, with no re-rooting.
    fn is_current(&self, profile_root: &Path) -> bool {
        std::env::var("USERPROFILE")
            .map(|p| Path::new(&p) == profile_root)
            .unwrap_or(false)
    }

    /// Tick every ordinary item whose location exists for the current user. Passwords & keys are
    /// left for the user to opt into — they're sensitive, and resolving them does real work.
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
        // Installed-programs list is always ticked by default — it's cheap, universally useful on a
        // fresh machine, and techs always want it. Tick it by id (don't resolve: that runs PowerShell).
        if let Some(r) = self.rows.iter_mut().find(|r| r.id == "installed_programs") {
            if !r.checked {
                r.checked = true;
                found += 1;
            }
        }
        self.status =
            format!("Found {found} thing(s) for the current user and ticked them. Add passwords & keys yourself if you want them.");
    }

    fn is_running(&self) -> bool {
        self.shared.running.load(Relaxed)
    }

    fn checked_count(&self) -> usize {
        self.rows.iter().filter(|r| r.checked).count()
    }

    fn checked_profiles(&self) -> Vec<&ProfilePick> {
        self.profiles.iter().filter(|p| p.checked).collect()
    }

    /// Compute the path override that re-roots an item from the current user's profile onto
    /// `profile_root`. Empty means "use the item's default location" (the current-user fast path,
    /// or an item that doesn't live under a user profile, e.g. Public or an export).
    fn reroot_override(&self, id: &str, profile_root: &Path) -> String {
        if self.is_current(profile_root) {
            return String::new();
        }
        let Ok(cur) = std::env::var("USERPROFILE") else {
            return String::new();
        };
        let cur = PathBuf::from(cur);
        let srcs = items::resolve(id, "").unwrap_or_default();
        let Some(first) = srcs.first() else {
            return String::new();
        };
        match first.path.strip_prefix(&cur) {
            Ok(rel) => profile_root.join(rel).to_string_lossy().into_owned(),
            Err(_) => String::new(),
        }
    }

    /// The effective path override for an item against a profile: a manual card override wins,
    /// otherwise the profile re-root (empty for the current-user fast path).
    fn item_override(&self, row: &ItemRow, profile_root: &Path) -> String {
        let manual = row.path_override.trim();
        if !manual.is_empty() {
            return crate::util::expand_env(manual);
        }
        self.reroot_override(row.id, profile_root)
    }

    /// Name of the profile whose paths the item cards show.
    fn display_profile_name(&self) -> String {
        self.checked_profiles()
            .first()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| std::env::var("USERNAME").unwrap_or_default())
    }

    /// The profiles the scan needs to cover: every ticked one, plus the display profile.
    fn scan_profiles(&self) -> Vec<String> {
        let mut profs: Vec<String> = self.checked_profiles().iter().map(|p| p.name.clone()).collect();
        let disp = self.display_profile_name();
        if !profs.iter().any(|p| p.eq_ignore_ascii_case(&disp)) {
            profs.push(disp);
        }
        profs
    }

    /// A signature of everything the scan depends on (NOT which items are ticked — ticking doesn't
    /// change where an item lives). When it changes, the cached resolution is stale.
    fn scan_signature(&self) -> String {
        let mut profs = self.scan_profiles();
        profs.sort();
        let overrides: String = self
            .rows
            .iter()
            .filter(|r| !r.path_override.trim().is_empty())
            .map(|r| format!("{}={};", r.id, r.path_override))
            .collect();
        format!("{}|{}|{}", self.src_drive, profs.join(","), overrides)
    }

    /// Rebuild the resolved-path cache if its signature changed. Resolving touches the disk, so this
    /// is the expensive bit we keep off the per-frame path.
    fn ensure_scan(&mut self) {
        let sig = self.scan_signature();
        if sig == self.scan_sig && !self.scan.is_empty() {
            return;
        }
        let mut map: HashMap<String, HashMap<&'static str, (String, bool)>> = HashMap::new();
        for prof in self.scan_profiles() {
            let root = self.profile_root(&prof);
            let mut per: HashMap<&'static str, (String, bool)> = HashMap::new();
            for r in &self.rows {
                if is_special(r.id) {
                    per.insert(r.id, (String::new(), true));
                    continue;
                }
                let ov = self.item_override(r, &root);
                let (path, exists) = match items::resolve(r.id, &ov) {
                    Ok(s) => (
                        s.first().map(|x| x.path.display().to_string()).unwrap_or_default(),
                        s.iter().any(|x| x.path.exists()),
                    ),
                    Err(_) => (String::new(), false),
                };
                per.insert(r.id, (path, exists));
            }
            map.insert(prof, per);
        }
        self.scan = map;
        self.scan_sig = sig;
    }

    /// Free space at the destination, cached by the dest string so we don't stat the disk each frame.
    fn cached_free(&mut self) -> Option<u64> {
        let dest = self.dest.trim().to_string();
        if self.free_cache.as_ref().map(|(d, _)| d != &dest).unwrap_or(true) {
            let v = if dest.is_empty() { None } else { free_space(Path::new(&dest)) };
            self.free_cache = Some((dest, v));
        }
        self.free_cache.as_ref().and_then(|(_, v)| *v)
    }

    /// Expand the subfolder template for a given profile into a relative path.
    fn expand_subfolder(&self, profile: &str) -> PathBuf {
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let computer = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".to_string());
        let mut out = PathBuf::new();
        for part in self.sub_template.split(['\\', '/']) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let expanded = part
                .replace("#DATE#", &date)
                .replace("#COMPUTERNAME#", &computer)
                .replace("#PROFILENAME#", profile);
            let cleaned = sanitize_component(&expanded);
            if !cleaned.is_empty() {
                out.push(cleaned);
            }
        }
        out
    }

    /// Build one job per selected profile.
    fn build_jobs(&self) -> Vec<Job> {
        let picks: Vec<String> = self.checked_profiles().iter().map(|p| p.name.clone()).collect();
        let multi = picks.len() > 1;
        let base_dest = PathBuf::from(self.dest.trim());
        let mut jobs = Vec::new();
        for profile in picks {
            let root = self.profile_root(&profile);
            let mut dest = base_dest.clone();
            if self.sub_enabled {
                dest = dest.join(self.expand_subfolder(&profile));
            } else if multi {
                dest = dest.join(sanitize_component(&profile));
            }
            let mut job = Job::new(format!("{} - {profile}", self.job_name.trim()), dest);
            job.dest_kind = DestKind::Folder;
            job.dated_subfolder = false;
            job.on_conflict = self.on_conflict;
            job.use_vss = self.use_vss;
            job.keep_folder_dates = self.keep_dates;
            job.keep_last = if self.purge { 1 } else { 0 };
            job.exclusions = DEFAULT_EXCLUSIONS.iter().map(|s| s.to_string()).collect();
            job.known_items = self
                .rows
                .iter()
                .filter(|r| r.checked)
                .map(|r| KnownItem {
                    id: r.id.to_string(),
                    path_override: self.item_override(r, &root),
                })
                .collect();
            jobs.push(job);
        }
        // Arbitrary extra files/folders (the "Extra" tab) ride along on the first job.
        if let Some(first) = jobs.first_mut() {
            for p in self.extra_files.iter().chain(self.extra_folders.iter()) {
                let p = p.trim();
                if !p.is_empty() {
                    first.sources.push(PathBuf::from(p));
                }
            }
        }
        jobs
    }

    /// Resolve the ticked items for every ticked profile into display lines for the review step.
    fn selected_sound(&self) -> Option<PathBuf> {
        if self.sound_choice == SOUND_CUSTOM {
            return self.finish_sound.clone();
        }
        let (_, path) = SOUND_PRESETS.get(self.sound_choice)?;
        if path.is_empty() {
            None
        } else {
            Some(PathBuf::from(path))
        }
    }

    fn sound_label(&self) -> String {
        if self.sound_choice == SOUND_CUSTOM {
            return self
                .finish_sound
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Custom sound…".to_string());
        }
        SOUND_PRESETS
            .get(self.sound_choice)
            .map(|(name, _)| name.to_string())
            .unwrap_or_else(|| "No sound".to_string())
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
            self.status = "Choose a backup location in step 3 first.".to_string();
            return;
        }
        if self.checked_profiles().is_empty() {
            self.status = "Tick at least one source user profile in step 2.".to_string();
            self.step = Step::Source;
            return;
        }
        if self.checked_count() == 0 {
            self.status = "Tick at least one item to back up in step 2.".to_string();
            self.step = Step::Items;
            return;
        }
        let jobs = self.build_jobs();
        let show_size = self.show_total_size;
        let name = self.job_name.trim().to_string();
        self.spawn(ctx, Op::Backup, name, move |log, shared| {
            let mut copied = 0u64;
            let mut total = 0u64;
            let mut warnings = 0;
            let mut errors = 0;
            for job in &jobs {
                if show_size {
                    match engine::resolve_sources(job, log) {
                        Ok(srcs) => {
                            let bytes: u64 = srcs.iter().map(|s| dir_size(&s.path)).sum();
                            log.info(format!("{}: about {}", job.name, crate::util::human_bytes(bytes)));
                        }
                        Err(e) => log.warn(format!("could not size {}: {e}", job.name)),
                    }
                }
                let s = shared.clone();
                let mut progress = move |_p: &Path, done: u64, tot: u64, _bd: u64, _bt: u64| {
                    s.files_done.store(done, Relaxed);
                    s.files_total.store(tot, Relaxed);
                };
                let stats: Stats = engine::run_backup(job, log, &mut progress)?;
                copied += stats.files_copied;
                total += stats.files_total;
                warnings = log.warnings();
                errors = log.errors();
            }
            Ok(format!(
                "Backup complete — copied {copied} of {total} file(s) across {} profile(s) ({warnings} warning(s), {errors} error(s)).",
                jobs.len()
            ))
        });
    }

    fn start_restore(&mut self, ctx: &egui::Context) {
        let (Some(zip), Some(into)) = (self.restore_zip.clone(), self.restore_into.clone()) else {
            self.status = "Choose a backup zip and a folder to restore into.".to_string();
            return;
        };
        let on_conflict = self.on_conflict;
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
            self.status = "Pick a source profile (A) and a target profile (B).".to_string();
            return;
        }
        if self.checked_count() == 0 {
            self.status = "Tick at least one thing to transfer on the backup Items step.".to_string();
            return;
        }
        let mut job = Job::new("transfer", PathBuf::new());
        job.on_conflict = self.on_conflict;
        job.known_items = self
            .rows
            .iter()
            .filter(|r| r.checked)
            .map(|r| KnownItem { id: r.id.to_string(), path_override: String::new() })
            .collect();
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
            if was_backup && ok {
                if let Some(sound) = self.selected_sound() {
                    play_sound(&sound);
                }
            }
        }
    }
}

// ---- small helpers ----------------------------------------------------------------------------

fn current_drive_root() -> String {
    std::env::var("SystemDrive")
        .map(|d| format!("{d}\\"))
        .unwrap_or_else(|_| r"C:\".to_string())
}

fn available_drives() -> Vec<String> {
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if Path::new(&root).exists() {
            out.push(root);
        }
    }
    if out.is_empty() {
        out.push(current_drive_root());
    }
    out
}

fn list_profiles_under(root: &Path) -> Vec<String> {
    let skip = ["Public", "Default", "Default User", "All Users", "defaultuser0"];
    let mut out = Vec::new();
    if let Ok(read) = std::fs::read_dir(root) {
        for e in read.flatten() {
            if e.path().is_dir() {
                let name = e.file_name().to_string_lossy().to_string();
                if !skip.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                    out.push(name);
                }
            }
        }
    }
    out
}

fn sanitize_component(name: &str) -> String {
    name.chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Sum the byte size of a file or directory tree (best effort).
fn dir_size(path: &Path) -> u64 {
    if path.is_file() {
        return path.metadata().map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0;
    if let Ok(read) = std::fs::read_dir(path) {
        for e in read.flatten() {
            let p = e.path();
            if p.is_dir() {
                total += dir_size(&p);
            } else {
                total += p.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    // Walk up to the first existing ancestor (the dest may not exist yet).
    let mut probe = dir.to_path_buf();
    while !probe.exists() {
        probe = probe.parent()?.to_path_buf();
    }
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free: u64 = 0;
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free as *mut u64), None, None).ok()?;
    }
    Some(free)
}

#[cfg(not(windows))]
fn free_space(_dir: &Path) -> Option<u64> {
    None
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

/// Line-art icon for a specific item id, drawn in `col` on a transparent background (for the
/// review list). Falls back to a folder when the id isn't special-cased.
fn paint_item_glyph(p: &egui::Painter, c: Rect, id: &str, col: Color32) {
    let s = Stroke::new(1.6, col);
    let cen = c.center();
    let seg = |a: Pos2, b: Pos2| p.line_segment([a, b], s);
    match id {
        "desktop" => {
            let body = Rect::from_min_max(c.min + egui::vec2(2.0, 3.0), c.max - egui::vec2(2.0, 6.0));
            p.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Inside);
            seg(Pos2::new(cen.x, body.bottom()), Pos2::new(cen.x, body.bottom() + 3.0));
            seg(cen + egui::vec2(-4.0, c.height() * 0.5 - 2.0), cen + egui::vec2(4.0, c.height() * 0.5 - 2.0));
        }
        "documents" | "contacts" | "word_templates" => {
            let body = Rect::from_min_max(c.min + egui::vec2(4.0, 3.0), c.max - egui::vec2(4.0, 3.0));
            p.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
            for k in 0..3 {
                let y = body.top() + 3.5 + k as f32 * 3.0;
                seg(Pos2::new(body.left() + 2.0, y), Pos2::new(body.right() - 2.0, y));
            }
        }
        "pictures" | "camera_roll" | "screenshots" | "wallpaper" => {
            let body = Rect::from_min_max(c.min + egui::vec2(3.0, 4.0), c.max - egui::vec2(3.0, 4.0));
            p.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Inside);
            p.circle_filled(body.min + egui::vec2(3.5, 3.5), 1.6, col);
            seg(body.left_bottom() + egui::vec2(1.0, -1.0), body.center() + egui::vec2(-1.0, 1.0));
            seg(body.center() + egui::vec2(-1.0, 1.0), body.right_bottom() + egui::vec2(-1.0, -1.0));
        }
        "music" => {
            seg(cen + egui::vec2(3.0, -6.0), cen + egui::vec2(3.0, 4.0));
            seg(cen + egui::vec2(3.0, -6.0), cen + egui::vec2(-2.0, -4.5));
            seg(cen + egui::vec2(-2.0, -4.5), cen + egui::vec2(-2.0, 3.0));
            p.circle_filled(cen + egui::vec2(-3.5, 3.5), 2.0, col);
            p.circle_filled(cen + egui::vec2(1.5, 4.5), 2.0, col);
        }
        "videos" | "game_captures" => {
            let body = Rect::from_min_max(c.min + egui::vec2(3.0, 5.0), c.max - egui::vec2(3.0, 5.0));
            p.rect_stroke(body, CornerRadius::same(1), s, StrokeKind::Inside);
            let a = body.left_top() + egui::vec2(3.0, 2.0);
            let b = body.left_bottom() + egui::vec2(3.0, -2.0);
            let tip = Pos2::new(body.right() - 3.0, body.center().y);
            seg(a, b);
            seg(a, tip);
            seg(b, tip);
        }
        "downloads" => {
            seg(Pos2::new(cen.x, cen.y - 6.0), Pos2::new(cen.x, cen.y + 3.0));
            seg(Pos2::new(cen.x - 4.0, cen.y - 1.0), Pos2::new(cen.x, cen.y + 3.0));
            seg(Pos2::new(cen.x + 4.0, cen.y - 1.0), Pos2::new(cen.x, cen.y + 3.0));
            seg(Pos2::new(cen.x - 5.0, cen.y + 6.0), Pos2::new(cen.x + 5.0, cen.y + 6.0));
        }
        "favorites" => {
            // five-point star
            let r = 6.0;
            let mut pts = Vec::new();
            for k in 0..5 {
                let ang = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::TAU / 5.0;
                pts.push(Pos2::new(cen.x + r * ang.cos(), cen.y + r * ang.sin()));
            }
            seg(pts[0], pts[2]);
            seg(pts[2], pts[4]);
            seg(pts[4], pts[1]);
            seg(pts[1], pts[3]);
            seg(pts[3], pts[0]);
        }
        _ => {
            let body = Rect::from_min_max(c.min + egui::vec2(2.0, 5.0), c.max - egui::vec2(2.0, 3.0));
            p.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Inside);
            seg(c.min + egui::vec2(2.0, 5.0), c.min + egui::vec2(5.0, 3.0));
            seg(c.min + egui::vec2(5.0, 3.0), c.min + egui::vec2(9.0, 5.0));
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
            seg(Pos2::new(cen.x, cen.y - 9.0), Pos2::new(cen.x, cen.y + 2.0));
            seg(Pos2::new(cen.x - 4.0, cen.y - 2.0), Pos2::new(cen.x, cen.y + 2.0));
            seg(Pos2::new(cen.x + 4.0, cen.y - 2.0), Pos2::new(cen.x, cen.y + 2.0));
            seg(Pos2::new(cen.x - 8.0, cen.y + 4.0), Pos2::new(cen.x - 8.0, cen.y + 8.0));
            seg(Pos2::new(cen.x - 8.0, cen.y + 8.0), Pos2::new(cen.x + 8.0, cen.y + 8.0));
            seg(Pos2::new(cen.x + 8.0, cen.y + 8.0), Pos2::new(cen.x + 8.0, cen.y + 4.0));
        }
        1 => {
            seg(Pos2::new(cen.x, cen.y + 9.0), Pos2::new(cen.x, cen.y - 2.0));
            seg(Pos2::new(cen.x - 4.0, cen.y + 2.0), Pos2::new(cen.x, cen.y - 2.0));
            seg(Pos2::new(cen.x + 4.0, cen.y + 2.0), Pos2::new(cen.x, cen.y - 2.0));
            seg(Pos2::new(cen.x - 8.0, cen.y - 8.0), Pos2::new(cen.x - 8.0, cen.y - 4.0));
            seg(Pos2::new(cen.x - 8.0, cen.y - 8.0), Pos2::new(cen.x + 8.0, cen.y - 8.0));
            seg(Pos2::new(cen.x + 8.0, cen.y - 8.0), Pos2::new(cen.x + 8.0, cen.y - 4.0));
        }
        _ => {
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

/// A small "…" browse button for item cards and compact fields. Returns true when clicked.
fn tiny_browse(ui: &mut egui::Ui) -> bool {
    ui.add(
        egui::Button::new(egui::RichText::new("…").size(14.0).color(ACCENT_HOVER))
            .fill(PANEL)
            .stroke(Stroke::new(1.0, ACCENT))
            .corner_radius(CornerRadius::same(5))
            .min_size(egui::vec2(26.0, 20.0)),
    )
    .clicked()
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

/// A numbered step badge "①"-style (a filled circle with a number) followed by a heading.
fn step_heading(ui: &mut egui::Ui, n: u8, title: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 11.0, STEP_BLUE);
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            n.to_string(),
            FontId::proportional(13.0),
            Color32::WHITE,
        );
        ui.add_space(4.0);
        ui.label(egui::RichText::new(title).size(15.0).strong().color(TEXT));
    });
    ui.add_space(6.0);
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
                // Centered screen title, like the reference wizard.
                let title = match self.screen {
                    Screen::Home => "",
                    Screen::Backup => "Backup data",
                    Screen::Restore => "Restore data",
                    Screen::Transfer => "Transfer data",
                };
                if !title.is_empty() {
                    p.text(
                        Pos2::new(rect.center().x, rect.center().y + 20.0),
                        Align2::CENTER_CENTER,
                        title,
                        FontId::proportional(14.0),
                        SUBTITLE,
                    );
                }
            });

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

        // Bottom nav bar (Previous / Next / Launch), shown on every screen except Home.
        if self.screen != Screen::Home {
            egui::Panel::bottom("nav")
                .resizable(false)
                .frame(egui::Frame::NONE.fill(PANEL).inner_margin(Margin::symmetric(14, 8)))
                .show(ui, |ui| self.nav_bar(ui, &ctx));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG).inner_margin(Margin::same(16)))
            .show(ui, |ui| match self.screen {
                Screen::Home => self.home_screen(ui),
                Screen::Backup => match self.step {
                    Step::Source => self.backup_source(ui),
                    Step::Items => self.backup_items(ui),
                    Step::Review => self.backup_review(ui),
                },
                Screen::Restore => self.restore_screen(ui),
                Screen::Transfer => self.transfer_screen(ui),
            });

        if self.is_running() {
            ctx.request_repaint();
        }
    }
}

impl SafeHarborApp {
    // ---- bottom navigation --------------------------------------------------------------------

    fn nav_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.is_running();
        ui.horizontal(|ui| {
            if ghost_button(ui, "‹ Previous").clicked() {
                match (self.screen, self.step) {
                    (Screen::Backup, Step::Items) => self.step = Step::Source,
                    (Screen::Backup, Step::Review) => self.step = Step::Items,
                    _ => self.screen = Screen::Home,
                }
            }

            // Centre: the "Show total size before copy" toggle lives on the review step.
            if self.screen == Screen::Backup && self.step == Step::Review {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::click());
                    checkbox_mark(ui.painter(), rect, self.show_total_size);
                    if resp.clicked() {
                        self.show_total_size = !self.show_total_size;
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Show total size before copy").size(13.0).color(MUTED));
                });
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match (self.screen, self.step) {
                    (Screen::Backup, Step::Source) => {
                        if primary_button(ui, "Next ›", true).clicked() {
                            self.step = Step::Items;
                        }
                    }
                    (Screen::Backup, Step::Items) => {
                        if primary_button(ui, "Next ›", true).clicked() {
                            self.step = Step::Review;
                        }
                    }
                    (Screen::Backup, Step::Review) => {
                        if primary_button(ui, "Launch", !running).clicked() {
                            self.start_backup(ctx);
                        }
                    }
                    (Screen::Transfer, _) => {
                        let ready = !self.from_user.is_empty() && !self.to_user.is_empty();
                        if primary_button(ui, "Transfer", ready && !running).clicked() {
                            self.start_transfer(ctx);
                        }
                    }
                    (Screen::Restore, _) => {
                        if primary_button(ui, "Restore", !running).clicked() {
                            self.start_restore(ctx);
                        }
                        if ghost_button(ui, "Verify only").clicked() && !running {
                            self.start_verify(ctx);
                        }
                    }
                    _ => {}
                }
            });
        });
    }

    // ---- home ---------------------------------------------------------------------------------

    fn home_screen(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(egui::RichText::new("What would you like to do?").size(18.0).strong().color(TEXT));
        ui.add_space(14.0);

        let choices = [
            (Screen::Backup, 0u8, ACCENT, "Back up data", "Copy a drive's user data somewhere safe."),
            (Screen::Restore, 1u8, STEP_BLUE, "Restore data", "Put a backup back where it belongs."),
            (Screen::Transfer, 2u8, Color32::from_rgb(0xB5, 0x7A, 0x2A), "Transfer data", "Move one user's data to another."),
        ];
        for (screen, action, accent, title, sub) in choices {
            if self.choice_row(ui, action, accent, title, sub) {
                self.screen = screen;
                self.step = Step::Source;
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

    // ---- backup step ① : source ---------------------------------------------------------------

    fn backup_source(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card_frame().show(ui, |ui| {
                ui.columns(2, |cols| {
                    step_heading(&mut cols[0], 1, "Select source hard drive");
                    let drives = self.drives.clone();
                    let mut changed = None;
                    egui::ComboBox::from_id_salt("src_drive")
                        .selected_text(self.src_drive.clone())
                        .show_ui(&mut cols[0], |ui| {
                            for d in &drives {
                                if ui.selectable_label(&self.src_drive == d, d).clicked() {
                                    changed = Some(d.clone());
                                }
                            }
                        });
                    if let Some(d) = changed {
                        self.src_drive = d;
                        self.reload_profiles();
                    }

                    cols[1].label(egui::RichText::new("Or Windows directory").size(13.0).color(MUTED));
                    cols[1].add_space(8.0);
                    cols[1].horizontal(|ui| {
                        let w = ui.available_width() - 34.0;
                        ui.add(egui::TextEdit::singleline(&mut self.windows_dir).desired_width(w));
                        if tiny_browse(ui) {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.windows_dir = dir.display().to_string();
                            }
                        }
                    });
                });
            });

            ui.add_space(10.0);
            card_frame().show(ui, |ui| {
                step_heading(ui, 2, "Source user profile");
                if self.profiles.is_empty() {
                    ui.label(egui::RichText::new(format!("No user profiles found under {}", self.users_root().display())).color(MUTED).size(12.5));
                } else {
                    egui::ScrollArea::vertical().max_height(150.0).auto_shrink([false, false]).id_salt("profiles").show(ui, |ui| {
                        for p in &mut self.profiles {
                            styled_check(ui, &mut p.checked, &p.name);
                        }
                    });
                }
            });

            ui.add_space(10.0);
            card_frame().show(ui, |ui| {
                step_heading(ui, 3, "Backup location");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.dest).hint_text(r"e.g. D:\Backup").desired_width(ui.available_width() - 110.0));
                    if ghost_button(ui, "Browse…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.dest = dir.display().to_string();
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::click());
                    checkbox_mark(ui.painter(), rect, self.sub_enabled);
                    if resp.clicked() {
                        self.sub_enabled = !self.sub_enabled;
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Back up in subfolder:").size(13.0).color(TEXT));
                    ui.add_enabled(self.sub_enabled, egui::TextEdit::singleline(&mut self.sub_template).desired_width(ui.available_width()));
                });
                ui.add_space(2.0);
                ui.label(egui::RichText::new("Tokens: #DATE#  #COMPUTERNAME#  #PROFILENAME#").size(11.0).italics().color(MUTED));
            });
        });
    }

    // ---- backup step ② : items ----------------------------------------------------------------

    fn backup_items(&mut self, ui: &mut egui::Ui) {
        // Tab bar + select-all/none for the active tab.
        let active = self.item_tab;
        ui.horizontal(|ui| {
            for t in [ItemTab::Users, ItemTab::Public, ItemTab::Extra, ItemTab::Optional] {
                let sel = self.item_tab == t;
                let b = egui::Button::new(
                    egui::RichText::new(t.title())
                        .size(13.0)
                        .color(if sel { ACCENT_HOVER } else { MUTED })
                        .strong(),
                )
                .fill(if sel { ROW_SEL } else { PANEL })
                .corner_radius(CornerRadius::same(7))
                .min_size(egui::vec2(0.0, 28.0));
                if ui.add(b).clicked() {
                    self.item_tab = t;
                }
            }
            if active != ItemTab::Extra {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_button(ui, "None").clicked() {
                        for r in self.rows.iter_mut().filter(|r| tab_of(r) == active) {
                            r.checked = false;
                        }
                    }
                    if ghost_button(ui, "All").clicked() {
                        for r in self.rows.iter_mut().filter(|r| tab_of(r) == active) {
                            r.checked = true;
                        }
                    }
                });
            }
        });
        ui.add_space(8.0);

        if self.item_tab == ItemTab::Extra {
            self.extra_panel(ui);
            return;
        }

        // Gather display data for the active tab from the cached scan (no per-frame disk access).
        self.ensure_scan();
        let disp = self.display_profile_name();
        let resolved = self.scan.get(&disp);
        struct Card {
            idx: usize,
            id: &'static str,
            label: &'static str,
            cat: Category,
            special: bool,
            checked: bool,
            path: String,
            exists: bool,
        }
        let mut cards: Vec<Card> = Vec::new();
        for (idx, r) in self.rows.iter().enumerate() {
            if tab_of(r) != self.item_tab {
                continue;
            }
            let special = is_special(r.id);
            let (path, exists) = resolved
                .and_then(|m| m.get(r.id))
                .cloned()
                .unwrap_or_else(|| (String::new(), special));
            cards.push(Card { idx, id: r.id, label: r.label, cat: r.category, special, checked: r.checked, path, exists });
        }

        enum Act {
            Toggle(usize),
            Browse(usize),
        }
        let mut acts: Vec<Act> = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if cards.is_empty() {
                ui.label(egui::RichText::new("Nothing in this tab.").color(MUTED).size(12.5));
            }
            for chunk in cards.chunks(3) {
                ui.columns(3, |cols| {
                    for (i, card) in chunk.iter().enumerate() {
                        let cui = &mut cols[i];
                        let bg = if card.checked {
                            ROW_SEL
                        } else if !card.special && !card.exists {
                            Color32::from_rgb(0xEC, 0xEF, 0xF1)
                        } else {
                            CARD
                        };
                        let txtcol = if !card.special && !card.exists { MUTED } else { TEXT };
                        egui::Frame::NONE
                            .fill(bg)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(8))
                            .show(cui, |ui| {
                                ui.set_min_height(if card.special { 28.0 } else { 44.0 });
                                ui.horizontal(|ui| {
                                    let (r, resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::click());
                                    checkbox_mark(ui.painter(), r, card.checked);
                                    if resp.clicked() {
                                        acts.push(Act::Toggle(card.idx));
                                    }
                                    ui.add_space(4.0);
                                    let lbl = ui.add(
                                        egui::Label::new(egui::RichText::new(card.label).size(12.5).color(txtcol))
                                            .truncate()
                                            .sense(Sense::click()),
                                    );
                                    if lbl.clicked() {
                                        acts.push(Act::Toggle(card.idx));
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let (ir, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
                                        paint_item_glyph(ui.painter(), ir, card.id, cat_color(card.cat));
                                    });
                                });
                                if !card.special {
                                    ui.horizontal(|ui| {
                                        let btn_w = 30.0;
                                        let path_w = (ui.available_width() - btn_w).max(20.0);
                                        ui.allocate_ui(egui::vec2(path_w, 18.0), |ui| {
                                            let (txt, col) = if card.exists {
                                                (card.path.clone(), MUTED)
                                            } else {
                                                ("Not found".to_string(), ERR_COL)
                                            };
                                            ui.add(egui::Label::new(egui::RichText::new(txt).size(10.5).color(col)).truncate());
                                        });
                                        if tiny_browse(ui) {
                                            acts.push(Act::Browse(card.idx));
                                        }
                                    });
                                }
                            });
                    }
                });
                ui.add_space(8.0);
            }
        });

        for a in acts {
            match a {
                Act::Toggle(idx) => self.rows[idx].checked = !self.rows[idx].checked,
                Act::Browse(idx) => {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        self.rows[idx].path_override = d.display().to_string();
                    }
                }
            }
        }
    }

    /// The "Extra files and folders" tab: add arbitrary files/folders of your own.
    fn extra_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("Add files or folders of your own — they're copied alongside the ticked items.")
                .size(12.5)
                .color(MUTED),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ghost_button(ui, "Add file…").clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_file() {
                    self.extra_files.push(f.display().to_string());
                }
            }
            if ghost_button(ui, "Add folder…").clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.extra_folders.push(d.display().to_string());
                }
            }
        });
        ui.add_space(8.0);

        let mut rm_file: Option<usize> = None;
        let mut rm_folder: Option<usize> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.extra_files.is_empty() && self.extra_folders.is_empty() {
                ui.label(egui::RichText::new("Nothing added yet.").color(MUTED).size(12.5));
            }
            for (i, f) in self.extra_files.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ghost_button(ui, "Remove").clicked() {
                        rm_file = Some(i);
                    }
                    ui.label(egui::RichText::new(format!("File   {f}")).size(12.5).color(TEXT));
                });
            }
            for (i, d) in self.extra_folders.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ghost_button(ui, "Remove").clicked() {
                        rm_folder = Some(i);
                    }
                    ui.label(egui::RichText::new(format!("Folder {d}")).size(12.5).color(TEXT));
                });
            }
        });
        if let Some(i) = rm_file {
            self.extra_files.remove(i);
        }
        if let Some(i) = rm_folder {
            self.extra_folders.remove(i);
        }
    }

    // ---- backup step ③ : review ---------------------------------------------------------------

    fn backup_review(&mut self, ui: &mut egui::Ui) {
        let running = self.is_running();
        if running || !self.log_lines.is_empty() {
            self.progress_and_log(ui, running);
            return;
        }

        // Resolve from the cache (no per-frame disk access).
        self.ensure_scan();
        let free = self.cached_free();
        let free_txt = free.map(|b| format!(" ({} free)", crate::util::human_bytes(b))).unwrap_or_default();

        // Build the review lines from the cache.
        let mut lines: Vec<(String, &'static str, &'static str, bool)> = Vec::new();
        for p in self.checked_profiles() {
            if let Some(map) = self.scan.get(&p.name) {
                for r in self.rows.iter().filter(|r| r.checked) {
                    let exists = map.get(r.id).map(|(_, e)| *e).unwrap_or(false);
                    lines.push((p.name.clone(), r.label, r.id, exists));
                }
            }
        }

        ui.label(egui::RichText::new("Selected items:").size(15.0).strong().color(TEXT));
        ui.add_space(6.0);

        // Destination header row with free space.
        egui::Frame::NONE
            .fill(PANEL)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::hover());
                    ui.painter().circle_stroke(r.center(), 7.0, Stroke::new(1.6, STEP_BLUE));
                    ui.painter().circle_stroke(r.center() + egui::vec2(0.0, 2.0), 7.0, Stroke::new(1.6, STEP_BLUE));
                    let dest = if self.dest.trim().is_empty() { "(no location chosen)".to_string() } else { self.dest.trim().to_string() };
                    ui.label(egui::RichText::new(format!("Backup location: {dest}{free_txt}")).size(13.0).strong().color(TEXT));
                });
            });
        ui.add_space(6.0);

        // The list fills the space between the header and the options card at the bottom.
        let list_h = (ui.available_height() - 168.0).max(120.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(list_h).id_salt("review").show(ui, |ui| {
            if lines.is_empty() {
                ui.label(egui::RichText::new("Nothing selected yet — go back and tick some items and a profile.").color(MUTED).size(12.5));
            }
            for (profile, label, id, exists) in &lines {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 23.0), Sense::hover());
                let p = ui.painter();
                let chip = Rect::from_center_size(Pos2::new(rect.left() + 13.0, rect.center().y), egui::vec2(20.0, 20.0));
                paint_item_glyph(p, chip, id, if *exists { STEP_BLUE } else { BORDER });
                let col = if *exists { TEXT } else { MUTED };
                p.text(
                    Pos2::new(rect.left() + 30.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{profile} - {label}"),
                    FontId::proportional(13.5),
                    col,
                );
                if !*exists {
                    p.text(
                        Pos2::new(rect.right() - 6.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        "not found",
                        FontId::proportional(11.5),
                        ERR_COL,
                    );
                }
            }
        });

        ui.add_space(10.0);
        // Options cluster.
        card_frame().show(ui, |ui| {
            ui.columns(2, |cols| {
                styled_check(&mut cols[0], &mut self.use_vss, "Use VSS (copy files that are in use)");
                styled_check(&mut cols[0], &mut self.keep_dates, "Keep folder dates");
                styled_check(&mut cols[0], &mut self.purge, "Purge old backups on the destination");

                cols[1].label(egui::RichText::new("If files already exist").size(13.0).strong().color(TEXT));
                cols[1].add_space(4.0);
                let current = conflict_label(self.on_conflict);
                egui::ComboBox::from_id_salt("conflict").selected_text(current).show_ui(&mut cols[1], |ui| {
                    for oc in [OnConflict::Overwrite, OnConflict::KeepNewest, OnConflict::KeepBoth, OnConflict::Skip] {
                        ui.selectable_value(&mut self.on_conflict, oc, conflict_label(oc));
                    }
                });
                cols[1].add_space(8.0);
                cols[1].label(egui::RichText::new("Play sound when finished").size(13.0).strong().color(TEXT));
                cols[1].add_space(4.0);
                cols[1].horizontal(|ui| {
                    egui::ComboBox::from_id_salt("sound").selected_text(self.sound_label()).show_ui(ui, |ui| {
                        for (i, (name, _)) in SOUND_PRESETS.iter().enumerate() {
                            ui.selectable_value(&mut self.sound_choice, i, *name);
                        }
                        ui.selectable_value(&mut self.sound_choice, SOUND_CUSTOM, "Choose a file…");
                    });
                    if self.sound_choice == SOUND_CUSTOM && ghost_button(ui, "Pick…").clicked() {
                        if let Some(f) = rfd::FileDialog::new().add_filter("Wave sound", &["wav"]).pick_file() {
                            self.finish_sound = Some(f);
                        }
                    }
                    if ghost_button(ui, "Test").clicked() {
                        if let Some(s) = self.selected_sound() {
                            play_sound(&s);
                        }
                    }
                });
            });
        });
    }

    // ---- restore ------------------------------------------------------------------------------

    fn restore_screen(&mut self, ui: &mut egui::Ui) {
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
        });
        ui.add_space(10.0);
        self.progress_and_log(ui, running);
    }

    // ---- transfer -----------------------------------------------------------------------------

    fn transfer_screen(&mut self, ui: &mut egui::Ui) {
        let running = self.is_running();
        if running || (self.op == Some(Op::Transfer)) {
            self.progress_and_log(ui, running);
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card_frame().show(ui, |ui| {
                ui.columns(2, |cols| {
                    step_heading(&mut cols[0], 1, "Select source hard drive");
                    let drives = self.drives.clone();
                    let mut changed = None;
                    egui::ComboBox::from_id_salt("t_drive")
                        .selected_text(self.src_drive.clone())
                        .show_ui(&mut cols[0], |ui| {
                            for d in &drives {
                                if ui.selectable_label(&self.src_drive == d, d).clicked() {
                                    changed = Some(d.clone());
                                }
                            }
                        });
                    if let Some(d) = changed {
                        self.src_drive = d;
                        self.reload_profiles();
                    }
                    cols[1].label(egui::RichText::new("Or Windows directory").size(13.0).color(MUTED));
                    cols[1].add_space(8.0);
                    let w1 = cols[1].available_width();
                    cols[1].add(egui::TextEdit::singleline(&mut self.windows_dir).desired_width(w1));
                });
            });

            ui.add_space(10.0);
            card_frame().show(ui, |ui| {
                let names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
                ui.columns(2, |cols| {
                    step_heading(&mut cols[0], 1, "A · Source user profile");
                    egui::ComboBox::from_id_salt("from_user")
                        .selected_text(if self.from_user.is_empty() { "(choose)".to_string() } else { self.from_user.clone() })
                        .show_ui(&mut cols[0], |ui| {
                            for n in &names {
                                ui.selectable_value(&mut self.from_user, n.clone(), n);
                            }
                        });

                    step_heading(&mut cols[1], 2, "B · Target user profile");
                    cols[1].checkbox(&mut self.to_is_path, "Target is a folder, not a user");
                    if self.to_is_path {
                        cols[1].horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.to_user).hint_text(r"e.g. D:\NewPC").desired_width(ui.available_width() - 80.0));
                            if ghost_button(ui, "Browse…").clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.to_user = dir.display().to_string();
                                }
                            }
                        });
                    } else {
                        egui::ComboBox::from_id_salt("to_user")
                            .selected_text(if self.to_user.is_empty() { "(choose)".to_string() } else { self.to_user.clone() })
                            .show_ui(&mut cols[1], |ui| {
                                for n in &names {
                                    ui.selectable_value(&mut self.to_user, n.clone(), n);
                                }
                            });
                    }
                });
            });

            ui.add_space(10.0);
            card_frame().show(ui, |ui| {
                step_heading(ui, 3, "Transfer summary");
                ui.label(egui::RichText::new("These ticked items move from A to B. Adjust them on the Back up → Items step.").size(11.5).italics().color(MUTED));
                ui.add_space(6.0);
                let rows: Vec<(&'static str, &'static str, Category)> =
                    self.rows.iter().filter(|r| r.checked).map(|r| (r.id, r.label, r.category)).collect();
                egui::ScrollArea::vertical().max_height(180.0).auto_shrink([false, false]).id_salt("tsummary").show(ui, |ui| {
                    if rows.is_empty() {
                        ui.label(egui::RichText::new("Nothing ticked yet.").color(MUTED).size(12.5));
                    }
                    for (id, label, _cat) in rows {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 23.0), Sense::hover());
                        let p = ui.painter();
                        let chip = Rect::from_center_size(Pos2::new(rect.left() + 13.0, rect.center().y), egui::vec2(20.0, 20.0));
                        paint_item_glyph(p, chip, id, STEP_BLUE);
                        p.text(
                            Pos2::new(rect.left() + 30.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(13.5),
                            TEXT,
                        );
                    }
                });
            });
        });
    }

    // ---- shared progress + log ----------------------------------------------------------------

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

fn conflict_label(oc: OnConflict) -> &'static str {
    match oc {
        OnConflict::Overwrite => "Overwrite them",
        OnConflict::KeepNewest => "Keep the newest",
        OnConflict::KeepBoth => "Keep both",
        OnConflict::Skip => "Skip them",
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
        .with_inner_size([900.0, 660.0])
        .with_min_inner_size([760.0, 540.0])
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
