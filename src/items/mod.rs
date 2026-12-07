//! The catalog of "known items" — well-known folders and application profiles the user can
//! tick instead of browsing for a path. Each item resolves to one or more concrete sources.
//!
//! Clean-room: the set of categories is a feature list (which kinds of data a backup tool
//! offers), and every location here is a published Windows/app convention, resolved from
//! environment variables and standard profile layouts.

use anyhow::{anyhow, Result};
use std::path::PathBuf;

use crate::engine::Source;
use crate::util::expand_env;

/// A catalog entry: an id, a human label, the category it belongs to, and how to resolve it.
pub struct Item {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    /// When true, the item is never ticked automatically (sensitive, or large/slow): the user
    /// opts in. Passwords & keys are always opt-in regardless of this flag.
    pub opt_in: bool,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Public category reserved for shared-data items
pub enum Category {
    PersonalFolders,
    WebBrowsers,
    Mail,
    Cloud,
    Office,
    Developer,
    Chat,
    Games,
    Misc,
    Public,
    Credentials,
}

impl Category {
    pub fn title(self) -> &'static str {
        match self {
            Category::PersonalFolders => "Personal folders",
            Category::WebBrowsers => "Web browsers",
            Category::Mail => "Mail",
            Category::Cloud => "Cloud storage",
            Category::Office => "Office",
            Category::Developer => "Developer",
            Category::Chat => "Chat & calls",
            Category::Games => "Games",
            Category::Misc => "Misc",
            Category::Public => "Public / shared",
            Category::Credentials => "Passwords & keys",
        }
    }
}

enum Kind {
    /// A single folder at an env-expanded path.
    Folder(&'static str),
    /// A folder plus a `/S` style recurse flag.
    FolderShallow(&'static str),
    /// A browser profile root (contains one or more profiles).
    BrowserProfiles { root: &'static str },
    /// Resolved by a dedicated module (credentials, Wi-Fi, product keys).
    Special(Special),
}

#[derive(Clone, Copy)]
pub enum Special {
    BrowserPasswords,
    WifiKeys,
    ProductKeys,
    EnvVars,
    InstalledPrograms,
    OutlookProfiles,
    PrintersList,
}

macro_rules! item {
    ($id:literal, $label:literal, $cat:ident, $kind:expr) => {
        Item {
            id: $id,
            label: $label,
            category: Category::$cat,
            opt_in: false,
            kind: $kind,
        }
    };
}

/// Like `item!`, but never auto-ticked (sensitive or large/slow).
macro_rules! item_in {
    ($id:literal, $label:literal, $cat:ident, $kind:expr) => {
        Item {
            id: $id,
            label: $label,
            category: Category::$cat,
            opt_in: true,
            kind: $kind,
        }
    };
}

/// The full catalog. Paths use `%VAR%` placeholders resolved at run time.
pub fn catalog() -> Vec<Item> {
    vec![
        // Personal folders
        item!("desktop", "Desktop", PersonalFolders, Kind::Folder("%USERPROFILE%\\Desktop")),
        item!("documents", "Documents", PersonalFolders, Kind::Folder("%USERPROFILE%\\Documents")),
        item!("pictures", "Pictures", PersonalFolders, Kind::Folder("%USERPROFILE%\\Pictures")),
        item!("music", "Music", PersonalFolders, Kind::Folder("%USERPROFILE%\\Music")),
        item!("videos", "Videos", PersonalFolders, Kind::Folder("%USERPROFILE%\\Videos")),
        item!("downloads", "Downloads", PersonalFolders, Kind::Folder("%USERPROFILE%\\Downloads")),
        item!("favorites", "Favorites", PersonalFolders, Kind::Folder("%USERPROFILE%\\Favorites")),
        item!("3dobjects", "3D Objects", PersonalFolders, Kind::Folder("%USERPROFILE%\\3D Objects")),
        item!("wallpaper", "Desktop wallpaper", Misc, Kind::Folder("%APPDATA%\\Microsoft\\Windows\\Themes")),
        item!("fonts", "User fonts", Misc, Kind::Folder("%LOCALAPPDATA%\\Microsoft\\Windows\\Fonts")),
        item!("stickynotes", "Sticky Notes", Misc, Kind::Folder("%LOCALAPPDATA%\\Packages\\Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe\\LocalState")),
        // Web browsers (profile roots)
        item!("chrome", "Google Chrome", WebBrowsers, Kind::BrowserProfiles { root: "%LOCALAPPDATA%\\Google\\Chrome\\User Data" }),
        item!("edge", "Microsoft Edge", WebBrowsers, Kind::BrowserProfiles { root: "%LOCALAPPDATA%\\Microsoft\\Edge\\User Data" }),
        item!("brave", "Brave", WebBrowsers, Kind::BrowserProfiles { root: "%LOCALAPPDATA%\\BraveSoftware\\Brave-Browser\\User Data" }),
        item!("vivaldi", "Vivaldi", WebBrowsers, Kind::BrowserProfiles { root: "%LOCALAPPDATA%\\Vivaldi\\User Data" }),
        item!("chromium", "Chromium", WebBrowsers, Kind::BrowserProfiles { root: "%LOCALAPPDATA%\\Chromium\\User Data" }),
        item!("firefox", "Mozilla Firefox", WebBrowsers, Kind::Folder("%APPDATA%\\Mozilla\\Firefox\\Profiles")),
        item!("waterfox", "Waterfox", WebBrowsers, Kind::Folder("%APPDATA%\\Waterfox\\Profiles")),
        item!("seamonkey", "SeaMonkey", WebBrowsers, Kind::Folder("%APPDATA%\\Mozilla\\SeaMonkey\\Profiles")),
        item!("opera", "Opera", WebBrowsers, Kind::Folder("%APPDATA%\\Opera Software\\Opera Stable")),
        // Mail
        item!("thunderbird", "Mozilla Thunderbird", Mail, Kind::Folder("%APPDATA%\\Thunderbird\\Profiles")),
        item!("outlook_data", "Outlook data files (PST/OST)", Mail, Kind::Folder("%LOCALAPPDATA%\\Microsoft\\Outlook")),
        item!("outlook_sig", "Outlook signatures", Mail, Kind::Folder("%APPDATA%\\Microsoft\\Signatures")),
        item!("emclient", "eM Client", Mail, Kind::Folder("%APPDATA%\\eM Client")),
        item!("postbox", "Postbox", Mail, Kind::Folder("%APPDATA%\\Postbox\\Profiles")),
        // Cloud (user data folders only; the services re-sync)
        item!("onedrive", "OneDrive", Cloud, Kind::FolderShallow("%USERPROFILE%\\OneDrive")),
        item!("dropbox", "Dropbox", Cloud, Kind::FolderShallow("%USERPROFILE%\\Dropbox")),
        item!("googledrive", "Google Drive", Cloud, Kind::FolderShallow("%USERPROFILE%\\Google Drive")),
        // Office
        item!("word_templates", "Word templates", Office, Kind::Folder("%APPDATA%\\Microsoft\\Templates")),
        item!("word_dictionaries", "Custom dictionaries", Office, Kind::Folder("%APPDATA%\\Microsoft\\UProof")),
        item!("quicklaunch", "Quick Launch", Office, Kind::Folder("%APPDATA%\\Microsoft\\Internet Explorer\\Quick Launch")),
        // Passwords & keys (resolved by dedicated modules)
        // Personal folders (more)
        item!("saved_games", "Saved Games", PersonalFolders, Kind::Folder("%USERPROFILE%\\Saved Games")),
        item!("links", "Links", PersonalFolders, Kind::Folder("%USERPROFILE%\\Links")),
        item!("contacts", "Contacts", PersonalFolders, Kind::Folder("%USERPROFILE%\\Contacts")),
        item!("searches", "Saved searches", PersonalFolders, Kind::Folder("%USERPROFILE%\\Searches")),
        item!("screenshots", "Screenshots", PersonalFolders, Kind::Folder("%USERPROFILE%\\Pictures\\Screenshots")),
        item!("camera_roll", "Camera Roll", PersonalFolders, Kind::Folder("%USERPROFILE%\\Pictures\\Camera Roll")),
        item!("game_captures", "Game captures", PersonalFolders, Kind::Folder("%USERPROFILE%\\Videos\\Captures")),
        // Browsers (more)
        item!("operagx", "Opera GX", WebBrowsers, Kind::Folder("%APPDATA%\\Opera Software\\Opera GX Stable")),
        // Outlook (thorough)
        item!("outlook_config", "Outlook rules, templates & send/receive", Mail, Kind::FolderShallow("%APPDATA%\\Microsoft\\Outlook")),
        item_in!("outlook_profiles", "Outlook accounts & settings (export)", Mail, Kind::Special(Special::OutlookProfiles)),
        // Developer
        item!("vscode", "VS Code settings", Developer, Kind::Folder("%APPDATA%\\Code\\User")),
        item!("windows_terminal", "Windows Terminal settings", Developer, Kind::Folder("%LOCALAPPDATA%\\Packages\\Microsoft.WindowsTerminal_8wekyb3d8bbwe\\LocalState")),
        item!("powershell_profile", "PowerShell 7 profile", Developer, Kind::Folder("%USERPROFILE%\\Documents\\PowerShell")),
        item!("winps_profile", "Windows PowerShell profile", Developer, Kind::Folder("%USERPROFILE%\\Documents\\WindowsPowerShell")),
        item!("gitconfig", "Git config (.gitconfig)", Developer, Kind::Folder("%USERPROFILE%\\.gitconfig")),
        item!("npmrc", "npm config (.npmrc)", Developer, Kind::Folder("%USERPROFILE%\\.npmrc")),
        item!("jetbrains", "JetBrains IDE settings", Developer, Kind::Folder("%APPDATA%\\JetBrains")),
        // Chat & calls
        item!("discord", "Discord", Chat, Kind::Folder("%APPDATA%\\discord")),
        item!("slack", "Slack", Chat, Kind::Folder("%APPDATA%\\Slack")),
        item!("signal", "Signal", Chat, Kind::Folder("%APPDATA%\\Signal")),
        item!("telegram", "Telegram Desktop", Chat, Kind::Folder("%APPDATA%\\Telegram Desktop")),
        item!("teams", "Microsoft Teams", Chat, Kind::Folder("%APPDATA%\\Microsoft\\Teams")),
        item!("whatsapp", "WhatsApp", Chat, Kind::Folder("%APPDATA%\\WhatsApp")),
        item!("zoom", "Zoom", Chat, Kind::Folder("%APPDATA%\\Zoom")),
        // Games
        item!("my_games", "Game saves (Documents\\My Games)", Games, Kind::Folder("%USERPROFILE%\\Documents\\My Games")),
        item!("minecraft_saves", "Minecraft saves", Games, Kind::Folder("%APPDATA%\\.minecraft\\saves")),
        item_in!("minecraft_all", "Minecraft (whole .minecraft)", Games, Kind::Folder("%APPDATA%\\.minecraft")),
        item_in!("curseforge", "CurseForge instances", Games, Kind::Folder("%USERPROFILE%\\curseforge\\minecraft\\Instances")),
        item_in!("steam_userdata", "Steam user data", Games, Kind::Folder("%PROGRAMFILES(X86)%\\Steam\\userdata")),
        // Media & tools
        item!("obs", "OBS Studio", Misc, Kind::Folder("%APPDATA%\\obs-studio")),
        item!("notepadpp", "Notepad++", Misc, Kind::Folder("%APPDATA%\\Notepad++")),
        item!("audacity", "Audacity", Misc, Kind::Folder("%APPDATA%\\audacity")),
        item!("vlc", "VLC settings", Misc, Kind::Folder("%APPDATA%\\vlc")),
        // System (generated exports)
        item_in!("env_vars", "Environment variables (export)", Misc, Kind::Special(Special::EnvVars)),
        item_in!("installed_programs", "Installed programs list", Public, Kind::Special(Special::InstalledPrograms)),
        item!("printers_list", "Printers list", Public, Kind::Special(Special::PrintersList)),
        // Public / shared data (everyone on this PC)
        item!("common_documents", "Common Documents", Public, Kind::Folder("%PUBLIC%\\Documents")),
        item!("common_desktop", "Common Desktop", Public, Kind::Folder("%PUBLIC%\\Desktop")),
        item!("common_pictures", "Common Pictures", Public, Kind::Folder("%PUBLIC%\\Pictures")),
        item!("common_videos", "Common Videos", Public, Kind::Folder("%PUBLIC%\\Videos")),
        item!("common_music", "Common Music", Public, Kind::Folder("%PUBLIC%\\Music")),
        item!("public_downloads", "Public Downloads", Public, Kind::Folder("%PUBLIC%\\Downloads")),
        item_in!("system_fonts", "Installed fonts", Public, Kind::Folder("%WINDIR%\\Fonts")),
        // Passwords & keys
        item!("browser_passwords", "Saved browser passwords", Credentials, Kind::Special(Special::BrowserPasswords)),
        item!("wifi_keys", "Wi-Fi profiles & keys", Credentials, Kind::Special(Special::WifiKeys)),
        item!("product_keys", "Windows/Office product keys", Credentials, Kind::Special(Special::ProductKeys)),
        item_in!("ssh_keys", "SSH keys (.ssh)", Credentials, Kind::Folder("%USERPROFILE%\\.ssh")),
        item_in!("aws_creds", "AWS credentials (.aws)", Credentials, Kind::Folder("%USERPROFILE%\\.aws")),
        item_in!("azure_creds", "Azure CLI (.azure)", Credentials, Kind::Folder("%USERPROFILE%\\.azure")),
        item_in!("kube_config", "Kubernetes config (.kube)", Credentials, Kind::Folder("%USERPROFILE%\\.kube")),
        item_in!("docker_config", "Docker config (.docker)", Credentials, Kind::Folder("%USERPROFILE%\\.docker")),
        item_in!("filezilla", "FileZilla sites", Credentials, Kind::Folder("%APPDATA%\\FileZilla")),
    ]
}

/// Look up a catalog entry by id.
pub fn find(id: &str) -> Option<&'static Item> {
    // Catalog is cheap to rebuild; find once.
    static CATALOG: std::sync::OnceLock<Vec<Item>> = std::sync::OnceLock::new();
    let cat = CATALOG.get_or_init(catalog);
    cat.iter().find(|i| i.id.eq_ignore_ascii_case(id))
}

/// Resolve a known item to concrete sources. `path_override` replaces the default location
/// when non-empty (the original's "profile path overridden in AutoBackup.ini").
pub fn resolve(id: &str, path_override: &str) -> Result<Vec<Source>> {
    let item = find(id).ok_or_else(|| anyhow!("unknown item id '{id}'"))?;
    if !path_override.is_empty() {
        let p = PathBuf::from(expand_env(path_override));
        let rel_base = p.parent().map(|x| x.to_path_buf()).unwrap_or_default();
        return Ok(vec![Source {
            label: format!("{} (override)", item.label),
            rel_base,
            path: p,
            recurse: true,
        }]);
    }
    match &item.kind {
        Kind::Folder(p) | Kind::FolderShallow(p) => {
            let recurse = matches!(item.kind, Kind::Folder(_));
            let path = PathBuf::from(expand_env(p));
            let rel_base = path.parent().map(|x| x.to_path_buf()).unwrap_or_default();
            Ok(vec![Source {
                label: item.label.to_string(),
                rel_base,
                path,
                recurse,
            }])
        }
        Kind::BrowserProfiles { root } => Ok(crate::items::browsers::profile_sources(item.label, root)),
        Kind::Special(s) => crate::items::special::resolve_special(item, *s),
    }
}

pub mod browsers;
pub mod credentials;
pub mod productkeys;
pub mod special;
pub mod sysinfo;
pub mod wifi;
