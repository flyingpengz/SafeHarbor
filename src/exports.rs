//! Saved passwords of Chrome and Edge, through the browsers' own "Export passwords".
//!
//! These browsers only hand their passwords to the person using them, after Windows asks for a PIN
//! or password. SafeHarbor doesn't work around that: before the backup it opens the browser, the
//! person exports, and the file they saved is picked up here. After the backup has it, the loose
//! file is deleted. A restore goes the other way (see the "import" box in ui.rs).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Bigger than any real export: such a file isn't read.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Chrome imports at most this many passwords from one file.
pub const CHROME_IMPORT_LIMIT: usize = 3000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Browser {
    Chrome,
    Edge,
}

impl Browser {
    pub fn name(self) -> &'static str {
        match self {
            Browser::Chrome => "Google Chrome",
            Browser::Edge => "Microsoft Edge",
        }
    }

    /// The name its files start with in a backup.
    fn label(self) -> &'static str {
        match self {
            Browser::Chrome => "Chrome",
            Browser::Edge => "Edge",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Browser::Chrome => "chrome",
            Browser::Edge => "msedge",
        }
    }

    /// Its password page. Browsers ignore such an address when another program opens it, so the
    /// person pastes it.
    pub fn page(self) -> &'static str {
        match self {
            Browser::Chrome => "chrome://password-manager/settings",
            Browser::Edge => "edge://wallet/passwords",
        }
    }

    /// The page to import on.
    pub fn import_page(self) -> &'static str {
        match self {
            Browser::Chrome => self.page(),
            Browser::Edge => "edge://settings/profiles/importBrowsingData",
        }
    }

    pub fn export_steps(self) -> &'static str {
        match self {
            Browser::Chrome => "Next to \"Export passwords\", click Download file.",
            Browser::Edge => "Open the \u{22EF} menu next to the password list and choose Export passwords.",
        }
    }
}

/// A browser profile that may have saved passwords.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Profile {
    pub browser: Browser,
    /// Its folder: "Default", "Profile 1".
    pub dir: String,
    /// The name the browser shows for it.
    pub name: String,
}

impl Profile {
    /// Its file in the backup (the same name as SafeHarbor's own export uses).
    pub fn file_name(&self) -> String {
        format!("{}_{}.csv", self.browser.label(), self.dir).replace(' ', "_")
    }
}

/// An export that was picked up. Its text is kept in memory only, until the backup is written.
#[derive(Clone)]
pub struct Export {
    /// Where the person saved it.
    pub original: PathBuf,
    pub file_name: String,
    pub count: usize,
    text: Arc<Vec<u8>>,
}

/// Never shows the passwords.
impl std::fmt::Debug for Export {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Export").field("original", &self.original).field("file_name", &self.file_name).field("count", &self.count).finish_non_exhaustive()
    }
}

/// The Chrome and Edge profiles of the signed-in user.
pub fn profiles() -> Vec<Profile> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return Vec::new() };
    let mut out = profiles_in(Browser::Chrome, &local.join("Google").join("Chrome").join("User Data"));
    out.extend(profiles_in(Browser::Edge, &local.join("Microsoft").join("Edge").join("User Data")));
    out
}

fn profiles_in(browser: Browser, root: &Path) -> Vec<Profile> {
    let state: serde_json::Value = std::fs::read_to_string(root.join("Local State")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut dirs: Vec<String> = std::fs::read_dir(root)
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    // "Login Data For Account" holds the passwords kept in a signed-in Google or Microsoft account.
    dirs.retain(|d| (d == "Default" || d.starts_with("Profile ")) && ["Login Data", "Login Data For Account"].iter().any(|f| root.join(d).join(f).is_file()));
    dirs.sort_by_key(|d| (d.len(), d.clone()));
    dirs.into_iter()
        .map(|dir| {
            let name = state["profile"]["info_cache"][&dir]["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(&dir).to_string();
            Profile { browser, dir, name }
        })
        .collect()
}

/// Where people save an export.
pub fn usual_folders() -> Vec<PathBuf> {
    let Some(profile) = std::env::var_os("USERPROFILE").map(|p| p.to_string_lossy().to_string()) else { return Vec::new() };
    ["Downloads", "Desktop", "Documents"]
        .iter()
        .map(|name| crate::system::known_folder(&profile, name).map(PathBuf::from).unwrap_or_else(|| Path::new(&profile).join(name)))
        .collect()
}

/// Read a file the person exported for `profile`, if that's what it is.
pub fn read(path: &Path, profile: &Profile) -> Result<Export, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err("This file is too big to be a password export.".into());
    }
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let count = count(&text).ok_or("This isn't a password file exported by the browser.")?;
    Ok(Export { original: path.to_path_buf(), file_name: profile.file_name(), count, text: Arc::new(text) })
}

/// The export saved in one of `folders` since `since`, if there's one. The newest wins.
pub fn find(folders: &[PathBuf], since: SystemTime, profile: &Profile) -> Option<Export> {
    let mut found: Vec<(SystemTime, PathBuf)> = folders
        .iter()
        .filter_map(|f| std::fs::read_dir(f).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("csv")))
        .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, e.path())))
        // Left alone for a second, so it isn't read half-written.
        .filter(|(at, _)| *at >= since && at.elapsed().is_ok_and(|t| t >= Duration::from_secs(1)))
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.iter().find_map(|(_, path)| read(path, profile).ok())
}

impl Export {
    pub fn same_as(&self, other: &Export) -> bool {
        self.text == other.text
    }

    /// OneDrive uploads what's saved there, and keeps deleted files in its own recycle bin.
    pub fn in_onedrive(&self) -> bool {
        self.original.components().any(|c| c.as_os_str().to_string_lossy().to_lowercase().starts_with("onedrive"))
    }

    /// Put it with the other gathered passwords. It has everything the browser has, so it replaces
    /// what SafeHarbor could read by itself.
    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let file = dir.join(&self.file_name);
        std::fs::write(&file, &*self.text)?;
        let _ = std::fs::remove_file(file.with_extension("NOT-EXPORTED.txt"));
        // "Nothing was exported", written when SafeHarbor found nothing by itself.
        let _ = std::fs::remove_file(dir.join("README.txt"));
        Ok(())
    }

    /// Backing up again into the same folder: remove an earlier backup's note that these passwords
    /// couldn't be exported, now that they're there.
    pub fn remove_old_notes(&self, backup_dir: &Path) {
        let file = backup_dir.join(&self.file_name);
        if std::fs::read(&file).ok().as_ref() == Some(&*self.text) {
            let _ = std::fs::remove_file(file.with_extension("NOT-EXPORTED.txt"));
            let _ = std::fs::remove_file(backup_dir.join("README.txt"));
        }
    }

    /// Delete the loose file, if `backup_dir` really has the same passwords. `Ok(false)`: it was
    /// already gone. A file that changed since it was picked up is kept.
    pub fn delete_original(&self, backup_dir: &Path) -> Result<bool, String> {
        if std::fs::read(backup_dir.join(&self.file_name)).ok().as_ref() != Some(&*self.text) {
            return Err("it isn't in the backup".into());
        }
        match std::fs::read(&self.original) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
            Ok(now) if now != *self.text => Err("it was changed since".into()),
            Ok(_) => std::fs::remove_file(&self.original).map(|_| true).map_err(|e| e.to_string()),
        }
    }
}

/// The lines of a CSV file, with their line ends. A quoted field can have line breaks in it.
fn records(text: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, b) in text.iter().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b'\n' if !quoted => {
                out.push(&text[start..=i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out.retain(|r| !r.iter().all(u8::is_ascii_whitespace));
    out
}

/// How many passwords are in an exported file; `None` when it's some other file.
fn count(text: &[u8]) -> Option<usize> {
    let rows = records(text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text));
    let header = std::str::from_utf8(rows.first()?).ok()?.to_lowercase();
    let columns: Vec<&str> = header.split(',').map(|c| c.trim().trim_matches('"')).collect();
    ["url", "username", "password"].iter().all(|c| columns.contains(c)).then_some(rows.len() - 1)
}

/// Restore: cut Chrome files with more passwords than it imports at once into parts. Returns a
/// line for the log for each one.
pub fn split_for_import(dir: &Path, limit: usize) -> Vec<Result<String, String>> {
    let mut out = Vec::new();
    for file in std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default() {
        let name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
        if !name.starts_with("Chrome_") || !name.to_lowercase().ends_with(".csv") {
            continue;
        }
        let Ok(text) = std::fs::read(&file) else { continue };
        let rows = records(&text);
        if count(&text).is_none_or(|n| n <= limit) {
            continue;
        }
        let stem = &name[..name.len() - 4];
        let parts: Vec<PathBuf> = (1..=(rows.len() - 1).div_ceil(limit)).map(|n| dir.join(format!("{stem}_part{n}.csv"))).collect();
        let written = rows[1..].chunks(limit).zip(&parts).try_for_each(|(chunk, part)| std::fs::write(part, [rows[0], &chunk.concat()].concat()));
        out.push(match written.and_then(|_| std::fs::remove_file(&file)) {
            Ok(()) => Ok(format!("\"{name}\" was split into {} files, because Chrome imports at most {limit} passwords at a time", parts.len())),
            Err(e) => {
                // Keep the whole file rather than some of its parts.
                if file.is_file() {
                    for p in &parts {
                        let _ = std::fs::remove_file(p);
                    }
                }
                Err(format!("Couldn't split \"{name}\" ({e}). Chrome imports at most {limit} passwords from one file"))
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HEADER: &str = "name,url,username,password,note\n";

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sh_exports_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn chrome(dir: &str) -> Profile {
        Profile { browser: Browser::Chrome, dir: dir.into(), name: "Sam".into() }
    }

    #[test]
    fn only_password_files_are_accepted() {
        assert_eq!(count(HEADER.as_bytes()), Some(0));
        assert_eq!(count(b"\xEF\xBB\xBFurl,username,password\r\nhttps://a.example,me,x\r\n\r\n"), Some(1));
        // A quote, a comma and a line break inside fields; no line end after the last row.
        assert_eq!(count(format!("{HEADER}a,https://a.example,me,\"p\"\",w\",\"two\nlines\"\nb,https://b.example,me,x,").as_bytes()), Some(2));
        for other in ["", "date,amount\n1,2\n", "url,username\na,b\n", "\u{0}\u{1}"] {
            assert_eq!(count(other.as_bytes()), None, "{other:?}");
        }
    }

    #[test]
    fn profiles_are_listed_with_their_names() {
        let root = folder("profiles");
        for (dir, file) in [("Default", "Login Data"), ("Profile 10", "Login Data"), ("Profile 2", "Login Data For Account"), ("Profile 3", "History"), ("System Profile", "Login Data")] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join(file), "").unwrap();
        }
        fs::write(root.join("Local State"), r#"{"profile":{"info_cache":{"Default":{"name":"Sam"},"Profile 2":{"name":" "}}}}"#).unwrap();
        let found: Vec<(String, String, String)> = profiles_in(Browser::Edge, &root).into_iter().map(|p| (p.file_name(), p.dir, p.name)).collect();
        let row = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        assert_eq!(found, [row("Edge_Default.csv", "Default", "Sam"), row("Edge_Profile_2.csv", "Profile 2", "Profile 2"), row("Edge_Profile_10.csv", "Profile 10", "Profile 10")]);
        assert!(profiles_in(Browser::Edge, &root.join("missing")).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_new_export_is_picked_up() {
        let dir = folder("find");
        let ago = |s| SystemTime::now() - Duration::from_secs(s);
        let write = |name: &str, text: &str, at: SystemTime| {
            fs::write(dir.join(name), text).unwrap();
            fs::File::options().write(true).open(dir.join(name)).unwrap().set_modified(at).unwrap();
        };
        let look = |since| find(&[dir.join("missing"), dir.clone()], since, &chrome("Default"));
        write("old.csv", &format!("{HEADER}a,b,c,d,\n"), ago(100));
        write("bank.csv", "date,amount\n1,2\n", ago(5));
        write("notes.txt", HEADER, ago(5));
        assert!(look(ago(50)).is_none());
        // Just written: maybe not finished.
        write("Chrome Passwords.csv", &format!("{HEADER}a,b,c,d,\n"), SystemTime::now());
        assert!(look(ago(50)).is_none());
        write("Chrome Passwords.csv", &format!("{HEADER}a,b,c,d,\ne,f,g,h,\n"), ago(5));
        let export = look(ago(50)).unwrap();
        assert_eq!((export.count, export.original.clone()), (2, dir.join("Chrome Passwords.csv")));
        assert!(!format!("{export:?}").contains("a,b"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_loose_file_goes_only_once_it_is_backed_up() {
        let dir = folder("delete");
        let (loose, backup) = (dir.join("loose.csv"), dir.join("backup"));
        fs::create_dir_all(&backup).unwrap();
        fs::write(&loose, format!("{HEADER}a,b,c,d,\n")).unwrap();
        let export = read(&loose, &chrome("Profile 1")).unwrap();
        assert!(export.delete_original(&backup).is_err());
        fs::write(backup.join("Chrome_Profile_1.csv"), "cut off").unwrap();
        assert!(export.delete_original(&backup).is_err());
        assert!(loose.is_file());

        fs::write(backup.join("Chrome_Profile_1.NOT-EXPORTED.txt"), "3").unwrap();
        export.save_in(&backup).unwrap();
        assert_eq!(fs::read_dir(&backup).unwrap().count(), 1);
        fs::write(&loose, "something else").unwrap();
        assert!(export.delete_original(&backup).is_err());
        fs::write(&loose, format!("{HEADER}a,b,c,d,\n")).unwrap();
        assert_eq!(export.delete_original(&backup), Ok(true));
        assert!(!loose.exists());
        assert_eq!(export.delete_original(&backup), Ok(false));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn big_chrome_files_are_split() {
        let dir = folder("split");
        let rows: Vec<String> = (0..5).map(|i| format!("n{i},u,me,\"p\n{i}\",\n")).collect();
        let all = format!("{HEADER}{}", rows.concat());
        fs::write(dir.join("Chrome_Default.csv"), &all).unwrap();
        fs::write(dir.join("Edge_Default.csv"), &all).unwrap();
        let log = split_for_import(&dir, 2);
        assert!(log.len() == 1 && log[0].is_ok(), "{log:?}");
        let part = |n: usize| fs::read_to_string(dir.join(format!("Chrome_Default_part{n}.csv"))).unwrap();
        assert_eq!(part(1), format!("{HEADER}{}", rows[..2].concat()));
        assert_eq!(part(3), format!("{HEADER}{}", rows[4]));
        assert!(!dir.join("Chrome_Default.csv").exists());
        assert_eq!(fs::read_to_string(dir.join("Edge_Default.csv")).unwrap(), all);
        assert!(split_for_import(&dir, 2).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
