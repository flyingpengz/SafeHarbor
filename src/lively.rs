//! Lively Wallpaper (github.com/rocksdanister/lively): what a plain folder copy would miss.
//!
//! Its data folder has the settings, the wallpaper library and which wallpaper is on which screen.
//! Three things need care for it to work again on another PC:
//!   - a video or web page added from anywhere on the PC is only *linked* from the library, and the
//!     library itself can be moved to another folder: those files are copied into the library;
//!   - its files hold full paths (with the old user name) and the old screens' ids: they are
//!     changed to the new ones once everything is copied;
//!   - the Microsoft Store version keeps its data in its own private folder.

use crate::engine::Source;
use crate::system;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const ITEM: &str = "LivelyWallpaper";
/// The Store version's package (its name and publisher id never change).
const PACKAGE: &str = "12030rocksdanister.LivelyWallpaper_97hta09mmv6hy";
/// The data folder below a profile. The Store version sees its private folder under this name too.
const DATA: &str = "AppData\\Local\\Lively Wallpaper";
pub const TEMPLATES: &[&str] = &[
    "{P}AppData\\Local\\Lively Wallpaper",
    "{P}AppData\\Local\\Packages\\12030rocksdanister.LivelyWallpaper_97hta09mmv6hy\\LocalCache\\Local\\Lively Wallpaper",
];
/// Caches, logs and downloads Lively makes again by itself (some are locked while it runs).
const LEFT_OUT: &[&str] = &["Cef", "WebView2", "logs", "UI", "temp", "Screenshots", "ML"];
/// The only folders Lively keeps in its library (a moved library can share its folder with other files).
const LIBRARY_PARTS: &[&str] = &["wallpapers", "SaveData"];

/// What to copy besides the data folder itself, and what to leave out of it.
#[derive(Default)]
pub struct Plan {
    /// (from, where it goes below the copied data folder)
    pub copies: Vec<(Source, PathBuf)>,
    pub leave_out: Vec<PathBuf>,
    /// The library, when it isn't in the data folder.
    pub library: Option<PathBuf>,
}

/// Where a path Lively saved is now: on a drive from another PC, its "C:" is that drive.
fn locate(saved: &str, source_drive: &str, system_drive: &str) -> PathBuf {
    if !source_drive.eq_ignore_ascii_case(system_drive) || system::is_winpe() {
        if let Some(rest) = saved.get(..3).filter(|d| d.eq_ignore_ascii_case("C:\\")).and(saved.get(3..)) {
            return Path::new(source_drive).join(rest);
        }
    }
    PathBuf::from(saved)
}

fn read_json(path: &Path) -> Option<Value> {
    parse(&fs::read(path).ok()?)
}

fn parse(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).ok()
}

/// The library folder in the settings, when it isn't the usual one inside the data folder.
fn moved_library(settings: &Value) -> Option<&str> {
    let dir = settings.get("WallpaperDir")?.as_str()?.trim_end_matches('\\');
    let usual = dir.to_lowercase().ends_with("\\local\\lively wallpaper\\library");
    (!dir.is_empty() && !usual).then_some(dir)
}

/// The library's wallpapers: folders with a LivelyInfo.json, relative to the library.
fn wallpapers(library: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for part in [PathBuf::from("wallpapers"), Path::new("SaveData").join("wptmp")] {
        if let Ok(rd) = fs::read_dir(library.join(&part)) {
            out.extend(rd.flatten().filter(|e| e.path().join("LivelyInfo.json").is_file()).map(|e| part.join(e.file_name())));
        }
    }
    out
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The kinds of wallpaper, from Lively's WallpaperType.
enum Shape {
    /// Video, GIF or picture.
    File,
    /// Web page or game: the file and everything next to it.
    Folder,
    /// A web address, or something unknown.
    Other,
}

fn shape(info: &Value) -> Shape {
    match info.get("Type").and_then(Value::as_u64) {
        Some(7 | 8 | 11) => Shape::File,
        // Lively leaves nothing out when it saves, but its default is a web page.
        Some(0 | 1 | 2 | 4 | 5 | 6 | 9) | None => Shape::Folder,
        _ => Shape::Other,
    }
}

/// The full path of a wallpaper that's only linked from the library.
fn linked_file(info: &Value) -> Option<&str> {
    let linked = info.get("IsAbsolutePath").and_then(Value::as_bool).unwrap_or(false);
    let path = info.get("FileName")?.as_str()?;
    (linked && !path.is_empty() && !matches!(shape(info), Shape::Other)).then_some(path)
}

/// A folder that holds much more than one wallpaper: a whole drive, a profile, Downloads, Windows...
fn shared_folder(dir: &str) -> bool {
    let lower = dir.trim_end_matches('\\').to_lowercase();
    let parts: Vec<&str> = lower.split('\\').collect();
    let personal = ["desktop", "documents", "downloads", "pictures", "videos", "music", "onedrive"];
    parts.len() < 2
        || personal.contains(&parts[parts.len() - 1])
        || parts[parts.len() - 2] == "users"
        || parts.iter().any(|p| matches!(*p, "windows" | "program files" | "program files (x86)" | "windowsapps"))
}

/// Look through a data folder before copying it.
pub fn plan(data: &Path, source_drive: &str, system_drive: &str) -> Plan {
    let mut plan = Plan { leave_out: LEFT_OUT.iter().map(|d| data.join(d)).collect(), ..Default::default() };
    let usual = data.join("Library");
    let mut library = usual.clone();
    if let Some(dir) = read_json(&data.join("Settings.json")).as_ref().and_then(moved_library) {
        let moved = locate(dir, source_drive, system_drive);
        if LIBRARY_PARTS.iter().any(|p| moved.join(p).is_dir()) {
            // The moved library takes the usual one's place: what's still in that one isn't used.
            plan.leave_out.push(usual);
            for part in LIBRARY_PARTS.iter().filter(|p| moved.join(p).is_dir()) {
                plan.copies.push((folder(moved.join(part)), Path::new("Library").join(part)));
            }
            plan.library = Some(moved.clone());
            library = moved;
        } else {
            // Not there (an unplugged drive?): the copy reports it.
            plan.copies.push((folder(moved.join("wallpapers")), Path::new("Library").join("wallpapers")));
        }
    }
    for wallpaper in wallpapers(&library) {
        let Some(info) = read_json(&library.join(&wallpaper).join("LivelyInfo.json")) else { continue };
        let Some(saved) = linked_file(&info) else { continue };
        let target = Path::new("Library").join(&wallpaper);
        let file = locate(saved, source_drive, system_drive);
        let parent = &saved[..saved.len() - file_name(saved).len()];
        match shape(&info) {
            Shape::Folder if !shared_folder(parent) => {
                if let Some(dir) = file.parent() {
                    plan.copies.push((folder(dir.to_path_buf()), target));
                }
            }
            // An installed program can't be carried over as files.
            Shape::Folder if info.get("Type").and_then(Value::as_u64) == Some(0) => {}
            _ => plan.copies.push((Source::File(file), target.join(file_name(saved)))),
        }
    }
    plan
}

fn folder(path: PathBuf) -> Source {
    Source::Dir { path, patterns: None, junk: crate::items::Junk::None, flat: false }
}

fn store_data(profile: &Path) -> PathBuf {
    profile.join("AppData").join("Local").join("Packages").join(PACKAGE)
}

fn has_store_version(profile: &Path) -> bool {
    store_data(profile).is_dir()
}

fn has_installer_version(profile: &Path, drive: &str) -> bool {
    let drive = Path::new(drive);
    [drive.join("Program Files"), drive.join("Program Files (x86)"), profile.join("AppData").join("Local").join("Programs")]
        .iter()
        .any(|d| d.join("Lively Wallpaper").join("Lively.exe").is_file())
}

/// The data folder of the version this profile uses, for data that came from `template`.
/// Without Lively installed it's the installer version's folder: the Store version picks up what
/// it finds there too, so it works whichever one gets installed later.
pub fn target_template(template: &str, profile: &str, drive: &str) -> &'static str {
    let profile = Path::new(profile);
    let from_store = template == TEMPLATES[1];
    let store = has_store_version(profile) && (from_store || !has_installer_version(profile, drive));
    TEMPLATES[store as usize]
}

/// A data folder being restored or transferred, to be adjusted once it's copied.
#[derive(Clone, Debug)]
pub struct Moved {
    /// The data folder it's copied from.
    pub from: PathBuf,
    /// The library it's copied from, when that isn't inside `from`.
    pub from_library: Option<PathBuf>,
    pub to: PathBuf,
    pub old_user: String,
    /// The new profile, as the Windows it's for sees it.
    pub profile: String,
    /// Lively is installed for this profile.
    pub installed: bool,
    /// It's for the person signed in now: Lively may be running, and the screens are this PC's.
    pub signed_in: bool,
}

/// The files that may need changes, as they were in the source (by where they're copied to).
pub type Originals = HashMap<PathBuf, Vec<u8>>;

impl Moved {
    pub fn new(from: &Path, to: &Path, old_user: &str, profile: &str, drive: &str, signed_in: bool) -> Self {
        let installed = has_store_version(Path::new(profile)) || has_installer_version(Path::new(profile), drive);
        // A rescue disk gives the installed Windows another letter; once it starts, it's C: again.
        let profile = match profile.strip_prefix(drive) {
            Some(rest) if system::is_winpe() => format!("C:\\{rest}"),
            _ => profile.to_string(),
        };
        Moved { from: from.into(), from_library: None, to: to.into(), old_user: old_user.into(), profile, installed, signed_in }
    }

    /// Read before copying: "Remove source files" may delete them.
    pub fn originals(&self) -> Originals {
        let mut out = Originals::new();
        for name in ["Settings.json", "WallpaperLayout.json", "ScreenSaverLayout.json", "AppRules.json"] {
            if let Ok(bytes) = fs::read(self.from.join(name)) {
                out.insert(self.to.join(name), bytes);
            }
        }
        let library = self.from_library.clone().unwrap_or_else(|| self.from.join("Library"));
        for wallpaper in wallpapers(&library) {
            if let Ok(bytes) = fs::read(library.join(&wallpaper).join("LivelyInfo.json")) {
                out.insert(self.to.join("Library").join(&wallpaper).join("LivelyInfo.json"), bytes);
            }
        }
        out
    }

    /// Point the copied files at their new place. `screens` are this PC's monitor ids, main one first.
    /// A file that wasn't copied (skipped, or kept because it was newer) is left as it is.
    /// Returns the number of wallpapers.
    pub fn adjust(&self, originals: &Originals, screens: &[String]) -> Result<usize, String> {
        let moves = self.moves(originals);
        let mut count = 0;
        let mut failed = None;
        for (path, original) in originals {
            let info = path.ends_with("LivelyInfo.json");
            count += (info && path.is_file()) as usize;
            if !fs::read(path).is_ok_and(|now| now == *original) {
                continue;
            }
            let Ok(text) = std::str::from_utf8(original) else { continue };
            let new = if info {
                unlink(text, path.parent().unwrap_or(path)).unwrap_or_else(|| repoint(text, &moves))
            } else {
                let text = repoint(text, &moves);
                let layout = path.file_name().is_some_and(|n| n == "WallpaperLayout.json" || n == "ScreenSaverLayout.json");
                if layout { use_screens(&text, screens).unwrap_or(text) } else { text }
            };
            if new.as_bytes() != original.as_slice() {
                if let Err(e) = fs::write(path, new) {
                    failed = Some(format!("could not update \"{}\" ({})", path.display(), e));
                }
            }
        }
        failed.map_or(Ok(count), Err)
    }

    /// Old folder => new folder, the most precise first.
    fn moves(&self, originals: &Originals) -> Vec<(String, String)> {
        let data = format!("{}\\{}", self.profile.trim_end_matches('\\'), DATA);
        let settings = originals.get(&self.to.join("Settings.json")).and_then(|b| parse(b));
        let mut moves = Vec::new();
        let mut old_profile = format!("C:\\Users\\{}", self.old_user);
        if let Some(settings) = &settings {
            if let Some(dir) = moved_library(settings) {
                moves.push((dir.to_string(), format!("{data}\\Library")));
            } else if let Some(dir) = settings.get("WallpaperDir").and_then(Value::as_str) {
                // The usual library: what comes before it is the old profile.
                let dir = dir.trim_end_matches('\\');
                let tail = format!("\\{DATA}\\Library");
                if let Some(at) = dir.len().checked_sub(tail.len()).filter(|at| dir.get(*at..).is_some_and(|t| t.eq_ignore_ascii_case(&tail))) {
                    old_profile = dir[..at].to_string();
                }
            }
        }
        moves.push((format!("{old_profile}\\AppData\\Local\\Packages\\{PACKAGE}\\LocalCache\\Local\\Lively Wallpaper"), data));
        moves.push((old_profile, self.profile.trim_end_matches('\\').to_string()));
        moves
    }
}

/// Change the start of every path in a JSON text, leaving the rest of the text as it is.
fn repoint(text: &str, moves: &[(String, String)]) -> String {
    let escape = |s: &str| s.replace('\\', "\\\\");
    let moves: Vec<(String, String)> = moves.iter().map(|(a, b)| (escape(a), escape(b))).collect();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(quote) = rest.find('"') {
        out.push_str(&rest[..=quote]);
        rest = &rest[quote + 1..];
        let hit = moves.iter().find(|(old, _)| {
            rest.get(..old.len()).is_some_and(|s| s.to_lowercase() == old.to_lowercase()) && rest[old.len()..].starts_with(['\\', '"'])
        });
        if let Some((old, new)) = hit {
            out.push_str(new);
            rest = &rest[old.len()..];
        }
    }
    out.push_str(rest);
    out
}

/// A linked wallpaper whose file was copied into its library folder becomes a normal one (the same
/// change Lively makes when it saves a linked wallpaper into the library).
fn unlink(text: &str, dir: &Path) -> Option<String> {
    let mut info = parse(text.as_bytes())?;
    let name = file_name(linked_file(&info)?).to_string();
    if !dir.join(&name).is_file() {
        return None;
    }
    info["FileName"] = name.into();
    info["IsAbsolutePath"] = false.into();
    for key in ["Thumbnail", "Preview"] {
        let name = info.get(key).and_then(Value::as_str).map(|p| file_name(p).to_string()).filter(|n| !n.is_empty() && dir.join(n).is_file());
        info[key] = name.map_or(Value::Null, Value::from);
    }
    serde_json::to_string_pretty(&info).ok()
}

/// Lively only shows a wallpaper on the screen it was set for. On a PC with other screens, give the
/// old screens' wallpapers to the new ones, main screen first.
fn use_screens(text: &str, screens: &[String]) -> Option<String> {
    let mut layout = parse(text.as_bytes())?;
    let id = |e: &Value| e.pointer("/LivelyScreen/DeviceId").and_then(Value::as_str).unwrap_or("").to_string();
    let entries = layout.as_array_mut()?;
    let mut free: Vec<&String> = screens.iter().filter(|s| !entries.iter().any(|e| id(e) == **s)).collect();
    let mut old: Vec<usize> = (0..entries.len()).filter(|i| !screens.contains(&id(&entries[*i]))).collect();
    old.sort_by_key(|i| !entries[*i].pointer("/LivelyScreen/IsPrimary").and_then(Value::as_bool).unwrap_or(false));
    if free.is_empty() || old.is_empty() {
        return None;
    }
    for (i, screen) in old.into_iter().zip(free.drain(..)) {
        if let Some(d) = entries[i].pointer_mut("/LivelyScreen/DeviceId") {
            *d = screen.clone().into();
        }
    }
    serde_json::to_string_pretty(&layout).ok()
}

/// Close Lively if it's running: it keeps its settings in memory and would save the old ones over
/// the restored ones. Its own watchdog then clears its wallpapers off the desktop.
/// Returns what starts it again.
pub fn close() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let out = system::run_powershell(
        "$s=(Get-Process -Id $PID).SessionId; $p=Get-Process Lively -ErrorAction SilentlyContinue | Where-Object SessionId -eq $s | Select-Object -First 1; \
         if($p){$f=$p.Path; Stop-Process -Id $p.Id -Force; $p.WaitForExit(10000) | Out-Null; Start-Sleep 1; $f}",
    )
    .ok()?;
    let exe = out.trim();
    if exe.is_empty() {
        None
    } else if exe.to_lowercase().contains("\\windowsapps\\") {
        Some(format!("shell:AppsFolder\\{PACKAGE}!App"))
    } else {
        Some(exe.to_string())
    }
}

/// Start Lively again. Through Explorer, so it doesn't inherit SafeHarbor's administrator rights.
pub fn open(what: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(what).spawn();
}

/// The ids of this PC's screens as Lively names them, the main one first.
pub fn screens() -> Vec<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE};
        // EDD_GET_DEVICE_INTERFACE_NAME
        const INTERFACE_NAME: u32 = 1;
        let get = |adapter: *const u16, n: u32| {
            let mut d: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            d.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            (unsafe { EnumDisplayDevicesW(adapter, n, &mut d, INTERFACE_NAME) } != 0).then_some(d)
        };
        let mut found: Vec<(bool, String)> = Vec::new();
        for adapter in (0..).map_while(|n| get(std::ptr::null(), n)).filter(|a| a.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0) {
            let screen = (0..).map_while(|n| get(adapter.DeviceName.as_ptr(), n)).find(|s| s.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0);
            if let Some(s) = screen {
                let len = s.DeviceID.iter().position(|c| *c == 0).unwrap_or(s.DeviceID.len());
                let id = String::from_utf16_lossy(&s.DeviceID[..len]);
                if !id.is_empty() {
                    found.push((adapter.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE == 0, id));
                }
            }
        }
        found.sort_by_key(|(secondary, _)| *secondary);
        found.into_iter().map(|(_, id)| id).collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sh_lively_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, value: &Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
    }

    #[test]
    fn paths_move_to_the_new_profile() {
        let moves = vec![("D:\\Walls".to_string(), "C:\\Users\\Bob\\L\\Library".to_string()), ("C:\\Users\\Sam".to_string(), "C:\\Users\\Bob".to_string())];
        let text = r#"{"a":"d:\\walls\\wallpapers\\x","b":"C:\\Users\\Sam","c":"C:\\Users\\Samuel\\x","d":"see C:\\Users\\Sam\\x","n":1.50}"#;
        let new = r#"{"a":"C:\\Users\\Bob\\L\\Library\\wallpapers\\x","b":"C:\\Users\\Bob","c":"C:\\Users\\Samuel\\x","d":"see C:\\Users\\Sam\\x","n":1.50}"#;
        assert_eq!(repoint(text, &moves), new);
    }

    #[test]
    fn wallpapers_go_to_the_new_screens() {
        let entry = |id: &str, main: bool, path: &str| json!({"LivelyScreen": {"DeviceId": id, "IsPrimary": main}, "LivelyInfoPath": path});
        let text = json!([entry("old2", false, "b"), entry("old1", true, "a")]).to_string();
        let ids = |t: Option<String>| -> Vec<String> { parse(t.unwrap().as_bytes()).unwrap().as_array().unwrap().iter().map(|e| e["LivelyScreen"]["DeviceId"].as_str().unwrap().to_string()).collect() };
        assert_eq!(ids(use_screens(&text, &["new1".into(), "new2".into()])), ["new2", "new1"]);
        // One new screen gets the old main screen's wallpaper; the other waits for a second screen.
        assert_eq!(ids(use_screens(&text, &["new1".into()])), ["old2", "new1"]);
        // The same screens: nothing changes.
        assert_eq!(use_screens(&text, &["old1".into(), "old2".into()]), None);
        assert_eq!(use_screens(&text, &[]), None);
    }

    #[test]
    fn shared_folders_are_not_copied_whole() {
        for dir in ["D:\\", "C:\\Users\\Sam\\", "C:\\Users\\Sam\\Downloads\\", "C:\\Program Files\\Game\\"] {
            assert!(shared_folder(dir), "{dir}");
        }
        assert!(!shared_folder("C:\\Users\\Sam\\Downloads\\clock\\"));
        assert!(!shared_folder("D:\\clock\\"));
    }

    #[test]
    fn a_drive_from_another_pc_is_searched_on_its_new_letter() {
        assert_eq!(locate("C:\\Users\\Sam\\a.mp4", "C:\\", "C:\\"), PathBuf::from("C:\\Users\\Sam\\a.mp4"));
        assert_eq!(locate("C:\\Users\\Sam\\a.mp4", "E:\\", "C:\\"), Path::new("E:\\").join("Users\\Sam\\a.mp4"));
    }

    /// A moved library and a linked video end up inside the usual library, and work from there.
    #[test]
    fn a_moved_library_and_linked_video_come_along() {
        let base = temp("moved");
        let (data, moved, video, to) = (base.join("data"), base.join("walls"), base.join("clip.mp4"), base.join("new"));
        fs::write(&video, b"video").unwrap();
        write(&data.join("Settings.json"), &json!({"WallpaperDir": moved.to_str()}));
        let info = Path::new("SaveData").join("wptmp").join("abc");
        write(&moved.join(&info).join("LivelyInfo.json"), &json!({"Type": 7, "IsAbsolutePath": true, "FileName": video.to_str(), "Thumbnail": "C:\\gone\\t.jpg"}));
        fs::write(moved.join(&info).join("t.jpg"), b"jpg").unwrap();
        write(&data.join("WallpaperLayout.json"), &json!([{"LivelyScreen": {"DeviceId": "s"}, "LivelyInfoPath": moved.join("wallpapers").to_str()}]));

        let plan = plan(&data, "C:\\", "C:\\");
        assert!(plan.leave_out.contains(&data.join("Library")) && plan.leave_out.contains(&data.join("WebView2")));
        assert_eq!(plan.copies.len(), 2);
        assert!(matches!(&plan.copies[1], (Source::File(f), t) if *f == video && t.ends_with("clip.mp4")));

        // What the copy does.
        let new_info = to.join("Library").join(&info);
        fs::create_dir_all(&new_info).unwrap();
        for f in ["Settings.json", "WallpaperLayout.json"] {
            fs::copy(data.join(f), to.join(f)).unwrap();
        }
        for f in ["LivelyInfo.json", "t.jpg"] {
            fs::copy(moved.join(&info).join(f), new_info.join(f)).unwrap();
        }
        fs::copy(&video, new_info.join("clip.mp4")).unwrap();

        let mut m = Moved::new(&data, &to, "Sam", "C:\\Users\\Bob", "C:\\", false);
        m.from_library = plan.library;
        let originals = m.originals();
        assert_eq!(m.adjust(&originals, &[]), Ok(1));
        let info = read_json(&new_info.join("LivelyInfo.json")).unwrap();
        assert_eq!((&info["FileName"], &info["IsAbsolutePath"], &info["Thumbnail"]), (&json!("clip.mp4"), &json!(false), &json!("t.jpg")));
        assert_eq!(read_json(&to.join("Settings.json")).unwrap()["WallpaperDir"], "C:\\Users\\Bob\\AppData\\Local\\Lively Wallpaper\\Library");

        // A file that was kept instead of copied isn't touched.
        write(&to.join("Settings.json"), &json!({"WallpaperDir": moved.to_str(), "Kept": true}));
        m.adjust(&originals, &[]).unwrap();
        assert_eq!(read_json(&to.join("Settings.json")).unwrap()["WallpaperDir"], json!(moved.to_str()));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn data_goes_to_the_version_that_is_installed() {
        let base = temp("versions");
        let (profile, drive) = (base.join("Users").join("Sam"), base.to_str().unwrap().to_string());
        let pick = |t: usize| target_template(TEMPLATES[t], profile.to_str().unwrap(), &drive);
        // Neither installed.
        assert_eq!((pick(0), pick(1)), (TEMPLATES[0], TEMPLATES[0]));
        fs::create_dir_all(store_data(&profile)).unwrap();
        assert_eq!((pick(0), pick(1)), (TEMPLATES[1], TEMPLATES[1]));
        let exe = base.join("Program Files").join("Lively Wallpaper");
        fs::create_dir_all(&exe).unwrap();
        fs::write(exe.join("Lively.exe"), b"").unwrap();
        assert_eq!((pick(0), pick(1)), (TEMPLATES[0], TEMPLATES[1]));
        let _ = fs::remove_dir_all(&base);
    }
}
