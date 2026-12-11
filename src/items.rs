//! The catalog of things that can be backed up, restored or transferred.
//!
//! Paths are templates:
//!   `{P}` = the user's profile folder (for example `C:\Users\Sam`)
//!   `{D}` = the root of the Windows drive (for example `C:\`)
//! The paths are the usual Windows locations for each item.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    User,
    Public,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    PersonalFolders,
    WebBrowsers,
    Email,
    Office,
    Misc,
    Cloud,
    Security,
    Public,
}

impl Category {
    pub fn title(self) -> &'static str {
        match self {
            Category::PersonalFolders => "Personal folders:",
            Category::WebBrowsers => "Web browsers:",
            Category::Email => "Email:",
            Category::Office => "Office:",
            Category::Misc => "Misc:",
            Category::Cloud => "Cloud files (local copies):",
            Category::Security => "Passwords & keys (your own data, for migration):",
            Category::Public => "Public data:",
        }
    }
    /// Order of the sections on the "User's data" page (top to bottom).
    pub const USER_ORDER: [Category; 7] = [
        Category::PersonalFolders,
        Category::WebBrowsers,
        Category::Email,
        Category::Office,
        Category::Misc,
        Category::Cloud,
        Category::Security,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Whole folders are copied.
    Folder,
    /// Only files matching these patterns inside the folders (not recursive into other patterns).
    Patterns(&'static [&'static str]),
    /// A single file.
    File,
    /// The desktop wallpaper picture (path read from Windows settings).
    Wallpaper,
    /// A single text report written straight into the backup (installed software, printers).
    Report(Report),
    /// Data gathered from this machine into a folder at backup time (keys, Wi-Fi, exports).
    /// These read only the current machine's own data, for backup and migration.
    Generated(Gen),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Report {
    InstalledSoftware,
    Printers,
}

/// A "gathered into a folder" item. Each writes one or more files into a staging folder that is
/// then copied into the backup, exactly like any other folder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gen {
    /// User and system environment variables (`.reg` files).
    EnvVars,
    /// Saved Wi-Fi networks with their keys (`netsh wlan export`, XML, re-importable).
    WifiKeys,
    /// Windows product key and edition, decoded from this machine's registry.
    ProductKeys,
    /// Outlook account and profile settings (`.reg` export).
    OutlookProfiles,
    /// Saved passwords from this user's own browsers, as CSV (for migration).
    BrowserPasswords,
    /// Where the desktop icons are placed (`.reg` export of Explorer's desktop layout).
    DesktopLayout,
    /// The PC's printers with their drivers, ports and settings (Windows' PrintBrm migration file).
    Printers,
}

#[derive(Clone, Copy, Debug)]
pub struct ItemDef {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub scope: Scope,
    pub kind: Kind,
    pub paths: &'static [&'static str],
    /// The original "ticked by default" flag. SafeHarbor now ticks everything it finds except
    /// the opt-in items (app::is_opt_in), so this is kept for reference only.
    #[allow(dead_code)]
    pub default_on: bool,
    /// Browser profile: cache folders can be skipped.
    pub browser: bool,
    /// Letter and colour of the small square icon drawn on the card.
    pub icon: (&'static str, [u8; 3]),
}

const fn user(
    id: &'static str,
    label: &'static str,
    category: Category,
    paths: &'static [&'static str],
    default_on: bool,
    icon: (&'static str, [u8; 3]),
) -> ItemDef {
    ItemDef { id, label, category, scope: Scope::User, kind: Kind::Folder, paths, default_on, browser: false, icon }
}

/// A single file in the profile (for example `.gitconfig`).
const fn user_file(
    id: &'static str,
    label: &'static str,
    category: Category,
    paths: &'static [&'static str],
    icon: (&'static str, [u8; 3]),
) -> ItemDef {
    ItemDef { id, label, category, scope: Scope::User, kind: Kind::File, paths, default_on: false, browser: false, icon }
}

const fn browser(id: &'static str, label: &'static str, paths: &'static [&'static str], icon: (&'static str, [u8; 3])) -> ItemDef {
    ItemDef {
        id,
        label,
        category: Category::WebBrowsers,
        scope: Scope::User,
        kind: Kind::Folder,
        paths,
        default_on: true,
        browser: true,
        icon,
    }
}

const fn public(id: &'static str, label: &'static str, paths: &'static [&'static str], icon: (&'static str, [u8; 3])) -> ItemDef {
    ItemDef {
        id,
        label,
        category: Category::Public,
        scope: Scope::Public,
        kind: Kind::Folder,
        paths,
        default_on: false,
        browser: false,
        icon,
    }
}

const fn gen_item(id: &'static str, label: &'static str, g: Gen, default_on: bool, icon: (&'static str, [u8; 3])) -> ItemDef {
    ItemDef {
        id,
        label,
        category: Category::Security,
        scope: Scope::User,
        kind: Kind::Generated(g),
        paths: &[],
        default_on,
        browser: false,
        icon,
    }
}

use Category::*;

const BLUE: [u8; 3] = [52, 120, 200];
const YEL: [u8; 3] = [230, 170, 40];
const GRN: [u8; 3] = [60, 160, 80];
const RED: [u8; 3] = [200, 60, 50];
const PUR: [u8; 3] = [130, 80, 170];
const ORA: [u8; 3] = [230, 110, 30];
const GRY: [u8; 3] = [100, 110, 120];
const TEAL: [u8; 3] = [30, 150, 160];

pub static CATALOG: &[ItemDef] = &[
    // ---- Personal folders ----
    user("Desktop", "Windows desktop", PersonalFolders, &["{P}Desktop"], true, ("D", BLUE)),
    user("Documents", "My documents", PersonalFolders, &["{P}Documents"], true, ("Dc", YEL)),
    user("Pictures", "My Pictures", PersonalFolders, &["{P}Pictures"], true, ("P", GRN)),
    user("Downloads", "Downloads", PersonalFolders, &["{P}Downloads"], true, ("↓", TEAL)),
    user("Videos", "My Videos", PersonalFolders, &["{P}Videos"], true, ("V", PUR)),
    ItemDef {
        id: "Wallpaper",
        label: "Desktop wallpaper",
        category: PersonalFolders,
        scope: Scope::User,
        kind: Kind::Wallpaper,
        paths: &["{P}AppData\\Roaming\\Microsoft\\Windows\\Themes\\TranscodedWallpaper"],
        default_on: true,
        browser: false,
        icon: ("W", TEAL),
    },
    ItemDef {
        id: "DesktopLayout",
        label: "Desktop icon positions",
        category: PersonalFolders,
        scope: Scope::User,
        kind: Kind::Generated(Gen::DesktopLayout),
        paths: &[],
        default_on: true,
        browser: false,
        icon: ("⊞", BLUE),
    },
    user("QuickLaunch", "Quick Launch toolbar", PersonalFolders, &["{P}AppData\\Roaming\\Microsoft\\Internet Explorer\\Quick Launch"], false, ("Q", GRY)),
    user("Music", "My Music", PersonalFolders, &["{P}Music"], true, ("♪", ORA)),
    ItemDef {
        id: "StartLayout",
        label: "Windows Start screen layout",
        category: PersonalFolders,
        scope: Scope::User,
        kind: Kind::File,
        paths: &["{P}AppData\\Local\\Microsoft\\Windows\\Shell\\LayoutModification.xml"],
        default_on: false,
        browser: false,
        icon: ("S", BLUE),
    },
    user("Avatar", "User account picture (avatar)", PersonalFolders, &["{P}AppData\\Roaming\\Microsoft\\Windows\\AccountPictures"], false, ("A", PUR)),
    user("Objects3D", "3D Objects", PersonalFolders, &["{P}3D Objects"], false, ("3D", GRY)),
    user("Favorites", "Favorites folder", PersonalFolders, &["{P}Favorites"], true, ("★", YEL)),
    user("Contacts", "Contacts", PersonalFolders, &["{P}Contacts"], false, ("C", BLUE)),
    user("SavedGames", "Saved Games", PersonalFolders, &["{P}Saved Games"], false, ("G", GRN)),
    user("Links", "Links (Explorer favorites bar)", PersonalFolders, &["{P}Links"], false, ("Ln", BLUE)),
    user("Searches", "Saved searches", PersonalFolders, &["{P}Searches"], false, ("Se", GRY)),
    user("Screenshots", "Screenshots", PersonalFolders, &["{P}Pictures\\Screenshots"], false, ("Sc", GRN)),
    user("CameraRoll", "Camera Roll", PersonalFolders, &["{P}Pictures\\Camera Roll"], false, ("Cr", PUR)),
    user("GameCaptures", "Game captures (Videos\\Captures)", PersonalFolders, &["{P}Videos\\Captures"], false, ("Gc", PUR)),
    // ---- Web browsers ----
    browser("Firefox", "Mozilla Firefox profiles", &["{P}AppData\\Roaming\\Mozilla\\Firefox"], ("F", ORA)),
    browser("SeaMonkey", "SeaMonkey profiles", &["{P}AppData\\Roaming\\Mozilla\\SeaMonkey"], ("S", BLUE)),
    browser("Waterfox", "Waterfox profiles", &["{P}AppData\\Roaming\\Waterfox"], ("W", TEAL)),
    browser("Edge", "Microsoft Edge profile", &["{P}AppData\\Local\\Microsoft\\Edge\\User Data"], ("E", TEAL)),
    browser("Chrome", "Google Chrome profile", &["{P}AppData\\Local\\Google\\Chrome\\User Data"], ("C", GRN)),
    browser("Opera", "Opera browser profile", &["{P}AppData\\Roaming\\Opera Software\\Opera Stable"], ("O", RED)),
    browser("Chromium", "Chromium browser profile", &["{P}AppData\\Local\\Chromium\\User Data"], ("Cr", BLUE)),
    browser("Vivaldi", "Vivaldi browser profile", &["{P}AppData\\Local\\Vivaldi\\User Data"], ("V", RED)),
    browser("Brave", "Brave browser profile", &["{P}AppData\\Local\\BraveSoftware\\Brave-Browser\\User Data"], ("B", ORA)),
    browser("OperaGX", "Opera GX browser profile", &["{P}AppData\\Roaming\\Opera Software\\Opera GX Stable"], ("GX", RED)),
    // ---- Email ----
    user("Thunderbird", "Mozilla Thunderbird profiles", Email, &["{P}AppData\\Roaming\\Thunderbird"], true, ("T", BLUE)),
    ItemDef {
        id: "OutlookPst",
        label: "Outlook Personal data files (PST/OST)",
        category: Email,
        scope: Scope::User,
        kind: Kind::Patterns(&["*.pst", "*.ost"]),
        paths: &["{P}Documents\\Outlook Files", "{P}AppData\\Local\\Microsoft\\Outlook"],
        default_on: true,
        browser: false,
        icon: ("O", BLUE),
    },
    user("OutlookSignatures", "Outlook signatures files", Email, &["{P}AppData\\Roaming\\Microsoft\\Signatures"], true, ("Sg", BLUE)),
    user("OutlookAutoComplete", "Typed addresses history (auto-complete cache)", Email, &["{P}AppData\\Local\\Microsoft\\Outlook\\RoamCache"], true, ("@", BLUE)),
    user("WAB", "Windows Address Book", Email, &["{P}AppData\\Roaming\\Microsoft\\Address Book"], false, ("AB", GRY)),
    user("WindowsLiveMail", "Windows Live Mail", Email, &["{P}AppData\\Local\\Microsoft\\Windows Live Mail"], true, ("L", BLUE)),
    user("WindowsMail", "Windows Mail", Email, &["{P}AppData\\Local\\Microsoft\\Windows Mail"], false, ("M", BLUE)),
    user("OperaMail", "Opera Mail", Email, &["{P}AppData\\Local\\Opera Mail"], false, ("O", RED)),
    user("PostBox", "PostBox profiles", Email, &["{P}AppData\\Roaming\\Postbox"], true, ("Pb", ORA)),
    user("EMClient", "eM Client", Email, &["{P}AppData\\Roaming\\eM Client"], true, ("eM", TEAL)),
    user("OutlookRules", "Outlook rules, templates & send/receive settings", Email, &["{P}AppData\\Roaming\\Microsoft\\Outlook"], false, ("OR", BLUE)),
    // ---- Office ----
    user("WordStartup", "Microsoft Word startup folder", Office, &["{P}AppData\\Roaming\\Microsoft\\Word\\STARTUP"], false, ("W", BLUE)),
    // Only the *.officeUI files: the rest of this folder is Office's own cache (gigabytes, and
    // Office rewrites it while it runs).
    ItemDef {
        id: "OfficeCustomUI",
        label: "Office ribbon & Quick Access customizations",
        category: Office,
        scope: Scope::User,
        kind: Kind::Patterns(&["*.officeUI"]),
        paths: &["{P}AppData\\Local\\Microsoft\\Office"],
        default_on: false,
        browser: false,
        icon: ("Of", ORA),
    },
    user("Templates", "Documents templates", Office, &["{P}AppData\\Roaming\\Microsoft\\Templates"], true, ("Tp", BLUE)),
    ItemDef {
        id: "WordDictionaries",
        label: "Microsoft Word custom dictionaries (*.dic)",
        category: Office,
        scope: Scope::User,
        kind: Kind::Patterns(&["*.dic"]),
        paths: &["{P}AppData\\Roaming\\Microsoft\\UProof"],
        default_on: true,
        browser: false,
        icon: ("Dc", BLUE),
    },
    ItemDef {
        id: "WordAutoCorrect",
        label: "Microsoft Word AutoCorrect entries (*.acl)",
        category: Office,
        scope: Scope::User,
        kind: Kind::Patterns(&["*.acl"]),
        paths: &["{P}AppData\\Roaming\\Microsoft\\Office"],
        default_on: true,
        browser: false,
        icon: ("Ac", BLUE),
    },
    // ---- Misc ----
    user("WindowsCalendar", "Windows calendar", Misc, &["{P}AppData\\Local\\Microsoft\\Windows Calendar"], false, ("31", RED)),
    user("Trillian", "Trillian", Misc, &["{P}AppData\\Roaming\\Trillian"], false, ("Tr", GRN)),
    user("Skype", "Skype", Misc, &["{P}AppData\\Roaming\\Skype", "{P}AppData\\Roaming\\Microsoft\\Skype for Desktop"], false, ("S", TEAL)),
    user("ICQ", "ICQ", Misc, &["{P}AppData\\Roaming\\ICQ"], false, ("I", GRN)),
    user(
        "StickyNotes",
        "Sticky Notes",
        Misc,
        &[
            "{P}AppData\\Local\\Packages\\Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe\\LocalState",
            "{P}AppData\\Roaming\\Microsoft\\Sticky Notes",
        ],
        true,
        ("N", YEL),
    ),
    user("Gadgets", "Windows Gadgets", Misc, &["{P}AppData\\Local\\Microsoft\\Windows Sidebar"], false, ("G", GRY)),
    user("SetPoint", "Logitech SetPoint settings", Misc, &["{P}AppData\\Roaming\\Logitech\\SetPoint"], false, ("L", GRY)),
    user("Picasa", "Picasa albums", Misc, &["{P}AppData\\Local\\Google\\Picasa2Albums", "{P}AppData\\Local\\Google\\Picasa2"], false, ("Pc", PUR)),
    user("BlackBerry", "BlackBerry Desktop settings", Misc, &["{P}AppData\\Roaming\\Research In Motion"], false, ("BB", GRY)),
    user("NetworkPlaces", "Network Places", Misc, &["{P}AppData\\Roaming\\Microsoft\\Windows\\Network Shortcuts"], true, ("NP", TEAL)),
    user("AppleMobileSync", "Apple MobileSync folder (IOS Backups...)", Misc, &["{P}AppData\\Roaming\\Apple Computer\\MobileSync", "{P}Apple\\MobileSync"], false, ("", GRY)),
    user("GoogleEarth", "Google Earth markplaces", Misc, &["{P}AppData\\LocalLow\\Google\\GoogleEarth"], false, ("GE", GRN)),
    user("JavaSites", "Java security sites exceptions list", Misc, &["{P}AppData\\LocalLow\\Sun\\Java\\Deployment\\security"], false, ("J", ORA)),
    user("FileZillaClient", "FileZilla Client settings", Misc, &["{P}AppData\\Roaming\\FileZilla"], true, ("FZ", RED)),
    user("Cura", "Ultimaker Cura settings", Misc, &["{P}AppData\\Roaming\\cura"], false, ("Cu", TEAL)),
    user("UniFi", "Ubiquiti UniFi Database", Misc, &["{P}Ubiquiti UniFi"], false, ("U", BLUE)),
    user("NotepadPP", "Notepad++ settings", Misc, &["{P}AppData\\Roaming\\Notepad++"], true, ("N+", GRN)),
    user("IntelliType", "Microsoft IntelliType Pro settings", Misc, &["{P}AppData\\Roaming\\Microsoft\\IntelliType Pro"], false, ("It", GRY)),
    user("IntelliPoint", "Microsoft IntelliPoint settings", Misc, &["{P}AppData\\Roaming\\Microsoft\\IntelliPoint"], false, ("Ip", GRY)),
    user("ScreenSaver", "Screen saver settings", Misc, &["{P}AppData\\Roaming\\Microsoft\\Windows\\Themes"], false, ("Ss", PUR)),
    // Developer tools
    user("VSCode", "Visual Studio Code settings", Misc, &["{P}AppData\\Roaming\\Code\\User"], false, ("VS", BLUE)),
    user("WindowsTerminal", "Windows Terminal settings", Misc, &["{P}AppData\\Local\\Packages\\Microsoft.WindowsTerminal_8wekyb3d8bbwe\\LocalState"], false, ("WT", GRY)),
    user("PowerShell7", "PowerShell 7 profile", Misc, &["{P}Documents\\PowerShell"], false, ("Ps", BLUE)),
    user("WindowsPowerShell", "Windows PowerShell profile", Misc, &["{P}Documents\\WindowsPowerShell"], false, ("Ps", BLUE)),
    user_file("GitConfig", "Git configuration (.gitconfig)", Misc, &["{P}.gitconfig"], ("Gt", ORA)),
    user_file("NpmRc", "npm configuration (.npmrc)", Misc, &["{P}.npmrc"], ("np", RED)),
    user("JetBrains", "JetBrains IDE settings", Misc, &["{P}AppData\\Roaming\\JetBrains"], false, ("JB", GRY)),
    // Chat & calls
    user("Discord", "Discord", Misc, &["{P}AppData\\Roaming\\discord"], false, ("Dc", PUR)),
    user("Slack", "Slack", Misc, &["{P}AppData\\Roaming\\Slack"], false, ("Sl", PUR)),
    user("Signal", "Signal", Misc, &["{P}AppData\\Roaming\\Signal"], false, ("Si", BLUE)),
    user("Telegram", "Telegram Desktop", Misc, &["{P}AppData\\Roaming\\Telegram Desktop"], false, ("Tg", TEAL)),
    user("Teams", "Microsoft Teams", Misc, &["{P}AppData\\Roaming\\Microsoft\\Teams"], false, ("Te", PUR)),
    user("WhatsApp", "WhatsApp", Misc, &["{P}AppData\\Roaming\\WhatsApp"], false, ("Wa", GRN)),
    user("Zoom", "Zoom", Misc, &["{P}AppData\\Roaming\\Zoom"], false, ("Zo", BLUE)),
    // Games
    user("MyGames", "Game saves (Documents\\My Games)", Misc, &["{P}Documents\\My Games"], false, ("MG", GRN)),
    user("MinecraftSaves", "Minecraft saves", Misc, &["{P}AppData\\Roaming\\.minecraft\\saves"], false, ("Mc", GRN)),
    // Media & tools
    user("OBS", "OBS Studio settings", Misc, &["{P}AppData\\Roaming\\obs-studio"], false, ("OB", GRY)),
    user("Audacity", "Audacity settings", Misc, &["{P}AppData\\Roaming\\audacity"], false, ("Au", ORA)),
    user("VLC", "VLC settings", Misc, &["{P}AppData\\Roaming\\vlc"], false, ("VL", ORA)),
    // ---- Cloud ----
    user("OneDrive", "Microsoft OneDrive", Cloud, &["{P}OneDrive"], false, ("☁", BLUE)),
    user("Dropbox", "Dropbox", Cloud, &["{P}Dropbox"], false, ("Db", BLUE)),
    user("Hubic", "Hubic", Cloud, &["{P}hubiC"], false, ("H", BLUE)),
    user("GoogleDrive", "Google Drive", Cloud, &["{P}Google Drive", "{P}My Drive"], false, ("GD", GRN)),
    user("iCloud", "iCloud Drive", Cloud, &["{P}iCloudDrive"], false, ("iC", GRY)),
    user("MegaSync", "MEGAsync", Cloud, &["{P}MEGAsync"], false, ("Mg", RED)),
    // ---- Passwords & keys (this user's / machine's own data, for migration) ----
    gen_item("BrowserPasswords", "Saved browser passwords (Chrome, Edge, Brave, ...)", Gen::BrowserPasswords, false, ("Pw", RED)),
    gen_item("WifiKeys", "Wi-Fi networks & keys", Gen::WifiKeys, false, ("Wi", TEAL)),
    gen_item("ProductKeys", "Windows product key & edition", Gen::ProductKeys, false, ("Ky", YEL)),
    gen_item("EnvVars", "Environment variables", Gen::EnvVars, false, ("Ev", GRY)),
    gen_item("OutlookProfiles", "Outlook accounts & profile settings", Gen::OutlookProfiles, false, ("Op", BLUE)),
    // ---- Public data ----
    public("CommonDocuments", "Common documents", &["{D}Users\\Public\\Documents"], ("Dc", YEL)),
    public("CommonDesktop", "Common desktop", &["{D}Users\\Public\\Desktop"], ("D", BLUE)),
    public("CommonMusic", "Common music", &["{D}Users\\Public\\Music"], ("♪", ORA)),
    public("CommonPictures", "Common pictures", &["{D}Users\\Public\\Pictures"], ("P", GRN)),
    public("CommonVideos", "Common videos", &["{D}Users\\Public\\Videos"], ("V", PUR)),
    public("PublicDownloads", "Public downloads", &["{D}Users\\Public\\Downloads"], ("↓", TEAL)),
    public("ExpressInvoice", "NCH Express Invoice data", &["{D}ProgramData\\NCH Software\\ExpressInvoice"], ("EI", GRN)),
    public("QuickBooks", "Intuit QuickBooks data (experimental)", &["{D}Users\\Public\\Documents\\Intuit\\QuickBooks"], ("QB", GRN)),
    public("Fonts", "Fonts", &["{D}Windows\\Fonts"], ("Aa", GRY)),
    ItemDef {
        id: "RASPhone",
        label: "RASPhone.pbk (modem settings file)",
        category: Public,
        scope: Scope::Public,
        kind: Kind::File,
        paths: &["{D}ProgramData\\Microsoft\\Network\\Connections\\Pbk\\rasphone.pbk"],
        default_on: false,
        browser: false,
        icon: ("☎", GRY),
    },
    public("Steam", "Steam downloads", &["{D}Program Files (x86)\\Steam\\steamapps"], ("St", BLUE)),
    public("FileZillaServer", "FileZilla Server settings", &["{D}ProgramData\\filezilla-server", "{D}Program Files (x86)\\FileZilla Server"], ("FS", RED)),
    ItemDef {
        id: "PrinterSetup",
        label: "Printers (drivers & settings)",
        category: Public,
        scope: Scope::Public,
        kind: Kind::Generated(Gen::Printers),
        paths: &[],
        default_on: true,
        browser: false,
        icon: ("Pr", BLUE),
    },
    ItemDef {
        id: "SoftwareList",
        label: "Installed software list",
        category: Public,
        scope: Scope::Public,
        kind: Kind::Report(Report::InstalledSoftware),
        paths: &[],
        default_on: true,
        browser: false,
        icon: ("≡", GRY),
    },
    ItemDef {
        id: "PrintersList",
        label: "Printers list",
        category: Public,
        scope: Scope::Public,
        kind: Kind::Report(Report::Printers),
        paths: &[],
        default_on: true,
        browser: false,
        icon: ("Pr", GRY),
    },
];

pub fn find(id: &str) -> Option<&'static ItemDef> {
    CATALOG.iter().find(|i| i.id == id)
}

/// Folders skipped inside browser profiles when "Exclude local browsers cache" is on.
pub const BROWSER_CACHE_DIRS: &[&str] = &[
    "Cache",
    "cache2",
    "Code Cache",
    "GPUCache",
    "GrShaderCache",
    "ShaderCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "CacheStorage",
    "startupCache",
    "thumbnails",
    "Crashpad",
    "crashes",
];

/// Turn a template into a real path.
/// Personal folders Windows or OneDrive can move somewhere else (OneDrive "Known Folder Move"
/// puts Desktop, Documents and Pictures under `OneDrive\`).
const MOVABLE_FOLDERS: &[&str] = &["Desktop", "Documents", "Pictures", "Music", "Videos", "Downloads"];

pub fn resolve(template: &str, profile: &str, drive_root: &str) -> String {
    if !profile.is_empty() {
        if let Some(rest) = template.strip_prefix("{P}") {
            let first = rest.split('\\').next().unwrap_or("");
            if MOVABLE_FOLDERS.contains(&first) {
                if let Some(base) = crate::system::known_folder(profile, first) {
                    return format!("{}{}", base.trim_end_matches('\\'), &rest[first.len()..]);
                }
            }
        }
    }
    let mut p = profile.to_string();
    if !p.ends_with('\\') {
        p.push('\\');
    }
    let mut d = drive_root.to_string();
    if !d.ends_with('\\') {
        d.push('\\');
    }
    template.replace("{P}", &p).replace("{D}", &d)
}

/// Case-insensitive wildcard match supporting `*` and `?` (used for exclusions and patterns).
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Split a ";"-separated list of patterns.
pub fn split_patterns(s: &str) -> Vec<String> {
    s.split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.tmp", "a.TMP"));
        assert!(wildcard_match("*~*.*", "~$doc.docx"));
        assert!(!wildcard_match("*.pst", "a.ost"));
        assert!(wildcard_match("a?c", "abc"));
    }
}
