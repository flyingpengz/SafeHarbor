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
    /// The PC's printers with their drivers, ports and settings (plus Windows' PrintBrm migration file where the PC has that tool).
    Printers,
    /// Office (and QuickBooks) licence keys found on this PC.
    OfficeKeys,
    /// Saved Windows credentials (Credential Manager), put back automatically on restore.
    WindowsCredentials,
    /// Email account passwords (Outlook POP/IMAP accounts, Thunderbird, PostBox).
    MailPasswords,
    /// Mapped network drives (`.reg` export of `HKCU\Network`).
    MappedDrives,
    /// Accessibility, mouse and pointer settings (`.reg` exports).
    Accessibility,
    /// Remote Desktop connection history (`.reg` export).
    RdpHistory,
    /// PuTTY saved sessions and host keys (`.reg` export).
    Putty,
    /// Not gathered: the local group policy folder is copied like any folder, then applied with
    /// `gpupdate` once restored.
    LocalPolicies,
    /// Not gathered: copied fonts, added to Windows' list of fonts once restored (everyone's, and
    /// the signed-in user's own).
    Fonts,
    UserFonts,
}

impl Gen {
    /// Registry keys a gathered item saves as `.reg` files (and imports again on restore).
    pub fn reg_keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Gen::MappedDrives => &[(r"HKCU\Network", "mapped_drives.reg")],
            Gen::Accessibility => &[
                (r"HKCU\Control Panel\Accessibility", "accessibility.reg"),
                (r"HKCU\Software\Microsoft\Accessibility", "accessibility_more.reg"),
                (r"HKCU\Control Panel\Cursors", "mouse_pointers.reg"),
                (r"HKCU\Control Panel\Mouse", "mouse.reg"),
            ],
            Gen::RdpHistory => &[(r"HKCU\Software\Microsoft\Terminal Server Client", "remote_desktop_history.reg")],
            Gen::Putty => &[(r"HKCU\Software\SimonTatham\PuTTY", "putty_sessions.reg")],
            _ => &[],
        }
    }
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

/// A single file shared by every user (for example a program's settings file).
const fn public_file(id: &'static str, label: &'static str, paths: &'static [&'static str], icon: (&'static str, [u8; 3])) -> ItemDef {
    ItemDef { id, label, category: Category::Public, scope: Scope::Public, kind: Kind::File, paths, default_on: false, browser: false, icon }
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
    gen_in(id, label, Category::Security, g, default_on, icon)
}

/// A gathered item shown in another section (saved settings rather than passwords).
const fn gen_in(id: &'static str, label: &'static str, category: Category, g: Gen, default_on: bool, icon: (&'static str, [u8; 3])) -> ItemDef {
    ItemDef {
        id,
        label,
        category,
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
    user_file(
        "QuickAccess",
        "Quick Access pinned folders (File Explorer)",
        PersonalFolders,
        &["{P}AppData\\Roaming\\Microsoft\\Windows\\Recent\\AutomaticDestinations\\f01b4d95cf55d32a.automaticDestinations-ms"],
        ("QA", YEL),
    ),
    user("UserFonts", "Fonts installed for this user", PersonalFolders, &["{P}AppData\\Local\\Microsoft\\Windows\\Fonts"], false, ("Aa", GRY)),
    gen_in("MappedDrives", "Mapped network drives", PersonalFolders, Gen::MappedDrives, true, ("Z:", TEAL)),
    gen_in("Accessibility", "Accessibility, mouse & pointer settings", PersonalFolders, Gen::Accessibility, true, ("Ax", BLUE)),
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
    browser("LibreWolf", "LibreWolf profiles", &["{P}AppData\\Roaming\\librewolf"], ("LW", BLUE)),
    browser("PaleMoon", "Pale Moon profiles", &["{P}AppData\\Roaming\\Moonchild Productions\\Pale Moon"], ("PM", BLUE)),
    browser("ComodoDragon", "Comodo Dragon profile", &["{P}AppData\\Local\\Comodo\\Dragon\\User Data"], ("CD", GRN)),
    browser("IceDragon", "Comodo IceDragon profiles", &["{P}AppData\\Roaming\\Comodo\\IceDragon"], ("ID", TEAL)),
    browser("Epic", "Epic Privacy Browser profile", &["{P}AppData\\Local\\Epic Privacy Browser\\User Data"], ("Ep", GRY)),
    browser("AvastBrowser", "Avast Secure Browser profile", &["{P}AppData\\Local\\AVAST Software\\Browser\\User Data"], ("Av", ORA)),
    browser("AVGBrowser", "AVG Secure Browser profile", &["{P}AppData\\Local\\AVG\\Browser\\User Data"], ("AV", BLUE)),
    browser("Browser360", "360 Browser profile", &["{P}AppData\\Local\\360Chrome\\Chrome\\User Data"], ("36", GRN)),
    browser("Maxthon", "Maxthon browser profile", &["{P}AppData\\Local\\Maxthon\\Application\\User Data", "{P}AppData\\Local\\Maxthon\\User Data"], ("Mx", BLUE)),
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
    user("Mailbird", "Mailbird", Email, &["{P}AppData\\Local\\Mailbird"], true, ("Mb", BLUE)),
    // ---- Office ----
    user("WordStartup", "Microsoft Word startup folder", Office, &["{P}AppData\\Roaming\\Microsoft\\Word\\STARTUP"], false, ("W", BLUE)),
    user("VisioShapes", "Visio custom shapes (My Shapes)", Office, &["{P}Documents\\My Shapes"], false, ("Vs", BLUE)),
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
    user("DaVinci", "DaVinci Resolve projects & settings", Misc, &["{P}AppData\\Roaming\\Blackmagic Design\\DaVinci Resolve"], false, ("DV", RED)),
    // Its linked videos and moved library are added when the job is built (see lively.rs).
    user(crate::lively::ITEM, "Lively Wallpaper (wallpapers & settings)", Misc, crate::lively::TEMPLATES, true, ("LW", PUR)),
    user("Everything", "Everything (search) settings", Misc, &["{P}AppData\\Roaming\\Everything"], false, ("Ev", ORA)),
    user("SyncBack", "SyncBack profiles & settings", Misc, &["{P}AppData\\Local\\2BrightSparks"], false, ("SB", ORA)),
    // Remote access & VPN
    // AnyDesk: only the user's own settings and address book (user.conf); the PC's AnyDesk ID is
    // kept elsewhere, so the new PC keeps its own ID.
    ItemDef {
        id: "AnyDesk",
        label: "AnyDesk settings & address book",
        category: Misc,
        scope: Scope::User,
        kind: Kind::Patterns(&["user.conf"]),
        paths: &["{P}AppData\\Roaming\\AnyDesk"],
        default_on: false,
        browser: false,
        icon: ("AD", RED),
    },
    // RustDesk: the saved connections only (the ID and its keys stay with the old PC).
    user("RustDesk", "RustDesk saved connections", Misc, &["{P}AppData\\Roaming\\RustDesk\\config\\peers"], false, ("RD", BLUE)),
    gen_in("Putty", "PuTTY saved sessions & host keys", Misc, Gen::Putty, false, ("Pt", GRY)),
    user("MRemoteNG", "mRemoteNG connections", Misc, &["{P}AppData\\Roaming\\mRemoteNG"], false, ("mR", GRN)),
    gen_in("RdpHistory", "Remote Desktop connection history", Misc, Gen::RdpHistory, false, ("RDP", BLUE)),
    user("OpenVPN", "OpenVPN connection profiles", Misc, &["{P}OpenVPN\\config", "{P}AppData\\Roaming\\OpenVPN Connect"], false, ("OV", ORA)),
    // Phones & calls
    user("MyPhoneExplorer", "MyPhoneExplorer data", Misc, &["{P}AppData\\Roaming\\MyPhoneExplorer"], false, ("MP", BLUE)),
    user("MicroSIP", "MicroSIP settings & contacts", Misc, &["{P}AppData\\Roaming\\MicroSIP"], false, ("mS", GRN)),
    user("Zoiper", "Zoiper 5 settings & contacts", Misc, &["{P}AppData\\Roaming\\Zoiper5"], false, ("Zp", ORA)),
    // Password managers (their vaults are encrypted with the person's own master password)
    user("Enpass", "Enpass vaults", Misc, &["{P}Documents\\Enpass"], false, ("En", BLUE)),
    user(
        "SafeInCloud",
        "SafeInCloud database",
        Misc,
        &[
            "{P}AppData\\Local\\SafeInCloud",
            "{P}AppData\\Local\\Packages\\51041SafeInCloud.PasswordManagerSafeInCloud_wh7zearnzvtm6\\LocalCache\\Local\\SafeInCloud",
        ],
        false,
        ("SC", TEAL),
    ),
    // Accessibility software
    user("NVDA", "NVDA screen reader settings", Misc, &["{P}AppData\\Roaming\\nvda"], false, ("NV", PUR)),
    user("JAWS", "JAWS screen reader settings", Misc, &["{P}AppData\\Roaming\\Freedom Scientific"], false, ("JW", PUR)),
    // ---- Cloud ----
    user("OneDrive", "Microsoft OneDrive", Cloud, &["{P}OneDrive"], false, ("☁", BLUE)),
    user("Dropbox", "Dropbox", Cloud, &["{P}Dropbox"], false, ("Db", BLUE)),
    user("Hubic", "Hubic", Cloud, &["{P}hubiC"], false, ("H", BLUE)),
    user("GoogleDrive", "Google Drive", Cloud, &["{P}Google Drive", "{P}My Drive"], false, ("GD", GRN)),
    user("iCloud", "iCloud Drive", Cloud, &["{P}iCloudDrive"], false, ("iC", GRY)),
    user("MegaSync", "MEGAsync", Cloud, &["{P}MEGAsync"], false, ("Mg", RED)),
    // ---- Passwords & keys (this user's / machine's own data, for migration) ----
    gen_item("BrowserPasswords", "Saved browser passwords (Chrome, Edge, Firefox, ...)", Gen::BrowserPasswords, false, ("Pw", RED)),
    gen_item("WifiKeys", "Wi-Fi networks & keys", Gen::WifiKeys, false, ("Wi", TEAL)),
    gen_item("ProductKeys", "Windows product key & edition", Gen::ProductKeys, false, ("Ky", YEL)),
    gen_item("EnvVars", "Environment variables", Gen::EnvVars, false, ("Ev", GRY)),
    gen_item("OutlookProfiles", "Outlook accounts & profile settings", Gen::OutlookProfiles, false, ("Op", BLUE)),
    gen_item("OfficeKeys", "Office & QuickBooks licence keys", Gen::OfficeKeys, false, ("OK", YEL)),
    gen_item("WindowsCredentials", "Saved Windows credentials (Credential Manager)", Gen::WindowsCredentials, false, ("Cr", RED)),
    gen_item("MailPasswords", "Email account passwords (Outlook, Thunderbird, ...)", Gen::MailPasswords, false, ("@", RED)),
    // ---- Public data ----
    public("CommonDocuments", "Common documents", &["{D}Users\\Public\\Documents"], ("Dc", YEL)),
    public("CommonDesktop", "Common desktop", &["{D}Users\\Public\\Desktop"], ("D", BLUE)),
    public("CommonMusic", "Common music", &["{D}Users\\Public\\Music"], ("♪", ORA)),
    public("CommonPictures", "Common pictures", &["{D}Users\\Public\\Pictures"], ("P", GRN)),
    public("CommonVideos", "Common videos", &["{D}Users\\Public\\Videos"], ("V", PUR)),
    public("PublicDownloads", "Public downloads", &["{D}Users\\Public\\Downloads"], ("↓", TEAL)),
    public("ExpressInvoice", "NCH Express Invoice data", &["{D}ProgramData\\NCH Software\\ExpressInvoice"], ("EI", GRN)),
    public("QuickBooks", "Intuit QuickBooks data (experimental)", &["{D}Users\\Public\\Documents\\Intuit\\QuickBooks"], ("QB", GRN)),
    // Only the ones that didn't come with Windows (see fonts.rs).
    public("Fonts", "Added fonts", &["{D}Windows\\Fonts"], ("Aa", GRY)),
    // Put back with gpupdate after a restore (see Gen::LocalPolicies).
    public("LocalPolicies", "Local group policies", &["{D}Windows\\System32\\GroupPolicy"], ("GP", GRY)),
    public_file(
        "DrayTekVPN",
        "DrayTek Smart VPN Client profiles",
        &["{D}Program Files\\Draytek\\Smart VPN Client\\profiles.cfg", "{D}Program Files (x86)\\Draytek\\Smart VPN Client\\profiles.cfg"],
        ("DT", BLUE),
    ),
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

/// What can be left out of a copied folder when "Skip cache & log files" is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Junk {
    None,
    /// Browser profile: cache folders.
    Browser,
    /// Chat app: caches, logs, crash dumps and temporary databases.
    Chat,
}

/// Chat apps whose folder mixes the person's data with files the app makes again by itself.
/// Not Trillian or ICQ: their logs are the chat history.
const CHAT_APPS: &[&str] = &["Discord", "Slack", "Signal", "Telegram", "Teams", "WhatsApp", "Zoom"];

impl ItemDef {
    pub fn junk(&self) -> Junk {
        if self.browser {
            Junk::Browser
        } else if CHAT_APPS.contains(&self.id) {
            Junk::Chat
        } else {
            Junk::None
        }
    }
}

/// Folders skipped inside chat apps.
pub const CHAT_JUNK_DIRS: &[&str] = &[
    "Cache",
    "media_cache",
    "Code Cache",
    "GPUCache",
    "GrShaderCache",
    "ShaderCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GraphiteDawnCache",
    "CacheStorage",
    "Crashpad",
    "crashes",
    "dumps",
    "logs",
];

/// Files skipped inside chat apps. Never "*.log": the numbered .log files of a LevelDB folder
/// (Local Storage, IndexedDB) hold its newest data. Its files named just LOG are plain logs.
const CHAT_JUNK_FILES: &[&str] = &["*.tmp", "*.dmp", "*.tmp.enc.db", "*.rlock.db", "LOG", "LOG.old"];

/// A chat app's temporary file, or one that belongs to a temporary database.
pub fn is_chat_junk_file(name: &str) -> bool {
    let base = ["-journal", "-wal", "-shm"].iter().find_map(|s| name.strip_suffix(s)).unwrap_or(name);
    CHAT_JUNK_FILES.iter().any(|p| wildcard_match(p, base))
}

/// Turn a template into a real path.
/// Personal folders Windows or OneDrive can move somewhere else (OneDrive "Known Folder Move"
/// puts Desktop, Documents and Pictures under `OneDrive\`).
pub const MOVABLE_FOLDERS: &[&str] = &["Desktop", "Documents", "Pictures", "Music", "Videos", "Downloads"];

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

    #[test]
    fn chat_junk() {
        for id in CHAT_APPS {
            assert_eq!(find(id).unwrap().junk(), Junk::Chat);
        }
        assert_eq!(find("Chrome").unwrap().junk(), Junk::Browser);
        // Their logs are the chat history.
        assert_eq!(find("Trillian").unwrap().junk(), Junk::None);
        assert_eq!(find("ICQ").unwrap().junk(), Junk::None);
        for name in ["zoomus.tmp.enc.db", "zoomus.tmp.enc.db-journal", "zoomus.zmdb.default.noenc.rlock.db", "x.rlock.db-journal", "a.dmp", "LOG", "LOG.old"] {
            assert!(is_chat_junk_file(name), "{name}");
        }
        for name in ["zoomus.enc.db", "zoomus.zmdb.kvs.enc.db", "zoomus.enc.db-journal", "db.sqlite-wal", "Zoom.us.ini", "000003.log", "settings.json", "Cookies"] {
            assert!(!is_chat_junk_file(name), "{name}");
        }
    }
}
