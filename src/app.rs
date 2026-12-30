//! Wizard state, navigation and turning the person's choices into a copy job.
//! The drawing code is in ui.rs.

use crate::engine::{self, AfterJob, BackupIndex, IndexEntry, JobHandle, JobSpec, Mode, OnExists, Source, Task};
use crate::exports::{self, Export};
use crate::fonts;
use crate::items::{self, Category, ItemDef, Junk, Kind, Scope, CATALOG};
use crate::lively::{self, Moved};
use crate::programs::{self, InUse, Running};
use crate::old_windows::OldWindows;
use crate::pc::PcInfo;
use crate::settings::Settings;
use crate::system;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const APP_NAME: &str = "SafeHarbor";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Welcome,
    Settings,
    Items(Tab),
    Launch,
    Job,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    User,
    Public,
    Extra,
    Optional,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::User, Tab::Public, Tab::Extra, Tab::Optional];
    pub fn label(self) -> &'static str {
        match self {
            Tab::User => "User's data",
            Tab::Public => "Public data",
            Tab::Extra => "Extra files and folders",
            Tab::Optional => "Optional items",
        }
    }
}

pub enum Modal {
    Message(String),
    About,
    /// At start, when not running as administrator: what won't work, and No / Yes to restart.
    AdminPrompt,
    /// After a restore: import the saved browser / email passwords, then delete the files.
    Passwords(Vec<PathBuf>),
    /// Before a backup: export the passwords from Chrome and Edge.
    ExportPasswords(Box<ExportPasswords>),
    /// Logs, Windows event log and email settings.
    Preferences,
    /// Save this backup as a scheduled task (or a script).
    Schedule,
    /// Restore / transfer: make a new local account on this PC to copy into.
    NewUser,
    /// Restore / transfer: open programs that use the files, to close first.
    ClosePrograms(Box<ClosePrograms>),
    /// New release found on GitHub: install it or not.
    Update,
}

/// A job that waits until the programs using its files are closed.
pub struct ClosePrograms {
    pub spec: JobSpec,
    /// It's for the files that failed last time.
    pub retry: bool,
    pub open: Vec<Running>,
    pub checked: std::time::Instant,
    /// Closing was tried, and these stayed open.
    pub stuck: Vec<Running>,
}

/// A backup that waits until the person has exported their browser passwords.
pub struct ExportPasswords {
    pub spec: JobSpec,
    pub rows: Vec<ExportRow>,
    /// The row whose browser was opened last, and when: a new export belongs to it.
    pub waiting: Option<(usize, std::time::SystemTime)>,
    pub checked: std::time::Instant,
    pub error: String,
}

pub struct ExportRow {
    pub profile: exports::Profile,
    pub export: Option<Export>,
}

impl ExportPasswords {
    pub fn new(spec: JobSpec, profiles: Vec<exports::Profile>) -> Self {
        let rows = profiles.into_iter().map(|profile| ExportRow { profile, export: None }).collect();
        ExportPasswords { spec, rows, waiting: None, checked: std::time::Instant::now(), error: String::new() }
    }

    /// Use this export for a row, unless another row already has the same one.
    pub fn add(&mut self, row: usize, export: Export) {
        self.waiting = None;
        if let Some(other) = self.rows.iter().enumerate().find(|(i, r)| *i != row && r.export.as_ref().is_some_and(|e| e.same_as(&export))) {
            self.error = format!("That file has the same passwords as the one for {} ({}). Export them from this profile.", other.1.profile.browser.name(), other.1.profile.name);
            return;
        }
        self.error.clear();
        self.rows[row].export = Some(export);
    }

    /// The backup, with what was exported.
    pub fn into_spec(self) -> JobSpec {
        let mut spec = self.spec;
        if let Some(dir) = passwords_target(&spec) {
            spec.password_exports = self.rows.into_iter().filter_map(|r| r.export).map(|e| (e, dir.clone())).collect();
        }
        spec
    }
}

/// Where a backup of this PC puts the browser passwords, when it includes them.
fn passwords_target(spec: &JobSpec) -> Option<PathBuf> {
    spec.tasks.iter().find(|t| matches!(t.source, Source::Generated(items::Gen::BrowserPasswords))).map(|t| t.target.clone())
}

pub struct ScreenshotState {
    pub path: PathBuf,
    pub frames: u32,
    pub requested: bool,
    pub image: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

pub struct App {
    pub screen: Screen,
    pub mode: Mode,
    pub is_admin: bool,
    /// The Windows that files are restored and transferred to: the one that's running, or on a
    /// rescue disk (Windows PE) the installed one, which can be changed there.
    pub system_drive: String,
    pub drives: Vec<String>,
    pub source_drive: String,
    pub windows_dir: String,
    pub profiles: Vec<String>,
    pub user_checked: Vec<bool>,
    pub local_profiles: Vec<String>,
    pub backup_location: String,
    pub use_subfolder: bool,
    pub subfolder_pattern: String,
    pub backups_found: Vec<PathBuf>,
    pub index: Option<(PathBuf, BackupIndex)>,
    pub link_src: usize,
    pub link_dst: usize,
    pub links: Vec<(String, String)>,
    pub selected_link: Option<usize>,
    pub viewing: usize,
    pub checked: HashMap<&'static str, bool>,
    pub paths: HashMap<(String, &'static str), String>,
    pub skip_browser_cache: bool,
    pub checks_ready: bool,
    pub extra_folders: Vec<String>,
    pub extra_files: Vec<String>,
    pub selected_extra_folder: Option<usize>,
    pub selected_extra_file: Option<usize>,
    pub wildcards: String,
    pub exclude_files_on: bool,
    pub exclude_files: String,
    pub exclude_folders_on: bool,
    pub exclude_folders: Vec<String>,
    pub selected_exclude: Option<usize>,
    pub purge: bool,
    pub keep_folder_dates: bool,
    pub get_size: bool,
    pub remove_source: bool,
    pub restore_to_original: bool,
    pub restore_location: String,
    pub after: AfterJob,
    pub on_exists: OnExists,
    pub job: Option<JobHandle>,
    pub apply_to_all: bool,
    pub modal: Option<Modal>,
    pub settings: Settings,
    pub screenshot: Option<ScreenshotState>,
    /// GitHub update check / install state.
    pub update: crate::updater::Shared,
    /// The update notice was dismissed for this session.
    pub update_dismissed: bool,
    /// The item path box currently being edited (user, item id); others show a shortened path.
    pub editing_path: Option<(String, &'static str)>,
    /// The last job started, so its failed files can be retried.
    pub last_spec: Option<JobSpec>,
    /// The "import your browser passwords" box was already shown for the current job.
    pub passwords_prompted: bool,
    /// The "new user account" box: what's typed in it.
    pub new_user: NewUserForm,
    /// Extra folders copied without their subfolders.
    pub extra_flat: Vec<String>,
    /// Started with `--job`: start the job as soon as the window is up.
    pub autostart: bool,
    /// The "schedule this backup" box.
    pub schedule: ScheduleForm,
    /// The preferences box (logs, event log, email).
    pub prefs: PrefsForm,
}

/// The drive restores and transfers go to: the running Windows, or on a rescue disk the first
/// drive with an installed Windows (its own X: drive is only memory).
fn target_drive(drives: &[String]) -> String {
    if system::is_winpe() {
        let main = |d: &&String| !d.to_lowercase().ends_with("windows.old\\");
        let installed = drives.iter().filter(main).find(|d| system::has_windows(d) && !system::list_profiles(d).is_empty());
        if let Some(d) = installed.or_else(|| drives.iter().filter(main).find(|d| system::has_windows(d))) {
            return d.clone();
        }
    }
    system::system_drive()
}

#[derive(Clone)]
pub struct ScheduleForm {
    pub name: String,
    pub when: system::When,
    pub date: String,
    pub time: String,
    pub weekday: usize,
    /// Run whether the user is signed in or not (needs their Windows password).
    pub signed_out: bool,
    pub password: String,
    pub error: String,
}

impl Default for ScheduleForm {
    fn default() -> Self {
        let tomorrow = chrono::Local::now() + chrono::Duration::days(1);
        ScheduleForm {
            name: "Nightly backup".into(),
            when: system::When::Daily,
            date: tomorrow.format("%Y-%m-%d").to_string(),
            time: "22:00".into(),
            weekday: 4,
            signed_out: false,
            password: String::new(),
            error: String::new(),
        }
    }
}

#[derive(Clone, Default)]
pub struct PrefsForm {
    pub settings: Option<Settings>,
    /// The email password as typed (saved encrypted).
    pub email_password: String,
    pub message: String,
}

#[derive(Default, Clone)]
pub struct NewUserForm {
    pub name: String,
    pub password: String,
    pub password2: String,
    pub admin: bool,
    pub error: String,
}

impl App {
    pub fn new(ctx: &egui::Context, screenshot: Option<PathBuf>) -> Self {
        crate::ui::install_fonts(ctx);
        crate::ui::style(ctx);
        let app = Self::base(screenshot);
        // Look for a newer release on GitHub at start (not when only taking a screenshot).
        if app.screenshot.is_none() {
            let ctx = ctx.clone();
            crate::updater::check_in_background(&app.update, move || ctx.request_repaint());
        }
        app
    }

    /// The app's state without a window (also used to run a saved job silently).
    pub fn base(screenshot: Option<PathBuf>) -> Self {
        let settings = Settings::load();
        let drives = system::drives();
        let system_drive = target_drive(&drives);
        let profiles = system::list_profiles(&system_drive);
        let me = system::current_user();
        let user_checked = profiles.iter().map(|p| p.eq_ignore_ascii_case(&me)).collect();
        let windows_dir = format!("{}WINDOWS", system_drive);
        let update = crate::updater::new_shared();
        let is_admin = system::is_admin();
        App {
            // Not an administrator: say what won't work and offer to restart as one.
            modal: if !is_admin && screenshot.is_none() { Some(Modal::AdminPrompt) } else { None },
            update,
            update_dismissed: false,
            editing_path: None,
            last_spec: None,
            passwords_prompted: false,
            new_user: NewUserForm::default(),
            extra_flat: Vec::new(),
            autostart: false,
            schedule: ScheduleForm::default(),
            prefs: PrefsForm::default(),
            screen: Screen::Welcome,
            mode: Mode::Backup,
            is_admin,
            source_drive: system_drive.clone(),
            system_drive: system_drive.clone(),
            drives,
            windows_dir,
            local_profiles: profiles.clone(),
            profiles,
            user_checked,
            backup_location: settings.last_backup_folder.clone(),
            use_subfolder: settings.backup_in_subfolder,
            subfolder_pattern: settings.subfolder_pattern.clone(),
            backups_found: Vec::new(),
            index: None,
            link_src: 0,
            link_dst: 0,
            links: Vec::new(),
            selected_link: None,
            viewing: 0,
            checked: HashMap::new(),
            paths: HashMap::new(),
            skip_browser_cache: true,
            checks_ready: false,
            extra_folders: Vec::new(),
            extra_files: Vec::new(),
            selected_extra_folder: None,
            selected_extra_file: None,
            wildcards: String::new(),
            exclude_files_on: settings.exclude_files_on,
            exclude_files: settings.exclude_files.clone(),
            exclude_folders_on: false,
            exclude_folders: Vec::new(),
            selected_exclude: None,
            purge: false,
            keep_folder_dates: settings.keep_folders_dates,
            get_size: settings.get_backup_size_before_run,
            remove_source: false,
            restore_to_original: true,
            restore_location: String::new(),
            after: settings.after_job,
            on_exists: settings.on_exists,
            job: None,
            apply_to_all: false,
            settings,
            screenshot: screenshot.map(|path| ScreenshotState { path, frames: 0, requested: false, image: Arc::new(Mutex::new(None)) }),
        }
    }

    // ------------------------------------------------------------------ data helpers

    /// The users whose items are shown and copied (source side).
    pub fn source_users(&self) -> Vec<String> {
        match self.mode {
            Mode::Backup => self.profiles.iter().zip(&self.user_checked).filter(|(_, c)| **c).map(|(p, _)| p.clone()).collect(),
            Mode::Restore | Mode::Transfer => {
                let mut v: Vec<String> = Vec::new();
                for (s, _) in &self.links {
                    if !v.contains(s) {
                        v.push(s.clone());
                    }
                }
                v
            }
        }
    }

    pub fn link_sources(&self) -> Vec<String> {
        match self.mode {
            Mode::Restore => self.index.as_ref().map(|(_, i)| i.users.clone()).unwrap_or_default(),
            _ => self.profiles.clone(),
        }
    }

    /// Backup folder: location + optional subfolder pattern (#DATE# = yyyy-mm-dd, #COMPUTERNAME#).
    pub fn backup_root(&self) -> PathBuf {
        let mut root = folder_path(&self.backup_location);
        if self.use_subfolder {
            let date = chrono::Local::now().format("%Y-%m-%d").to_string();
            let sub = self.subfolder_pattern.replace("#DATE#", &date).replace("#COMPUTERNAME#", &self.pc().name);
            for part in sub.split('\\').filter(|s| !s.is_empty()) {
                root.push(part);
            }
        }
        root
    }

    /// The PC being backed up, or the one restored or transferred to.
    fn pc(&self) -> PcInfo {
        let old = if self.mode == Mode::Backup {
            (!self.source_is_running()).then(|| PathBuf::from(&self.windows_dir))
        } else {
            system::is_winpe().then(|| Path::new(&self.system_drive).join("Windows"))
        };
        old.and_then(|dir| PcInfo::of_windows(&dir)).unwrap_or_else(|| {
            let mut pc = PcInfo::running();
            if system::is_winpe() {
                // That would be the rescue disk's.
                pc.windows.clear();
            }
            pc
        })
    }

    /// Restores bring back the backup's own extra files and folders; there's nothing to add.
    pub fn extra_hidden(&self) -> bool {
        self.mode == Mode::Restore
    }

    /// The backup being restored has extra files or folders in it.
    pub fn backup_has_extras(&self) -> bool {
        self.index.as_ref().map(|(_, i)| i.entries.iter().any(|e| e.item == "AdditionalFolders" || e.item == "AdditionalFiles")).unwrap_or(false)
    }

    pub fn public_hidden(&self) -> bool {
        self.mode == Mode::Transfer && self.source_drive.eq_ignore_ascii_case(&self.system_drive)
    }

    /// The source is the Windows that's running now (never true on a rescue disk).
    pub fn source_is_running(&self) -> bool {
        !system::is_winpe() && self.source_drive.eq_ignore_ascii_case(&self.system_drive)
    }

    /// Rescue disk only: restore or transfer to the Windows on another drive.
    pub fn set_target_drive(&mut self, drive: String) {
        self.system_drive = drive;
        self.link_dst = 0;
        self.links.clear();
        self.selected_link = None;
        self.refresh_local_profiles();
        self.reset_job_state();
    }

    fn default_paths(&self, user: Option<&str>, item: &ItemDef) -> Vec<String> {
        match self.mode {
            Mode::Restore => {
                let Some((root, index)) = &self.index else { return vec![] };
                index
                    .entries
                    .iter()
                    .filter(|e| e.item == item.id && e.user.as_deref() == user)
                    .map(|e| root.join(&e.stored).to_string_lossy().to_string())
                    .collect()
            }
            _ => {
                if matches!(item.kind, Kind::Report(_) | Kind::Generated(_)) {
                    return vec![];
                }
                let profile = user.map(|u| system::profile_root(&self.source_drive, u)).unwrap_or_default();
                if item.kind == Kind::Wallpaper {
                    let me = system::current_user();
                    if user.map(|u| u.eq_ignore_ascii_case(&me)).unwrap_or(false) && self.source_is_running() {
                        if let Some(w) = system::wallpaper_path().filter(|w| Path::new(w).is_file()) {
                            return vec![w];
                        }
                    } else if let Some(w) = system::old_wallpaper(&profile).0 {
                        return vec![w];
                    }
                }
                if item.id == "OneDrive" {
                    return system::onedrive_folders(&profile);
                }
                item.paths.iter().map(|t| items::resolve(t, &profile, &self.source_drive)).collect()
            }
        }
    }

    /// The path text an item gets when nobody has changed it.
    pub fn default_path_text(&self, user: &str, item: &'static ItemDef) -> String {
        let u = if item.scope == Scope::User { Some(user) } else { None };
        let found: Vec<String> = self.default_paths(u, item).into_iter().filter(|p| Path::new(p).exists()).collect();
        found.join("; ")
    }

    /// The editable path text for a user ("" for public items) and an item.
    pub fn path_text(&mut self, user: &str, item: &'static ItemDef) -> String {
        let key = (user.to_string(), item.id);
        if let Some(s) = self.paths.get(&key) {
            return s.clone();
        }
        let u = if item.scope == Scope::User { Some(user) } else { None };
        let found: Vec<String> = self.default_paths(u, item).into_iter().filter(|p| Path::new(p).exists()).collect();
        let text = found.join("; ");
        self.paths.insert(key, text.clone());
        text
    }

    pub fn item_found(&mut self, user: &str, item: &'static ItemDef) -> bool {
        if let Kind::Generated(_) = item.kind {
            match self.mode {
                Mode::Backup => return self.can_save_generated(user, item),
                // In a restore it's found when the backup has it (checked below).
                Mode::Restore => {}
                Mode::Transfer => return false,
            }
        }
        if let Kind::Report(r) = item.kind {
            match self.mode {
                // Another Windows (all there is on a rescue disk): read from its registry files.
                Mode::Backup if !self.source_is_running() => return self.can_read_old_windows(),
                Mode::Backup => return true,
                // In a restore it's found when the backup has the list (checked below).
                Mode::Restore => {}
                // A transfer from another drive can read that Windows' program list (as administrator).
                Mode::Transfer => return r == items::Report::InstalledSoftware && self.can_read_old_windows(),
            }
        }
        let text = self.path_text(user, item);
        // Half-typed paths don't exist: keep the box open until the person is done with it.
        if self.editing_path.as_ref().is_some_and(|(u, id)| u == user && *id == item.id) {
            return true;
        }
        items::split_patterns(&text).iter().any(|p| Path::new(p).exists())
    }

    /// The Windows on the source drive when it isn't the one running, with these users' settings.
    fn old_windows(&self, users: &[String]) -> OldWindows {
        let user_hives = users.iter().map(|u| PathBuf::from(system::profile_root(&self.source_drive, u)).join("NTUSER.DAT")).collect();
        OldWindows { dir: PathBuf::from(&self.windows_dir), user_hives }
    }

    fn can_read_old_windows(&self) -> bool {
        self.is_admin && !self.source_is_running() && self.old_windows(&[]).software_hive().is_file()
    }

    /// Generated items (keys, Wi-Fi, icon layout...) read the running Windows as the signed-in
    /// person, so they only make sense for that user, backing up this same Windows install.
    pub fn can_gather(&self, user: &str) -> bool {
        user.eq_ignore_ascii_case(&system::current_user()) && self.source_is_running()
    }

    /// Can a backup save this generated item for this user ("" for public items)?
    pub fn can_save_generated(&self, user: &str, item: &ItemDef) -> bool {
        match item.kind {
            // Another Windows (all there is on a rescue disk): what its registry files have.
            Kind::Generated(g) if !self.source_is_running() => OldWindows::can_gather(g) && self.can_read_old_windows(),
            // Printers: the whole PC's, and only as administrator.
            Kind::Generated(_) if item.scope == Scope::Public => self.is_admin,
            // Gathered from the running Windows for the signed-in user only.
            Kind::Generated(_) => self.can_gather(user),
            _ => false,
        }
    }

    pub fn init_checks(&mut self) {
        self.paths.clear();
        self.editing_path = None;
        let users = self.source_users();
        for item in CATALOG.iter() {
            // Every user is looked at, not just up to the first one that has the item: this also
            // fills in each user's paths, which is what gets copied.
            let found = if item.scope == Scope::User { users.iter().filter(|u| self.item_found(u, item)).count() > 0 } else { self.item_found("", item) };
            // Everything that's found is ticked, except the opt-in items (see is_opt_in).
            let wanted = match item.id {
                // On a rescue disk the PC may never start again, and nothing gets downloaded there.
                "OneDrive" => system::is_winpe() && self.mode == Mode::Backup,
                // Windows' font folder and list can only be changed as administrator.
                "Fonts" => self.mode == Mode::Backup || self.is_admin,
                _ => !is_opt_in(item),
            };
            self.checked.insert(item.id, found && wanted);
        }
        self.viewing = 0;
        self.checks_ready = true;
    }

    pub fn is_checked(&self, id: &str) -> bool {
        *self.checked.get(id).unwrap_or(&false)
    }

    pub fn reset_job_state(&mut self) {
        self.checks_ready = false;
    }

    // ------------------------------------------------------------------ navigation

    pub fn next_from_settings(&mut self) {
        match self.mode {
            Mode::Backup => {
                if self.source_users().is_empty() {
                    self.modal = Some(Modal::Message("Please select at least one user.".into()));
                    return;
                }
                if self.backup_location.trim().is_empty() {
                    self.modal = Some(Modal::Message("Please choose a valid backup location!".into()));
                    return;
                }
            }
            Mode::Restore => {
                if self.index.is_none() {
                    self.modal = Some(Modal::Message("Please choose a valid backup location!".into()));
                    return;
                }
                if self.links.is_empty() {
                    self.modal = Some(Modal::Message("Please link at least one user from the backup to a user of this computer.".into()));
                    return;
                }
            }
            Mode::Transfer => {
                if self.links.is_empty() {
                    self.modal = Some(Modal::Message("Please link at least one source user to a target user.".into()));
                    return;
                }
            }
        }
        self.init_checks();
        self.screen = Screen::Items(Tab::User);
    }

    /// Opens a given page straight away (used with `--page` when taking screenshots).
    /// Pages: welcome, settings, user, public, extra, optional, launch, transfer.
    pub fn preview_page(&mut self, page: &str) {
        if page == "transfer" {
            self.set_mode(Mode::Transfer);
            self.screen = Screen::Settings;
            return;
        }
        if page == "welcome" {
            return;
        }
        if page == "admin" {
            self.modal = Some(Modal::AdminPrompt);
            return;
        }
        if page == "programs" {
            self.set_mode(Mode::Restore);
            let open = [("Microsoft Edge", false), ("Google Chrome", true), ("Discord", false)].map(|(name, window)| Running { name, processes: vec![], window });
            // Far ahead, so the made-up list isn't checked against what's really open.
            let checked = std::time::Instant::now() + std::time::Duration::from_secs(3600);
            self.modal = Some(Modal::ClosePrograms(Box::new(ClosePrograms { spec: self.build_spec(), retry: false, open: open.into(), checked, stuck: Vec::new() })));
            return;
        }
        if page == "newuser" {
            self.set_mode(Mode::Transfer);
            self.modal = Some(Modal::NewUser);
            return;
        }
        if page == "passwords" {
            let dir = std::env::temp_dir().join("SafeHarbor-preview-passwords");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("Chrome_Default.csv"), "");
            let _ = std::fs::write(dir.join("Edge_Default.csv"), "");
            self.modal = Some(Modal::Passwords(vec![dir]));
            return;
        }
        if page == "exports" {
            self.set_mode(Mode::Backup);
            let profile = |browser, dir: &str, name: &str| exports::Profile { browser, dir: dir.into(), name: name.into() };
            let mut e = ExportPasswords::new(
                self.build_spec(),
                vec![profile(exports::Browser::Chrome, "Default", "Sam"), profile(exports::Browser::Chrome, "Profile 1", "Work"), profile(exports::Browser::Edge, "Default", "Profile 1")],
            );
            let file = std::env::temp_dir().join("SafeHarbor-preview-export.csv");
            let _ = std::fs::write(&file, "name,url,username,password,note\na,b,c,d,\n");
            if let Ok(mut export) = exports::read(&file, &e.rows[0].profile) {
                export.original = PathBuf::from(r"C:\Users\Sam\Downloads\Chrome Passwords.csv");
                e.rows[0].export = Some(export);
            }
            let _ = std::fs::remove_file(&file);
            e.waiting = Some((1, std::time::SystemTime::now()));
            self.modal = Some(Modal::ExportPasswords(Box::new(e)));
            return;
        }
        if page == "update" {
            *self.update.lock().unwrap() = crate::updater::preview_state();
            return;
        }
        if page == "prefs" {
            let mut st = self.settings.clone();
            st.email.when = crate::settings::EmailWhen::Problems;
            self.prefs = PrefsForm { settings: Some(st), email_password: String::new(), message: String::new() };
            self.modal = Some(Modal::Preferences);
            return;
        }
        if page == "schedule" {
            self.set_mode(Mode::Backup);
            self.init_checks();
            self.screen = Screen::Launch;
            self.schedule.when = system::When::Weekly;
            self.modal = Some(Modal::Schedule);
            return;
        }
        self.set_mode(Mode::Backup);
        if self.backup_location.trim().is_empty() {
            self.backup_location = std::env::temp_dir().to_string_lossy().to_string();
        }
        if page == "settings" {
            self.screen = Screen::Settings;
            return;
        }
        self.init_checks();
        self.screen = match page {
            "public" => Screen::Items(Tab::Public),
            "extra" => Screen::Items(Tab::Extra),
            "optional" => Screen::Items(Tab::Optional),
            "launch" => Screen::Launch,
            _ => Screen::Items(Tab::User),
        };
    }

    pub fn go_launch(&mut self) {
        let any_user = CATALOG.iter().any(|i| i.scope == Scope::User && self.is_checked(i.id));
        let any_public = CATALOG.iter().any(|i| i.scope == Scope::Public && self.is_checked(i.id));
        let any_extra = match self.mode {
            Mode::Backup => !self.extra_folders.is_empty() || !self.extra_files.is_empty() || !self.wildcards.trim().is_empty(),
            Mode::Restore => self.backup_has_extras(),
            Mode::Transfer => !self.extra_folders.is_empty() || !self.extra_files.is_empty(),
        };
        if !any_user && !any_public && !any_extra {
            self.modal = Some(Modal::Message(if self.mode == Mode::Restore { "Please choose something to restore!".into() } else { "Please choose something to back up!".into() }));
            return;
        }
        self.screen = Screen::Launch;
    }

    pub fn next_tab(&self, tab: Tab) -> Option<Screen> {
        match tab {
            Tab::User => {
                if self.public_hidden() {
                    Some(Screen::Items(Tab::Extra))
                } else {
                    Some(Screen::Items(Tab::Public))
                }
            }
            Tab::Public => Some(Screen::Items(if self.extra_hidden() { Tab::Optional } else { Tab::Extra })),
            Tab::Extra => Some(Screen::Items(Tab::Optional)),
            Tab::Optional => None,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.links.clear();
        self.selected_link = None;
        self.link_src = 0;
        self.link_dst = 0;
        self.index = None;
        self.backups_found.clear();
        self.reset_job_state();
        if mode == Mode::Transfer {
            // Default the source to another drive with user profiles, if there is one.
            // (Not the previous Windows kept in Windows.old: it can be picked from the list.)
            if let Some(d) = self.drives.iter().find(|d| !d.eq_ignore_ascii_case(&self.system_drive) && !d.to_lowercase().ends_with("windows.old\\") && !system::list_profiles(d).is_empty()) {
                self.source_drive = d.clone();
            } else {
                self.source_drive = self.system_drive.clone();
            }
        } else {
            self.source_drive = self.system_drive.clone();
        }
        self.refresh_profiles();
        self.refresh_local_profiles();
        if mode == Mode::Restore {
            let loc = self.backup_location.clone();
            self.scan_backups(&loc);
        }
        self.screen = Screen::Settings;
    }

    pub fn refresh_profiles(&mut self) {
        self.profiles = system::list_profiles(&self.source_drive);
        let me = system::current_user();
        let same = self.source_is_running();
        self.user_checked = self.profiles.iter().map(|p| same && p.eq_ignore_ascii_case(&me)).collect();
        if !same && self.mode == Mode::Backup {
            self.user_checked = vec![true; self.profiles.len()];
        }
        self.windows_dir = format!("{}WINDOWS", self.source_drive);
        if self.mode != Mode::Restore {
            self.links.clear();
        }
        self.link_src = 0;
    }

    /// Re-read the accounts on this PC (the "To user on this PC" list), keeping the same one picked.
    pub fn refresh_local_profiles(&mut self) {
        let picked = self.local_profiles.get(self.link_dst).cloned();
        self.local_profiles = system::list_profiles(&self.system_drive);
        self.link_dst = picked.and_then(|p| self.local_profiles.iter().position(|l| l.eq_ignore_ascii_case(&p))).unwrap_or(0);
    }

    pub fn scan_backups(&mut self, folder: &str) {
        self.backups_found = if folder.trim().is_empty() { vec![] } else { engine::find_backups(Path::new(folder.trim())) };
        self.index = None;
        self.links.clear();
        if let Some(first) = self.backups_found.first().cloned() {
            self.load_backup(&first);
        }
    }

    pub fn load_backup(&mut self, dir: &Path) {
        self.index = BackupIndex::load(&engine::index_file(dir)).map(|i| (dir.to_path_buf(), i));
        self.links.clear();
        // Link users with the same name automatically.
        if let Some((_, idx)) = &self.index {
            for u in &idx.users {
                if let Some(local) = self.local_profiles.iter().find(|l| l.eq_ignore_ascii_case(u)) {
                    self.links.push((u.clone(), local.clone()));
                }
            }
        }
    }

    // ------------------------------------------------------------------ job

    fn sources_for(&self, user: &str, item: &ItemDef) -> Vec<String> {
        let key = (user.to_string(), item.id);
        let text = self.paths.get(&key).cloned().unwrap_or_default();
        items::split_patterns(&text)
    }

    /// The item's folders that aren't already inside another selected whole folder (for example
    /// Screenshots inside Pictures, or My Games inside Documents), so nothing is copied twice.
    fn sources_not_covered(&self, user: &str, item: &ItemDef, selected: &[&'static ItemDef]) -> Vec<String> {
        let sources = self.sources_for(user, item);
        if !matches!(item.kind, Kind::Folder | Kind::Patterns(_)) {
            return sources;
        }
        let parents: Vec<String> = selected
            .iter()
            .filter(|o| o.id != item.id && is_whole_folder(o))
            .flat_map(|o| self.sources_for(user, o))
            .map(|p| format!("{}\\", p.trim_end_matches('\\').to_lowercase()))
            .collect();
        sources.into_iter().filter(|s| !parents.iter().any(|p| s.to_lowercase().starts_with(p.as_str()))).collect()
    }

    pub fn build_spec(&self) -> JobSpec {
        let mut tasks = Vec::new();
        // Wallpaper picture to apply at the end (only for the person signed in to this PC).
        let mut set_wallpaper: Option<PathBuf> = None;
        // Restored settings to apply once copied (signed-in user only).
        let mut apply_after: Vec<(items::Gen, PathBuf)> = Vec::new();
        let mut wallpaper_style: Option<(String, String)> = None;
        // Lively Wallpaper: data to adjust once copied, and its caches to leave out.
        let mut lively_moved: Vec<Moved> = Vec::new();
        let mut lively_left_out: Vec<PathBuf> = Vec::new();
        // What open programs could be using where it's put back.
        let mut in_use: Vec<InUse> = Vec::new();
        let me = system::current_user();
        let mut entries = Vec::new();
        let mut no_repeats: Vec<usize> = Vec::new();
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let backup_root = self.backup_root();
        let users = self.source_users();
        let user_items: Vec<&'static ItemDef> = CATALOG.iter().filter(|i| i.scope == Scope::User && self.is_checked(i.id)).collect();
        let public_items: Vec<&'static ItemDef> = CATALOG.iter().filter(|i| i.scope == Scope::Public && self.is_checked(i.id)).collect();

        match self.mode {
            Mode::Backup => {
                for user in &users {
                    let profile = system::profile_root(&self.source_drive, user);
                    for item in &user_items {
                        if let Kind::Generated(g) = item.kind {
                            if !self.can_save_generated(user, item) {
                                continue;
                            }
                            let source = if self.source_is_running() { Source::Generated(g) } else { Source::OldGenerated(g, self.old_windows(&[])) };
                            let stored = PathBuf::from(user).join(item.id);
                            tasks.push(Task { label: format!("{} - {}", user, item.label), source, target: backup_root.join(&stored) });
                            entries.push(IndexEntry { user: Some(user.clone()), item: item.id.to_string(), template: format!("{{P}}{}", item.id), stored: stored.to_string_lossy().to_string(), is_file: false, extra: None });
                            continue;
                        }
                        let sources = self.sources_not_covered(user, item, &user_items);
                        let multi = sources.len() > 1;
                        for (i, src) in sources.iter().enumerate() {
                            let mut stored = PathBuf::from(user).join(item.id);
                            if multi {
                                stored.push(i.to_string());
                            }
                            let source = make_source(item, src, None);
                            let is_file = matches!(source, Source::File(_));
                            let file_name = Path::new(src).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                            if is_file {
                                stored.push(&file_name);
                            }
                            // Where a restore puts it back: the template matching this path.
                            let template = if item.kind == Kind::Wallpaper {
                                format!("{{P}}Pictures\\Wallpaper\\{}", file_name)
                            } else {
                                item.paths
                                    .iter()
                                    .find(|t| items::resolve(t, &profile, &self.source_drive).eq_ignore_ascii_case(src))
                                    .map(|t| t.to_string())
                                    .unwrap_or_else(|| in_profile(src, &profile).map(|rest| format!("{{P}}{rest}")).unwrap_or_else(|| src.clone()))
                            };
                            // The wallpaper's fit (Fill, Fit, Tile...).
                            let extra = if item.kind == Kind::Wallpaper { self.wallpaper_fit(user).map(|(s, t)| format!("{s},{t}")) } else { None };
                            if item.id == "OneDrive" {
                                no_repeats.push(tasks.len());
                            }
                            tasks.push(Task { label: format!("{} - {}", user, item.label), source, target: backup_root.join(&stored) });
                            if item.id == lively::ITEM {
                                let plan = lively::plan(Path::new(src), &self.source_drive, &self.system_drive);
                                lively_left_out.extend(plan.leave_out);
                                tasks.extend(plan.copies.into_iter().map(|(source, to)| Task { label: format!("{} - {}", user, item.label), source, target: backup_root.join(&stored).join(to) }));
                            }
                            entries.push(IndexEntry { user: Some(user.clone()), item: item.id.to_string(), template, stored: stored.to_string_lossy().to_string(), is_file, extra });
                        }
                    }
                }
                for item in &public_items {
                    if let Kind::Generated(g) = item.kind {
                        let source = if self.source_is_running() {
                            Source::Generated(g)
                        } else if self.can_save_generated("", item) {
                            Source::OldGenerated(g, self.old_windows(&users))
                        } else {
                            continue;
                        };
                        let stored = PathBuf::from("Public").join(item.id);
                        tasks.push(Task { label: item.label.to_string(), source, target: backup_root.join(&stored) });
                        entries.push(IndexEntry {
                            user: None,
                            item: item.id.to_string(),
                            template: format!("{{D}}Users\\Public\\Documents\\SafeHarbor\\{}", item.id),
                            stored: stored.to_string_lossy().to_string(),
                            is_file: false,
                            extra: None,
                        });
                        continue;
                    }
                    if let Kind::Report(r) = item.kind {
                        let name = match r {
                            items::Report::InstalledSoftware => format!("InstalledSoftwareList_{}.htm", date),
                            items::Report::Printers => format!("PrintersList_{}.htm", date),
                        };
                        let stored = PathBuf::from("Public").join("Reports").join(&name);
                        let source = if self.source_is_running() {
                            Source::Report(r)
                        } else if self.can_read_old_windows() {
                            Source::OldReport(r, self.old_windows(&users))
                        } else {
                            continue;
                        };
                        tasks.push(Task { label: item.label.to_string(), source, target: backup_root.join(&stored) });
                        entries.push(IndexEntry { user: None, item: item.id.to_string(), template: format!("{{D}}Users\\Public\\Desktop\\{}", name), stored: stored.to_string_lossy().to_string(), is_file: true, extra: None });
                        continue;
                    }
                    let sources = self.sources_not_covered("", item, &public_items);
                    let multi = sources.len() > 1;
                    for (i, src) in sources.iter().enumerate() {
                        let mut stored = PathBuf::from("Public").join(item.id);
                        if multi {
                            stored.push(i.to_string());
                        }
                        let source = make_source(item, src, None);
                        if matches!(&source, Source::Dir { patterns: Some(names), .. } if names.is_empty()) {
                            // No fonts were added on this PC.
                            continue;
                        }
                        let is_file = matches!(source, Source::File(_));
                        if is_file {
                            stored.push(Path::new(src).file_name().unwrap_or_default());
                        }
                        let template = item
                            .paths
                            .iter()
                            .find(|t| items::resolve(t, "", &self.source_drive).eq_ignore_ascii_case(src))
                            .map(|t| t.to_string())
                            .unwrap_or_else(|| src.clone());
                        tasks.push(Task { label: item.label.to_string(), source, target: backup_root.join(&stored) });
                        entries.push(IndexEntry { user: None, item: item.id.to_string(), template, stored: stored.to_string_lossy().to_string(), is_file, extra: None });
                    }
                }
                for folder in &self.extra_folders {
                    let stored = PathBuf::from("AdditionalFolders").join(drive_less(folder));
                    let flat = self.extra_flat.contains(folder);
                    tasks.push(Task { label: format!("Additional Folders - {}", folder), source: Source::Dir { path: folder.into(), patterns: None, junk: Junk::None, flat }, target: backup_root.join(&stored) });
                    entries.push(IndexEntry { user: None, item: "AdditionalFolders".into(), template: folder.clone(), stored: stored.to_string_lossy().to_string(), is_file: false, extra: None });
                }
                for file in &self.extra_files {
                    let stored = PathBuf::from("AdditionalFiles").join(drive_less(file));
                    tasks.push(Task { label: "Additional Files".into(), source: Source::File(file.into()), target: backup_root.join(&stored) });
                    entries.push(IndexEntry { user: None, item: "AdditionalFiles".into(), template: file.clone(), stored: stored.to_string_lossy().to_string(), is_file: true, extra: None });
                }
                let pats = items::split_patterns(&self.wildcards);
                if !pats.is_empty() {
                    let stored = PathBuf::from("AdditionalFiles").join("Search");
                    tasks.push(Task {
                        label: format!("Search files on system drive ({})", self.wildcards.trim()),
                        source: Source::Dir { path: PathBuf::from(&self.source_drive), patterns: Some(pats), junk: Junk::None, flat: false },
                        target: backup_root.join(&stored),
                    });
                    entries.push(IndexEntry { user: None, item: "AdditionalFiles".into(), template: "{D}".into(), stored: stored.to_string_lossy().to_string(), is_file: false, extra: None });
                }
            }
            Mode::Restore => {
                if let Some((root, index)) = &self.index {
                    for entry in &index.entries {
                        let wanted = match entry.item.as_str() {
                            "AdditionalFolders" | "AdditionalFiles" => true,
                            id => self.is_checked(id),
                        };
                        if !wanted {
                            continue;
                        }
                        let def = items::find(&entry.item);
                        let label_item = def.map(|d| d.label).unwrap_or(entry.item.as_str());
                        // Older backups may hold a folder twice (Screenshots and the whole Pictures):
                        // restore it once, with its parent.
                        if def.map(|d| matches!(d.kind, Kind::Folder | Kind::Patterns(_))).unwrap_or(false) {
                            let tpl = format!("{}\\", entry.template.trim_end_matches('\\').to_lowercase());
                            let covered = index.entries.iter().any(|o| {
                                o.item != entry.item
                                    && o.user == entry.user
                                    && !o.is_file
                                    && self.is_checked(&o.item)
                                    && items::find(&o.item).map(is_whole_folder).unwrap_or(false)
                                    && tpl.starts_with(&format!("{}\\", o.template.trim_end_matches('\\').to_lowercase()))
                            });
                            if covered {
                                continue;
                            }
                        }
                        let leaf = Path::new(&entry.stored).file_name().map(|f| f.to_os_string()).unwrap_or_default();
                        if entry.item == "Wallpaper" && self.restore_to_original {
                            if let Some(u) = &entry.user {
                                if self.links.iter().any(|(s, t)| s == u && t.eq_ignore_ascii_case(&me)) {
                                    let profile = system::profile_root(&self.system_drive, &me);
                                    set_wallpaper = Some(PathBuf::from(items::resolve(&entry.template, &profile, &self.system_drive)));
                                    wallpaper_style = entry.extra.as_deref().and_then(|e| e.split_once(',')).map(|(s, t)| (s.to_string(), t.to_string()));
                                }
                            }
                        }
                        let (targets, label): (Vec<PathBuf>, String) = match &entry.user {
                            Some(u) => {
                                let t = self
                                    .links
                                    .iter()
                                    .filter(|(s, _)| s == u)
                                    .map(|(_, t)| {
                                        let profile = system::profile_root(&self.system_drive, t);
                                        if let Some(Kind::Generated(g)) = def.map(|d| d.kind) {
                                            // Saved settings (Wi-Fi, icon layout, keys...) go into Documents\SafeHarbor,
                                            // and Wi-Fi and icon layout are put back automatically for the signed-in user.
                                            let dir = PathBuf::from(items::resolve(&format!("{{P}}Documents\\SafeHarbor\\{}", entry.item), &profile, &self.system_drive));
                                            if self.restore_to_original
                                                && t.eq_ignore_ascii_case(&me)
                                                && matches!(
                                                    g,
                                                    items::Gen::WifiKeys
                                                        | items::Gen::DesktopLayout
                                                        | items::Gen::BrowserPasswords
                                                        | items::Gen::MailPasswords
                                                        | items::Gen::WindowsCredentials
                                                        | items::Gen::MappedDrives
                                                        | items::Gen::Accessibility
                                                        | items::Gen::RdpHistory
                                                        | items::Gen::Putty
                                                )
                                            {
                                                apply_after.push((g, dir.clone()));
                                            }
                                            if self.restore_to_original {
                                                return dir;
                                            }
                                        }
                                        if self.restore_to_original {
                                            if entry.item == lively::ITEM {
                                                // Data of both versions goes back to both; otherwise to the one that's installed.
                                                let only = index.entries.iter().filter(|e| e.item == entry.item && e.user == entry.user).count() == 1;
                                                let template = if only && lively::TEMPLATES.contains(&entry.template.as_str()) { lively::target_template(&entry.template, &profile, &self.system_drive) } else { &entry.template };
                                                let to = PathBuf::from(items::resolve(template, &profile, &self.system_drive));
                                                lively_moved.push(Moved::new(&root.join(&entry.stored), &to, u, &profile, &self.system_drive, t.eq_ignore_ascii_case(&me)));
                                                return to;
                                            }
                                            PathBuf::from(items::resolve(&entry.template, &profile, &self.system_drive))
                                        } else {
                                            folder_path(&self.restore_location).join(t).join(&entry.item).join(&leaf)
                                        }
                                    })
                                    .collect();
                                (t, format!("{} - {}", u, label_item))
                            }
                            None => {
                                let t = if !self.restore_to_original {
                                    folder_path(&self.restore_location).join(&entry.stored)
                                } else if entry.template == "{D}" {
                                    // A search of the whole drive was stored relative to the drive root.
                                    PathBuf::from(&self.system_drive)
                                } else {
                                    PathBuf::from(items::resolve(&entry.template, "", &self.system_drive))
                                };
                                // Printers go back in once their folder is copied; local policies get applied.
                                if let Some(Kind::Generated(g)) = def.map(|d| d.kind) {
                                    if self.restore_to_original {
                                        apply_after.push((g, t.clone()));
                                    }
                                }
                                if entry.item == "LocalPolicies" && self.restore_to_original {
                                    apply_after.push((items::Gen::LocalPolicies, t.clone()));
                                }
                                (vec![t], label_item.to_string())
                            }
                        };
                        if self.restore_to_original {
                            let used = |profile| InUse { item: entry.item.clone(), profile };
                            match &entry.user {
                                Some(u) => in_use.extend(self.links.iter().filter(|(s, _)| s == u).map(|(_, t)| used(Some(system::profile_root(&self.system_drive, t).into())))),
                                None => in_use.push(used(None)),
                            }
                        }
                        let src = root.join(&entry.stored);
                        for target in targets {
                            let source = if entry.is_file {
                                Source::File(src.clone())
                            } else if self.restore_to_original && matches!(entry.item.as_str(), "Fonts" | "UserFonts") {
                                let mine = entry.user.as_ref().is_none_or(|u| self.links.iter().any(|(s, t)| s == u && t.eq_ignore_ascii_case(&me)));
                                if mine {
                                    apply_after.push((if entry.item == "Fonts" { items::Gen::Fonts } else { items::Gen::UserFonts }, src.clone()));
                                }
                                Source::Dir { path: src.clone(), patterns: Some(fonts::missing(&src, &target)), junk: Junk::None, flat: true }
                            } else {
                                Source::Dir { path: src.clone(), patterns: None, junk: Junk::None, flat: false }
                            };
                            tasks.push(Task { label: label.clone(), source, target });
                        }
                    }
                }
            }
            Mode::Transfer => {
                for (src_user, dst_user) in &self.links {
                    let dst_profile = system::profile_root(&self.system_drive, dst_user);
                    let src_profile = system::profile_root(&self.source_drive, src_user);
                    for item in &user_items {
                        let sources = self.sources_not_covered(src_user, item, &user_items);
                        let only = sources.len() == 1;
                        if !sources.is_empty() {
                            in_use.push(InUse { item: item.id.into(), profile: Some(PathBuf::from(&dst_profile)) });
                        }
                        for src in sources {
                            let target = if item.kind == Kind::Wallpaper {
                                let w = PathBuf::from(items::resolve("{P}Pictures\\Wallpaper", &dst_profile, &self.system_drive))
                                    .join(Path::new(&src).file_name().unwrap_or_default());
                                if dst_user.eq_ignore_ascii_case(&me) {
                                    set_wallpaper = Some(w.clone());
                                    wallpaper_style = self.wallpaper_fit(src_user);
                                }
                                w
                            } else {
                                match item.paths.iter().find(|t| items::resolve(t, &src_profile, &self.source_drive).eq_ignore_ascii_case(&src)) {
                                    Some(t) if item.id == lively::ITEM && only => PathBuf::from(items::resolve(lively::target_template(t, &dst_profile, &self.system_drive), &dst_profile, &self.system_drive)),
                                    Some(t) => PathBuf::from(items::resolve(t, &dst_profile, &self.system_drive)),
                                    // A file picked by hand goes where the program looks for it.
                                    None if item.kind == Kind::File => PathBuf::from(items::resolve(item.paths[0], &dst_profile, &self.system_drive)),
                                    None if item.id == "OneDrive" => PathBuf::from(&dst_profile).join(Path::new(&src).file_name().unwrap_or_default()),
                                    None => PathBuf::from(&dst_profile).join(item.id),
                                }
                            };
                            let label = format!("{} => {} - {}", src_user, dst_user, item.label);
                            if item.id == "OneDrive" {
                                no_repeats.push(tasks.len());
                            }
                            if item.id == "UserFonts" && dst_user.eq_ignore_ascii_case(&me) {
                                apply_after.push((items::Gen::UserFonts, PathBuf::from(&src)));
                            }
                            tasks.push(Task { label: label.clone(), source: make_source(item, &src, Some(&target)), target: target.clone() });
                            if item.id == lively::ITEM {
                                let plan = lively::plan(Path::new(&src), &self.source_drive, &self.system_drive);
                                let mut moved = Moved::new(Path::new(&src), &target, src_user, &dst_profile, &self.system_drive, dst_user.eq_ignore_ascii_case(&me));
                                moved.from_library = plan.library;
                                lively_moved.push(moved);
                                lively_left_out.extend(plan.leave_out);
                                tasks.extend(plan.copies.into_iter().map(|(source, to)| Task { label: label.clone(), source, target: target.join(to) }));
                            }
                        }
                    }
                }
                if !self.public_hidden() {
                    for item in &public_items {
                        if let Kind::Report(r) = item.kind {
                            // The old PC's programs, as a page on this PC's Public Desktop.
                            if r == items::Report::InstalledSoftware && self.can_read_old_windows() {
                                let old_users: Vec<String> = self.links.iter().map(|(s, _)| s.clone()).collect();
                                tasks.push(Task {
                                    label: item.label.to_string(),
                                    source: Source::OldReport(r, self.old_windows(&old_users)),
                                    target: PathBuf::from(items::resolve(&format!("{{D}}Users\\Public\\Desktop\\InstalledSoftwareList_{}.htm", date), "", &self.system_drive)),
                                });
                            }
                            continue;
                        }
                        for src in self.sources_not_covered("", item, &public_items) {
                            let tpl = item.paths.iter().find(|t| items::resolve(t, "", &self.source_drive).eq_ignore_ascii_case(&src));
                            let Some(t) = tpl else { continue };
                            let target = PathBuf::from(items::resolve(t, "", &self.system_drive));
                            in_use.push(InUse { item: item.id.into(), profile: None });
                            if item.id == "Fonts" {
                                apply_after.push((items::Gen::Fonts, PathBuf::from(&src)));
                            }
                            tasks.push(Task { label: item.label.to_string(), source: make_source(item, &src, Some(&target)), target });
                        }
                    }
                }
                for folder in &self.extra_folders {
                    let target = PathBuf::from(&self.system_drive).join(strip_drive(folder));
                    let flat = self.extra_flat.contains(folder);
                    tasks.push(Task { label: format!("Additional Folders - {}", folder), source: Source::Dir { path: folder.into(), patterns: None, junk: Junk::None, flat }, target });
                }
                for file in &self.extra_files {
                    let target = PathBuf::from(&self.system_drive).join(strip_drive(file));
                    tasks.push(Task { label: "Additional Files".into(), source: Source::File(file.into()), target });
                }
            }
        }

        // On a rescue disk these would change the rescue disk's Windows, not the one restored to.
        if system::is_winpe() {
            apply_after.clear();
            // Nor do its programs use that Windows' files.
            in_use.clear();
        }

        let pc = self.pc();
        let index = if self.mode == Mode::Backup {
            Some(BackupIndex {
                app: APP_NAME.into(),
                version: 1,
                computer: pc.name.clone(),
                date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                source_drive: self.source_drive.clone(),
                users: users.clone(),
                entries,
            })
        } else {
            None
        };
        JobSpec {
            mode: self.mode,
            tasks,
            no_repeats,
            not_chosen: if self.mode == Mode::Restore { vec![] } else { self.not_chosen() },
            pc,
            exclude_files: if self.exclude_files_on { items::split_patterns(&self.exclude_files) } else { vec![] },
            exclude_dirs: self.exclude_folders.iter().filter(|_| self.exclude_folders_on).map(PathBuf::from).chain(lively_left_out).collect(),
            skip_browser_cache: self.skip_browser_cache,
            on_exists: self.on_exists,
            purge: self.purge && self.mode == Mode::Backup,
            keep_folder_dates: self.keep_folder_dates,
            check_size: self.get_size,
            remove_source: self.remove_source && self.mode != Mode::Backup,
            after: self.after,
            backup_root: if self.mode == Mode::Backup { Some(backup_root) } else { None },
            backup_location: if self.mode == Mode::Backup { Some(folder_path(&self.backup_location)) } else { None },
            index,
            password_exports: vec![],
            set_wallpaper,
            apply_after,
            wallpaper_style,
            lively: lively_moved,
            in_use,
            close_programs: false,
            use_vss: self.settings.use_vss && self.is_admin && !system::is_winpe(),
            verify_contents: self.settings.verify_contents,
            copy_timeout: self.settings.copy_timeout_secs,
            exclude_dir_names: if self.settings.exclude_folder_names_on { items::split_patterns(&self.settings.exclude_folder_names) } else { vec![] },
            bookmarks_only: self.settings.bookmarks_only,
            keep_logs: self.settings.keep_logs,
            // Restore / transfer: the log also goes on the signed-in user's desktop. On a rescue disk
            // that desktop is gone after a restart, so it goes on the restored Windows' Public Desktop.
            desktop_log_dir: if self.mode == Mode::Backup || !self.settings.desktop_logs {
                None
            } else if system::is_winpe() {
                Some(PathBuf::from(&self.system_drive).join("Users").join("Public").join("Desktop"))
            } else {
                Some(system::my_desktop())
            },
            event_log: self.settings.event_log,
            email: if self.settings.email.when == crate::settings::EmailWhen::Never { None } else { Some(self.settings.email.clone()) },
        }
    }

    /// How a user's wallpaper fits the screen.
    fn wallpaper_fit(&self, user: &str) -> Option<(String, String)> {
        if self.can_gather(user) {
            system::wallpaper_style()
        } else {
            system::old_wallpaper(&system::profile_root(&self.source_drive, user)).1
        }
    }

    /// Folders with the users' own files that a backup or transfer would leave out without a word:
    /// OneDrive when it isn't ticked, and a usual folder that still has files after it was moved.
    fn not_chosen(&self) -> Vec<(String, PathBuf, String)> {
        let mut out = Vec::new();
        for user in self.source_users() {
            let profile = system::profile_root(&self.source_drive, &user);
            let ticked = self.is_checked("OneDrive");
            let chosen: Vec<String> = items::find("OneDrive").filter(|_| ticked).map(|i| self.sources_for(&user, i)).unwrap_or_default();
            for dir in system::onedrive_folders(&profile) {
                if !chosen.iter().any(|c| c.trim_end_matches('\\').eq_ignore_ascii_case(&dir)) {
                    out.push((user.clone(), PathBuf::from(dir), "Tick \"Microsoft OneDrive\" to include them.".to_string()));
                }
            }
            for name in items::MOVABLE_FOLDERS {
                let usual = Path::new(&profile).join(name);
                if self.is_checked(name) && system::known_folder(&profile, name).is_some() && system::has_files(&usual) {
                    out.push((user.clone(), usual, format!("Windows uses another folder for {name} now: add this one under \"Extra files and folders\" to include them.")));
                }
            }
        }
        out
    }

    pub fn start_job(&mut self, ctx: &egui::Context) {
        if self.mode == Mode::Restore && !self.restore_to_original && self.restore_location.trim().is_empty() {
            self.modal = Some(Modal::Message("Please choose where to restore the files.".into()));
            return;
        }
        let spec = self.build_spec();
        if spec.tasks.is_empty() {
            self.modal = Some(Modal::Message("No file to copy".into()));
            return;
        }
        // Remember the choices for next time.
        self.settings.last_backup_folder = self.backup_location.clone();
        self.settings.backup_in_subfolder = self.use_subfolder;
        self.settings.subfolder_pattern = self.subfolder_pattern.clone();
        self.settings.keep_folders_dates = self.keep_folder_dates;
        self.settings.get_backup_size_before_run = self.get_size;
        self.settings.on_exists = self.on_exists;
        self.settings.after_job = self.after;
        self.settings.exclude_files = self.exclude_files.clone();
        self.settings.exclude_files_on = self.exclude_files_on;
        self.settings.save();
        if self.mode == Mode::Backup && passwords_target(&spec).is_some() {
            let profiles = exports::profiles();
            if !profiles.is_empty() {
                self.modal = Some(Modal::ExportPasswords(Box::new(ExportPasswords::new(spec, profiles))));
                return;
            }
        }
        self.close_programs_then_run(spec, false, ctx);
    }

    /// Start the job, or first show the open programs that have to be closed for it.
    pub fn close_programs_then_run(&mut self, spec: JobSpec, retry: bool, ctx: &egui::Context) {
        let open = programs::find(&spec.in_use);
        if open.is_empty() {
            self.run_job(spec, retry, ctx);
        } else {
            self.modal = Some(Modal::ClosePrograms(Box::new(ClosePrograms { spec, retry, open, checked: std::time::Instant::now(), stuck: Vec::new() })));
        }
    }

    pub fn run_job(&mut self, spec: JobSpec, retry: bool, ctx: &egui::Context) {
        if !retry {
            self.last_spec = Some(spec.clone());
            self.passwords_prompted = false;
        }
        let c = ctx.clone();
        self.job = Some(engine::start(spec, move || c.request_repaint()));
        self.apply_to_all = false;
        self.screen = Screen::Job;
    }

    /// Create the account typed in the "new user" box, then link the chosen source user to it.
    pub fn create_new_user(&mut self) {
        let f = self.new_user.clone();
        if let Err(e) = system::valid_user_name(&f.name) {
            self.new_user.error = e;
            return;
        }
        if f.password != f.password2 {
            self.new_user.error = "The two passwords don't match.".into();
            return;
        }
        let result = system::create_local_user(&f.name, &f.password, f.admin);
        // Even when something went wrong part-way, the account (or its folder) may exist now.
        self.refresh_local_profiles();
        match result {
            Ok((folder, existed)) => {
                if !self.local_profiles.iter().any(|p| p.eq_ignore_ascii_case(&folder)) {
                    self.local_profiles.push(folder.clone());
                }
                if let Some(i) = self.local_profiles.iter().position(|p| p.eq_ignore_ascii_case(&folder)) {
                    self.link_dst = i;
                }
                let mut text = if existed {
                    format!("The account \"{}\" was already on this PC; its user folder is ready", f.name.trim())
                } else {
                    format!("The account \"{}\" was created", f.name.trim())
                };
                if let Some(src) = self.link_sources().get(self.link_src).cloned() {
                    let dst = self.local_profiles[self.link_dst].clone();
                    if !self.links.iter().any(|(a, b)| *a == src && *b == dst) {
                        self.links.push((src.clone(), dst.clone()));
                        self.reset_job_state();
                    }
                    text.push_str(&format!(" and {} is now linked to it", src));
                }
                text.push('.');
                if f.password.is_empty() && !existed {
                    text.push_str(" It has no password yet: the customer can sign in and set one.");
                }
                self.new_user = NewUserForm::default();
                self.modal = Some(Modal::Message(text));
            }
            Err(e) => self.new_user.error = e,
        }
    }

    /// Run the last job again for just the files that failed.
    pub fn retry_failed(&mut self, ctx: &egui::Context) {
        let failed = match &self.job {
            Some(j) => j.progress.lock().unwrap().failed.clone(),
            None => return,
        };
        let Some(prev) = &self.last_spec else { return };
        if failed.is_empty() {
            return;
        }
        let spec = engine::retry_spec(prev, &failed);
        self.close_programs_then_run(spec, true, ctx);
    }
}

/// Items that are never ticked automatically (nor by "Select all"), only by hand:
/// passwords & keys (sensitive), whole cloud folders (already in the cloud, and copying them can
/// download gigabytes) and Steam games (often hundreds of GB).
pub fn is_opt_in(item: &ItemDef) -> bool {
    matches!(item.category, Category::Security | Category::Cloud) || matches!(item.id, "Steam" | "LocalPolicies")
}

/// A selected item that copies a whole folder, so anything inside it doesn't need its own copy.
/// Cloud folders don't count: they're opt-in, and the personal folders keep their own place.
fn is_whole_folder(item: &ItemDef) -> bool {
    item.kind == Kind::Folder && !item.browser && item.category != Category::Cloud
}

/// `C:\Users\Sam\OneDrive - Work` -> `OneDrive - Work` (None when it's outside the profile).
fn in_profile<'a>(path: &'a str, profile: &str) -> Option<&'a str> {
    let profile = profile.trim_end_matches('\\');
    path.get(..profile.len()).filter(|p| p.eq_ignore_ascii_case(profile))?;
    path[profile.len()..].strip_prefix('\\').filter(|rest| !rest.is_empty())
}

/// `target`: where a transfer copies it to.
fn make_source(item: &ItemDef, path: &str, target: Option<&Path>) -> Source {
    let p = PathBuf::from(path);
    if item.id == "UserFonts" || (item.id == "Fonts" && fonts::is_windows_fonts(&p)) {
        let names = target.map(|t| fonts::missing(&p, t)).unwrap_or_else(|| fonts::added(&p));
        return Source::Dir { path: p, patterns: Some(names), junk: Junk::None, flat: true };
    }
    match item.kind {
        Kind::Patterns(pats) => Source::Dir { path: p, patterns: Some(pats.iter().map(|s| s.to_string()).collect()), junk: Junk::None, flat: false },
        Kind::File | Kind::Wallpaper => {
            if p.is_dir() {
                Source::Dir { path: p, patterns: None, junk: item.junk(), flat: false }
            } else {
                Source::File(p)
            }
        }
        Kind::Folder => Source::Dir { path: p, patterns: None, junk: item.junk(), flat: false },
        Kind::Report(r) => Source::Report(r),
        Kind::Generated(g) => Source::Generated(g),
    }
}

/// A folder as typed. "D:" means the drive itself ("D:\"): without the backslash, Windows takes
/// what follows as relative to that drive's current folder.
fn folder_path(text: &str) -> PathBuf {
    let t = text.trim();
    if t.len() == 2 && t.ends_with(':') {
        return PathBuf::from(format!("{t}\\"));
    }
    PathBuf::from(t)
}

/// "C:\Data\x" -> "C\Data\x" ; "\\server\share\x" -> "server\share\x" (layout inside a backup).
pub fn drive_less(path: &str) -> PathBuf {
    let s = path.trim_start_matches("\\\\");
    PathBuf::from(s.replacen(':', "", 1))
}

/// "E:\Data\x" -> "Data\x" (same place on another drive).
pub fn strip_drive(path: &str) -> PathBuf {
    let p = Path::new(path);
    let rest: PathBuf = p.components().skip_while(|c| matches!(c, std::path::Component::Prefix(_) | std::path::Component::RootDir)).collect();
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_drive_letters_mean_the_whole_drive() {
        assert_eq!(folder_path(" D: "), PathBuf::from("D:\\"));
        assert_eq!(folder_path("D:\\Backups"), PathBuf::from("D:\\Backups"));
    }

    /// Every ticked user's folders are backed up, not only those of the first user.
    #[cfg(windows)]
    #[test]
    fn every_selected_user_is_backed_up() {
        let base = std::env::temp_dir().join(format!("sh_users_{}", std::process::id()));
        for user in ["Ann", "Bob"] {
            std::fs::create_dir_all(base.join("Users").join(user).join("Desktop")).unwrap();
        }
        let mut app = App::base(None);
        app.source_drive = format!("{}\\", base.display());
        app.refresh_profiles();
        app.user_checked = vec![true, true];
        app.backup_location = base.join("out").display().to_string();
        app.init_checks();
        let spec = app.build_spec();
        for user in ["Ann", "Bob"] {
            let label = format!("{user} - Windows desktop");
            assert!(spec.tasks.iter().any(|t| t.label == label), "{user}'s desktop is missing");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A drive with a Windows that isn't running, where OneDrive has moved Documents: they're found
    /// past the links Windows keeps in the usual folder, and the PC's own name and wallpaper are used.
    #[cfg(windows)]
    #[test]
    fn a_drive_with_onedrive_folders() {
        use crate::hive::testing::hive;
        // Once with the user's registry file, once without (in use, or damaged).
        for registry in [true, false] {
            let base = std::env::temp_dir().join(format!("sh_onedrive_job_{}_{registry}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let ann = base.join("Users").join("Ann");
            let (docs, one, config) = (ann.join("Documents"), ann.join("OneDrive"), base.join("Windows").join("System32").join("config"));
            for d in [&docs, &ann.join("Music"), &one.join("Documents").join("Empty"), &one.join("Attachments"), &config] {
                std::fs::create_dir_all(d).unwrap();
            }
            std::fs::write(ann.join("Music").join("song.mp3"), "x").unwrap();
            assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(docs.join("My Music")).arg(ann.join("Music")).output().unwrap().status.success());
            std::fs::write(one.join("Documents").join("letter.docx"), "letter").unwrap();
            std::fs::write(one.join("Attachments").join("scan.pdf"), "scan").unwrap();
            std::fs::write(ann.join("beach.jpg"), "beach").unwrap();
            if registry {
                std::fs::write(
                    ann.join("NTUSER.DAT"),
                    hive(&[
                        (r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders", "Personal", r"C:\Users\Ann\OneDrive\Documents"),
                        (r"Control Panel\Desktop", "WallPaper", r"C:\Users\Ann\beach.jpg"),
                        (r"Control Panel\Desktop", "WallpaperStyle", "10"),
                    ]),
                )
                .unwrap();
                std::fs::write(config.join("SYSTEM"), hive(&[(r"ControlSet001\Control\ComputerName\ComputerName", "ComputerName", "ANNS-PC")])).unwrap();
            }
            let mut app = App::base(None);
            app.source_drive = format!("{}\\", base.display());
            app.windows_dir = base.join("Windows").display().to_string();
            app.refresh_profiles();
            app.user_checked = vec![true];
            app.backup_location = base.join("out").display().to_string();
            app.use_subfolder = true;
            app.subfolder_pattern = "#COMPUTERNAME#".into();
            app.init_checks();
            assert!(!app.is_checked("OneDrive"));
            let finish = |app: &App| {
                let handle = engine::start(app.build_spec(), || {});
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    let p = handle.progress.lock().unwrap();
                    if p.phase == engine::Phase::Done {
                        return p.clone();
                    }
                }
            };
            let missed = |p: &engine::Progress| p.log.iter().any(|l| l.text.contains("Ann: 1 file(s)") && l.text.contains("scan.pdf"));
            let p = finish(&app);
            assert!(missed(&p), "{:#?}", p.log);
            let root = app.backup_root();
            assert_eq!(root.ends_with("ANNS-PC"), registry, "{}", root.display());
            assert!(root.join(r"Ann\Documents\letter.docx").is_file() && root.join(r"Ann\Documents\Empty").is_dir());
            assert!(!root.join(r"Ann\Documents\My Music").exists());
            if registry {
                assert!(root.join(r"Ann\Wallpaper\beach.jpg").is_file());
                let index = BackupIndex::load(&engine::index_file(&root)).unwrap();
                assert_eq!(index.computer, "ANNS-PC");
                assert_eq!(index.entries.iter().find(|e| e.item == "Wallpaper").unwrap().extra.as_deref(), Some("10,0"));
            }
            app.checked.insert("OneDrive", true);
            let p = finish(&app);
            assert!(!missed(&p), "{:#?}", p.log);
            assert!(root.join(r"Ann\OneDrive\Attachments\scan.pdf").is_file() && !root.join(r"Ann\OneDrive\Documents").exists());
            let _ = std::fs::remove_dir(docs.join("My Music"));
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    #[cfg(windows)]
    fn run(app: &App) {
        let spec = app.build_spec();
        assert!(!spec.tasks.is_empty());
        let handle = engine::start(spec, || {});
        for _ in 0..600 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let p = handle.progress.lock().unwrap();
            if p.phase == engine::Phase::Done {
                assert_eq!((p.failed_files, p.errors, p.warnings), (0, 0, 0), "{:#?}", p.log);
                return;
            }
        }
        panic!("the job didn't finish");
    }

    /// Lively Wallpaper from backup to another person's profile: a linked video and a moved library
    /// come along, caches don't, and the paths point to the new profile.
    #[cfg(windows)]
    #[test]
    fn lively_wallpaper_backup_and_restore() {
        use serde_json::{json, Value};
        let base = std::env::temp_dir().join(format!("sh_lively_job_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let data = |user: &str| base.join("Users").join(user).join("AppData\\Local\\Lively Wallpaper");
        let (walls, video) = (base.join("walls"), base.join("clips").join("sea.mp4"));
        let linked = "SaveData\\wptmp\\abc";
        for d in [data("Ann").join("WebView2"), walls.join(linked), walls.join("wallpapers\\rain"), base.join("clips"), base.join("Users\\Bob\\Desktop")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let put = |p: PathBuf, v: Value| std::fs::write(p, v.to_string()).unwrap();
        let get = |p: PathBuf| -> Value { serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap() };
        std::fs::write(&video, b"video").unwrap();
        std::fs::write(walls.join("private.txt"), b"not Lively's").unwrap();
        std::fs::write(data("Ann").join("WebView2\\cache"), b"x").unwrap();
        put(data("Ann").join("Settings.json"), json!({ "WallpaperDir": walls }));
        put(data("Ann").join("WallpaperLayout.json"), json!([{ "LivelyInfoPath": walls.join(linked) }]));
        put(walls.join(linked).join("LivelyInfo.json"), json!({ "Type": 7, "IsAbsolutePath": true, "FileName": video }));
        put(walls.join("wallpapers\\rain\\LivelyInfo.json"), json!({ "Type": 1, "IsAbsolutePath": false, "FileName": "index.html" }));

        let mut app = App::base(None);
        app.source_drive = format!("{}\\", base.display());
        app.system_drive = app.source_drive.clone();
        app.refresh_profiles();
        app.user_checked = app.profiles.iter().map(|p| p == "Ann").collect();
        app.backup_location = base.join("out").display().to_string();
        app.use_subfolder = false;
        app.init_checks();
        assert!(app.is_checked(lively::ITEM));
        app.checked.retain(|id, _| *id == lively::ITEM);
        run(&app);
        let root = app.backup_root();
        // Only the backup is left, as on a new PC.
        for d in [&walls, &base.join("clips"), &data("Ann")] {
            std::fs::remove_dir_all(d).unwrap();
        }

        app.mode = Mode::Restore;
        app.restore_to_original = true;
        app.index = BackupIndex::load(&engine::index_file(&root)).map(|i| (root, i));
        app.links = vec![("Ann".into(), "Bob".into())];
        app.init_checks();
        app.checked.retain(|id, _| *id == lively::ITEM);
        run(&app);

        let library = data("Bob").join("Library");
        assert_eq!(get(data("Bob").join("Settings.json"))["WallpaperDir"], json!(library));
        assert_eq!(get(data("Bob").join("WallpaperLayout.json"))[0]["LivelyInfoPath"], json!(library.join(linked)));
        assert_eq!(get(library.join(linked).join("LivelyInfo.json"))["FileName"], "sea.mp4");
        assert!(library.join(linked).join("sea.mp4").is_file() && library.join("wallpapers\\rain\\LivelyInfo.json").is_file());
        assert!(!library.join("private.txt").exists() && !data("Bob").join("WebView2").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
