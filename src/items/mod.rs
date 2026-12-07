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
}

macro_rules! item {
    ($id:literal, $label:literal, $cat:ident, $kind:expr) => {
        Item {
            id: $id,
            label: $label,
            category: Category::$cat,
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
        item!("browser_passwords", "Saved browser passwords", Credentials, Kind::Special(Special::BrowserPasswords)),
        item!("wifi_keys", "Wi-Fi profiles & keys", Credentials, Kind::Special(Special::WifiKeys)),
        item!("product_keys", "Windows/Office product keys", Credentials, Kind::Special(Special::ProductKeys)),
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
pub mod wifi;
