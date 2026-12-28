//! Small helpers that talk to Windows: drives, user profiles, admin rights, free space, reports.

use crate::hive::Hive;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// The drive Windows runs from, like `C:\`.
pub fn system_drive() -> String {
    let d = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    format!("{}\\", d.trim_end_matches('\\'))
}

pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}

/// The signed-in user's profile folder name. It can differ from the account name (a renamed
/// account, or "Sam.OFFICE" on a domain), and profiles are listed by folder. Empty in Windows PE,
/// where nobody is signed in: the people on the drives there are never the one running SafeHarbor.
pub fn current_user() -> String {
    if is_winpe() {
        return String::new();
    }
    let account = std::env::var("USERNAME").unwrap_or_default();
    std::env::var("USERPROFILE").ok().and_then(|p| profile_folder_name(&p)).unwrap_or(account)
}

/// `C:\Users\Sam.OFFICE` -> `Sam.OFFICE` (None when it isn't in a Users folder).
fn profile_folder_name(profile: &str) -> Option<String> {
    let mut parts = profile.trim_end_matches('\\').rsplit('\\');
    let name = parts.next().filter(|n| !n.is_empty())?;
    parts.next().filter(|p| p.eq_ignore_ascii_case("Users"))?;
    Some(name.to_string())
}

/// A text value from the signed-in user's registry, as stored (`%VARS%` not expanded). Read
/// directly: `reg query` prints in the console's code page, which garbles accents in paths.
#[cfg(windows)]
fn user_reg_text(subkey: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (sk, v) = (wide(subkey), wide(value));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size: u32 = 0;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, sk.as_ptr(), v.as_ptr(), flags, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) != 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if RegGetValueW(HKEY_CURRENT_USER, sk.as_ptr(), v.as_ptr(), flags, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) != 0 {
            return None;
        }
        let text = String::from_utf16_lossy(&buf);
        Some(text.split('\0').next().unwrap_or("").trim().to_string()).filter(|t| !t.is_empty())
    }
}

#[cfg(not(windows))]
fn user_reg_text(_subkey: &str, _value: &str) -> Option<String> {
    None
}

/// Running from a rescue disk like Hiren's BootCD PE (Windows PE) instead of an installed Windows.
/// Windows PE lives in memory on its own drive (X:), so nothing written there survives a restart.
pub fn is_winpe() -> bool {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY_LOCAL_MACHINE, KEY_READ};
        static PE: OnceLock<bool> = OnceLock::new();
        *PE.get_or_init(|| {
            // Windows PE always has this key; an installed Windows doesn't.
            let key: Vec<u16> = r"SYSTEM\CurrentControlSet\Control\MiniNT".encode_utf16().chain(std::iter::once(0)).collect();
            let mut h = std::ptr::null_mut();
            let found = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, key.as_ptr(), 0, KEY_READ, &mut h) } == 0;
            if found {
                unsafe { RegCloseKey(h) };
            }
            found
        })
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Is there an installed Windows on this drive (its registry files are there)?
pub fn has_windows(drive_root: &str) -> bool {
    Path::new(drive_root).join("Windows").join("System32").join("config").join("SOFTWARE").is_file()
}

/// Drive roots that exist (A: .. Z:), plus any previous Windows kept in `Windows.old` after an
/// upgrade or reset (it has its own Users and Windows folders, like a drive from another PC).
pub fn drives() -> Vec<String> {
    let mut out = Vec::new();
    for c in b'A'..=b'Z' {
        let d = format!("{}:\\", c as char);
        // A rescue disk's own drive has nobody's files.
        if is_winpe() && d.eq_ignore_ascii_case(&system_drive()) {
            continue;
        }
        if !Path::new(&d).exists() {
            continue;
        }
        let old = format!("{d}Windows.old\\");
        out.push(d);
        if Path::new(&old).join("Users").is_dir() {
            out.push(old);
        }
    }
    out
}

/// Profile folder names in `<drive>\Users`, skipping the built-in ones.
pub fn list_profiles(drive_root: &str) -> Vec<String> {
    let users = Path::new(drive_root).join("Users");
    let skip = ["public", "default", "default user", "all users", "defaultapppool", "wdagutilityaccount"];
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&users) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            if skip.contains(&name.to_lowercase().as_str()) || name.starts_with('.') {
                continue;
            }
            out.push(name);
        }
    }
    out.sort_by_key(|a| a.to_lowercase());
    out
}

/// The signed-in user's desktop folder (wherever OneDrive or Windows has moved it).
pub fn my_desktop() -> PathBuf {
    let profile = std::env::var("USERPROFILE").unwrap_or_else(|_| profile_root(&system_drive(), &current_user()));
    known_folder(&profile, "Desktop").map(PathBuf::from).unwrap_or_else(|| Path::new(&profile).join("Desktop"))
}

pub fn profile_root(drive_root: &str, user: &str) -> String {
    Path::new(drive_root).join("Users").join(user).to_string_lossy().to_string()
}

pub fn is_admin() -> bool {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Start this program again with administrator rights (Windows asks the person first).
pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let script = format!("Start-Process -FilePath '{}' -Verb RunAs", exe.display().to_string().replace('\'', "''"));
    hidden(Command::new("powershell").args(["-NoProfile", "-Command", &script]))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Free bytes on the drive holding `path` (walks up to an existing folder).
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p: PathBuf = path.to_path_buf();
    // Windows wants a folder here: for a file already in the target it would answer nothing.
    while !p.is_dir() {
        p = p.parent()?.to_path_buf();
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free: u64 = 0;
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            return Some(free);
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        None
    }
}

/// Where a personal folder (Desktop, Documents, Pictures, Music, Videos, Downloads) really lives
/// for a profile, when it has been moved (for example by OneDrive). `None` = the usual place.
pub fn known_folder(profile: &str, name: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let key = format!("{}|{}", profile.trim_end_matches('\\').to_lowercase(), name.to_lowercase());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return hit.clone();
    }
    let found = find_known_folder(profile, name);
    cache.lock().unwrap().insert(key, found.clone());
    found
}

/// Where Windows keeps the places of a user's personal folders.
const SHELL_FOLDERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";

fn find_known_folder(profile: &str, name: &str) -> Option<String> {
    let profile_path = Path::new(profile);
    // 1. The signed-in user on this Windows: ask Windows where the folder is.
    let value_name = match name {
        "Desktop" => "Desktop",
        "Documents" => "Personal",
        "Pictures" => "My Pictures",
        "Music" => "My Music",
        "Videos" => "My Video",
        "Downloads" => "{374DE290-123F-4565-9164-39C4925E467B}",
        _ => return None,
    };
    if is_my_profile(profile) {
        if let Some(raw) = user_reg_text(SHELL_FOLDERS, value_name) {
            let path = expand_env(&raw, profile);
            if Path::new(&path).is_dir() {
                return if path.trim_end_matches('\\').eq_ignore_ascii_case(&profile_path.join(name).to_string_lossy()) {
                    None
                } else {
                    Some(path)
                };
            }
        }
    }
    let plain = profile_path.join(name);
    // 2. Any other profile (or a drive from another PC): what its own registry file says.
    if let Some(path) = Hive::open(&profile_path.join("NTUSER.DAT")).and_then(|mut h| h.text(SHELL_FOLDERS, value_name)).and_then(|raw| old_path(&raw, profile)) {
        if Path::new(&path).is_dir() && !path.trim_end_matches('\\').eq_ignore_ascii_case(&plain.to_string_lossy()) {
            return Some(path);
        }
    }
    // 3. That file can't be read while its user is signed in. If the usual folder has no files and
    //    a OneDrive folder has one with the same name, that's where they went.
    if has_files(&plain) {
        return None;
    }
    onedrive_folders(profile).into_iter().map(|d| Path::new(&d).join(name)).find(|d| d.is_dir()).map(|d| d.to_string_lossy().to_string())
}

/// Does the folder have any files, at any depth? Links don't count: Windows puts hidden ones to
/// Music, Pictures and Videos in everyone's Documents.
pub fn has_files(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.flatten().any(|e| match e.file_type() {
        Ok(t) if t.is_symlink() => false,
        Ok(t) if t.is_dir() => has_files(&e.path()),
        Ok(_) => !e.file_name().to_string_lossy().eq_ignore_ascii_case("desktop.ini"),
        Err(_) => false,
    })
}

/// A profile's OneDrive folders: personal, work or school ("OneDrive - Company"), and wherever
/// else OneDrive was told to keep them.
pub fn onedrive_folders(profile: &str) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(profile)
        .into_iter()
        .flat_map(|rd| rd.flatten())
        .filter(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("onedrive") && !e.file_type().is_ok_and(|t| t.is_symlink()) && e.path().is_dir())
        .map(|e| e.path().to_string_lossy().to_string())
        .collect();
    out.sort();
    let mut hive = Hive::open(&Path::new(profile).join("NTUSER.DAT"));
    for name in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        let set = if is_my_profile(profile) { user_reg_text("Environment", name).map(|raw| expand_env(&raw, profile)) } else { hive.as_mut().and_then(|h| h.text("Environment", name)).and_then(|raw| old_path(&raw, profile)) };
        if let Some(path) = set.filter(|p| Path::new(p).is_dir() && !out.iter().any(|o| o.eq_ignore_ascii_case(p.trim_end_matches('\\')))) {
            out.push(path.trim_end_matches('\\').to_string());
        }
    }
    out
}

fn is_my_profile(profile: &str) -> bool {
    let me = std::env::var("USERPROFILE").unwrap_or_default();
    !me.is_empty() && me.trim_end_matches('\\').eq_ignore_ascii_case(profile.trim_end_matches('\\'))
}

/// Where a path from a profile's own registry is now. Its Windows called its drive C:, which here
/// may have another letter (or be a Windows.old folder).
fn old_path(raw: &str, profile: &str) -> Option<String> {
    let path = expand_env(raw, profile);
    let profile = profile.trim_end_matches('\\');
    let after = |text: &str, start: &str| text.get(..start.len()).filter(|t| t.eq_ignore_ascii_case(start)).map(|_| text[start.len()..].to_string());
    if after(&path, profile).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\')) || path.starts_with("\\\\") {
        return Some(path);
    }
    let users = profile.to_lowercase().rfind("\\users\\")?;
    let (drive, in_users) = (profile.get(..users)?, profile.get(users..)?);
    if let Some(rest) = path.get(2..).and_then(|p| after(p, in_users)).filter(|r| r.is_empty() || r.starts_with('\\')) {
        return Some(format!("{profile}{rest}"));
    }
    if let Some(rest) = after(&path, "C:\\") {
        return Some(format!("{drive}\\{rest}"));
    }
    // Another drive of that PC. With a drive taken out of it, that letter is something else here.
    (is_winpe() || drive.eq_ignore_ascii_case(system_drive().trim_end_matches('\\'))).then_some(path)
}

/// A profile's wallpaper picture and its fit, from its own registry file. The picture is None when
/// it's no longer there.
pub fn old_wallpaper(profile: &str) -> (Option<String>, Option<(String, String)>) {
    let Some(mut h) = Hive::open(&Path::new(profile).join("NTUSER.DAT")) else { return (None, None) };
    let mut read = |name: &str| h.text(r"Control Panel\Desktop", name);
    let picture = read("WallPaper").and_then(|raw| old_path(&raw, profile)).filter(|p| Path::new(p).is_file());
    let style = read("WallpaperStyle").map(|s| (s, read("TileWallpaper").unwrap_or_else(|| "0".into())));
    (picture, style.filter(|(s, t)| s.chars().chain(t.chars()).all(|c| c.is_ascii_digit())))
}

/// Expand `%VARS%` in a registry path; `%USERPROFILE%` becomes the given profile folder.
fn expand_env(raw: &str, profile: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else { break };
        let var = &rest[start + 1..start + 1 + len];
        out.push_str(&rest[..start]);
        if var.eq_ignore_ascii_case("USERPROFILE") {
            out.push_str(profile.trim_end_matches('\\'));
        } else {
            out.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
        }
        rest = &rest[start + 2 + len..];
    }
    out.push_str(rest);
    out
}

/// Put restored settings back for the signed-in user: Wi-Fi networks (`netsh wlan add profile`)
/// and the desktop icon layout (`reg import`, with Explorer restarted so it reads the layout).
pub fn apply_restored(g: crate::items::Gen, dir: &Path) -> Result<String, String> {
    use crate::items::Gen;
    match g {
        Gen::Fonts | Gen::UserFonts => crate::fonts::register(dir, g == Gen::Fonts),
        Gen::WifiKeys => {
            let files: Vec<PathBuf> = std::fs::read_dir(dir)
                .map_err(|e| format!("Wi-Fi networks: {e}"))?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("xml")).unwrap_or(false))
                .collect();
            if files.is_empty() {
                return Ok("Wi-Fi networks: none in the backup".into());
            }
            let mut added = 0;
            // Adding a network for every account needs administrator rights; otherwise add it for this user.
            let scope = if is_admin() { "user=all" } else { "user=current" };
            for f in &files {
                let ok = hidden(Command::new("netsh").args(["wlan", "add", "profile"]).arg(format!("filename={}", f.display())).arg(scope))
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if ok {
                    added += 1;
                }
            }
            if added == files.len() {
                Ok(format!("Wi-Fi networks: added {added} saved network(s)"))
            } else {
                Err(format!("Wi-Fi networks: added {added} of {} (this PC may have no Wi-Fi adapter)", files.len()))
            }
        }
        Gen::DesktopLayout => {
            let reg = dir.join("desktop_icon_layout.reg");
            if !reg.is_file() {
                return Ok("Desktop icon positions: none in the backup".into());
            }
            // Explorer writes its own layout when it closes, so stop it first, import, then start it.
            let _ = hidden(Command::new("taskkill").args(["/f", "/im", "explorer.exe"])).output();
            let ok = hidden(Command::new("reg").args(["import"]).arg(&reg)).output().map(|o| o.status.success()).unwrap_or(false);
            let _ = Command::new("explorer.exe").spawn();
            if ok {
                Ok("Desktop icon positions put back (best with the same screen resolution as the old PC)".into())
            } else {
                Err("Desktop icon positions: Windows didn't accept the saved layout".into())
            }
        }
        Gen::Printers => {
            let file = dir.join("printers.printerExport");
            let portable = dir.join("printers.json").is_file();
            if !file.is_file() && !portable {
                return Ok("Printers: none in the backup".into());
            }
            if !is_admin() {
                return Err("Printers: SafeHarbor needs to run as administrator to put the printers back. Restart it as administrator and restore again (see HOW TO RESTORE.txt to do it by hand)".into());
            }
            let tool = printbrm();
            if !file.is_file() || !tool.is_file() {
                // Windows Home has no PrintBrm.
                if portable {
                    return restore_printers(dir);
                }
                return Err("Printers: this backup only has a PrintBrm file, and Windows Home doesn't include that tool. Back up again with this version of SafeHarbor to put printers back here".into());
            }
            let out = hidden(Command::new(tool).args(["-R", "-F"]).arg(&file).args(["-O", "FORCE"])).output().map_err(|e| format!("Printers: {e}"))?;
            if out.status.success() {
                Ok("Printers put back with their drivers, ports and settings".into())
            } else {
                Err(format!("Printers: Windows couldn't put all of them back ({}). A driver from a different kind of PC (32-bit or ARM) has to be installed by hand", output_tail(&out)))
            }
        }
        Gen::MappedDrives | Gen::Accessibility | Gen::RdpHistory | Gen::Putty => {
            let name = match g {
                Gen::MappedDrives => "Mapped network drives",
                Gen::Accessibility => "Accessibility, mouse & pointer settings",
                Gen::RdpHistory => "Remote Desktop connection history",
                _ => "PuTTY saved sessions",
            };
            let files: Vec<PathBuf> = g.reg_keys().iter().map(|(_, f)| dir.join(f)).filter(|f| f.is_file()).collect();
            if files.is_empty() {
                return Ok(format!("{name}: none in the backup"));
            }
            let ok = files.iter().filter(|f| hidden(Command::new("reg").arg("import").arg(f)).output().map(|o| o.status.success()).unwrap_or(false)).count();
            if g == Gen::Accessibility {
                reload_pointers();
            }
            let when = match g {
                Gen::MappedDrives => " (they reconnect at the next sign-in)",
                Gen::Accessibility => " (some take effect after signing out and back in)",
                _ => "",
            };
            if ok == files.len() {
                Ok(format!("{name} put back{when}"))
            } else {
                Err(format!("{name}: Windows didn't accept {} of {} saved file(s)", files.len() - ok, files.len()))
            }
        }
        Gen::WindowsCredentials => crate::creds::import_credentials(dir),
        Gen::LocalPolicies => {
            if !is_admin() {
                return Err("Local group policies: copied, but SafeHarbor needs to run as administrator to apply them (or run \"gpupdate /force\" as administrator)".into());
            }
            let out = hidden(Command::new("gpupdate").args(["/force", "/wait:120"])).output().map_err(|e| format!("Local group policies: {e}"))?;
            if out.status.success() {
                Ok("Local group policies put back and applied (some need a restart)".into())
            } else {
                Err(format!("Local group policies: copied, but Windows reported a problem applying them ({})", output_tail(&out)))
            }
        }
        _ => Ok(String::new()),
    }
}

/// Make Windows reload the mouse pointer scheme after its settings were imported.
fn reload_pointers() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPIF_SENDWININICHANGE, SPI_SETCURSORS};
        SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), SPIF_SENDWININICHANGE);
    }
}

/// Windows' own printer migration tool (the one behind "Printer Migration").
fn printbrm() -> PathBuf {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    Path::new(&windir).join("System32").join("spool").join("tools").join("PrintBrm.exe")
}

/// Save the printers with commands every edition of Windows has: printers.json, plus each
/// printer's driver and settings in subfolders.
#[cfg_attr(not(windows), allow(dead_code))]
fn save_printers(dir: &Path) -> Result<(), String> {
    let text = printer_script(include_str!("printers_backup.ps1"), dir)?;
    match text.lines().find_map(|l| l.trim().strip_prefix("ERROR:")) {
        Some(why) => Err(format!("Windows couldn't save the printers ({why})")),
        None if dir.join("printers.json").is_file() => Ok(()),
        None => Err("Windows couldn't save the printers".into()),
    }
}

/// Put back the printers `save_printers` saved.
pub fn restore_printers(dir: &Path) -> Result<String, String> {
    printer_summary(&printer_script(include_str!("printers_restore.ps1"), dir).map_err(|e| format!("Printers: {e}"))?)
}

fn printer_script(script: &str, dir: &Path) -> Result<String, String> {
    let script = format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8\n{script}");
    let out = hidden(Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script]).env("SH_DIR", dir))
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if text.trim().is_empty() && !out.status.success() {
        return Err(output_tail(&out));
    }
    Ok(text)
}

/// Turn the lines from printers_restore.ps1 into one log message.
fn printer_summary(text: &str) -> Result<String, String> {
    let with = |tag: &str| -> Vec<&str> { text.lines().filter_map(|l| l.trim().strip_prefix(tag)).collect() };
    if let Some(why) = with("ERROR:").first() {
        return Err(format!("Printers: Windows couldn't put them back ({why})"));
    }
    let (added, have, plug, failed) = (with("OK|"), with("HAVE|"), with("PLUG|"), with("FAIL|"));
    let mut parts = Vec::new();
    if !added.is_empty() {
        parts.push(format!("put back {}", added.join(", ")));
    }
    if !have.is_empty() {
        parts.push(format!("already on this PC: {}", have.join(", ")));
    }
    if !plug.is_empty() {
        parts.push(format!("driver ready, but connect or add it in Windows Settings: {}", plug.join(", ")));
    }
    if !failed.is_empty() {
        parts.push(format!("couldn't put back {}", failed.join("; ")));
    }
    if parts.is_empty() {
        return Ok("Printers: the old PC had none to put back".into());
    }
    let msg = format!("Printers: {}", parts.join(". "));
    if failed.is_empty() { Ok(msg) } else { Err(msg) }
}

/// The last few lines a command printed (for the log when it fails).
pub fn output_tail(out: &std::process::Output) -> String {
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" / ")
}

/// How the wallpaper fits the screen: (WallpaperStyle, TileWallpaper) from the signed-in user's
/// settings, for example ("10", "0") for Fill or ("0", "1") for Tile.
pub fn wallpaper_style() -> Option<(String, String)> {
    let read = |name: &str| -> Option<String> {
        let out = hidden(Command::new("reg").args(["query", r"HKCU\Control Panel\Desktop", "/v", name])).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        text.lines().find_map(|l| l.find("REG_SZ").map(|i| l[i + 6..].trim().to_string()))
    };
    let style = read("WallpaperStyle")?;
    let tile = read("TileWallpaper").unwrap_or_else(|| "0".into());
    if style.chars().all(|c| c.is_ascii_digit()) && tile.chars().all(|c| c.is_ascii_digit()) {
        Some((style, tile))
    } else {
        None
    }
}

/// Make a picture the signed-in user's desktop background, with the old PC's fit when known.
pub fn set_wallpaper_styled(path: &Path, style: Option<&(String, String)>) -> Result<(), String> {
    if let Some((style, tile)) = style {
        let _ = hidden(Command::new("reg").args(["add", r"HKCU\Control Panel\Desktop", "/v", "WallpaperStyle", "/t", "REG_SZ", "/d", style, "/f"])).output();
        let _ = hidden(Command::new("reg").args(["add", r"HKCU\Control Panel\Desktop", "/v", "TileWallpaper", "/t", "REG_SZ", "/d", tile, "/f"])).output();
    }
    set_wallpaper(path)
}

/// Make a picture the signed-in user's desktop background.
pub fn set_wallpaper(path: &Path) -> Result<(), String> {
    // Windows' own cached copy ("TranscodedWallpaper") has no extension; give it one so it loads.
    let mut pic = path.to_path_buf();
    if pic.extension().is_none() {
        let with_ext = pic.with_extension("jpg");
        std::fs::copy(&pic, &with_ext).map_err(|e| e.to_string())?;
        pic = with_ext;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPIF_SENDWININICHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER};
        let mut wide: Vec<u16> = pic.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let ok = unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, wide.as_mut_ptr().cast(), SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = pic;
        Err("only available on Windows".into())
    }
}

/// The current user's wallpaper file, from the Windows settings.
pub fn wallpaper_path() -> Option<String> {
    user_reg_text(r"Control Panel\Desktop", "WallPaper")
}

pub fn play_sound() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK);
    }
}

/// Shut the computer down after 60 seconds (`shutdown /a` cancels it).
pub fn shutdown() {
    // Windows PE has its own command, which doesn't wait.
    if is_winpe() && hidden(Command::new("wpeutil").arg("shutdown")).spawn().is_ok() {
        return;
    }
    let _ = hidden(Command::new("shutdown").args(["/s", "/t", "60", "/c", "SafeHarbor finished. Shutting down in 60 seconds."])).spawn();
}

/// A user name Windows accepts for a local account.
pub fn valid_user_name(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Type a user name.".into());
    }
    if n.chars().count() > 20 {
        return Err("User names can be at most 20 characters.".into());
    }
    if n.chars().any(|c| "\"/\\[]:;|=,+*?<>@".contains(c) || c.is_control()) {
        return Err("User names can't contain \" / \\ [ ] : ; | = , + * ? < > @".into());
    }
    if n.chars().all(|c| c == '.' || c == ' ') {
        return Err("That user name isn't allowed.".into());
    }
    Ok(())
}

/// Create a local Windows account (optionally an administrator) and its profile folder, so files
/// can be restored into it before anyone signs in. Returns the profile folder's name and whether
/// the account was already there. Needs administrator rights.
pub fn create_local_user(name: &str, password: &str, admin: bool) -> Result<(String, bool), String> {
    let name = name.trim();
    valid_user_name(name)?;
    // The name and password go through environment variables, not the command line.
    let script = r#"
$ErrorActionPreference = 'Stop'
try {
    $n = $env:SH_NEW_USER
    # An account that's already there (say, made by an earlier try) is used as it is: its
    # password isn't changed, and only its user folder is prepared.
    $u = Get-LocalUser -Name $n -ErrorAction SilentlyContinue
    if ($u) {
        'EXISTED'
    } elseif ($env:SH_NEW_PW) {
        $p = ConvertTo-SecureString $env:SH_NEW_PW -AsPlainText -Force
        $u = New-LocalUser -Name $n -Password $p -PasswordNeverExpires
    } else {
        $u = New-LocalUser -Name $n -NoPassword
    }
    # Users and Administrators by their fixed IDs, so this works in any Windows language
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $u -ErrorAction SilentlyContinue
    if ($env:SH_NEW_ADMIN -eq '1') { Add-LocalGroupMember -SID 'S-1-5-32-544' -Member $u }
    'SID:' + $u.SID.Value
} catch {
    'ERROR:' + $_.Exception.Message
    exit 1
}
"#;
    let out = hidden(
        Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .env("SH_NEW_USER", name)
            .env("SH_NEW_PW", password)
            .env("SH_NEW_ADMIN", if admin { "1" } else { "0" }),
    )
    .output()
    .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if let Some(err) = text.lines().find_map(|l| l.trim().strip_prefix("ERROR:")) {
        return Err(err.trim().to_string());
    }
    let Some(sid) = text.lines().find_map(|l| l.trim().strip_prefix("SID:")).map(|s| s.trim().to_string()) else {
        return Err(format!("Windows didn't create the account ({})", output_tail(&out)));
    };
    let existed = text.lines().any(|l| l.trim() == "EXISTED");
    create_profile(&sid, name).map(|folder| (folder, existed))
}

/// Make Windows create the account's profile folder now (as it would at the first sign-in).
#[cfg(windows)]
fn create_profile(sid: &str, name: &str) -> Result<String, String> {
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (w_sid, w_name) = (wide(sid), wide(name));
    // CreateProfile accepts a path buffer of at most MAX_PATH (260) characters; a bigger one
    // makes it fail with 0x800706F7 ("the stub received bad data").
    let mut buf = vec![0u16; 260];
    let hr = unsafe { windows_sys::Win32::UI::Shell::CreateProfile(w_sid.as_ptr(), w_name.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    // 0x800700B7: the profile already exists.
    if hr != 0 && hr as u32 != 0x8007_00B7 {
        return Err(format!(
            "The account \"{name}\" is on this PC, but Windows couldn't prepare its user folder (error 0x{:08X}). Sign in to it once, then come back and pick it.",
            hr as u32
        ));
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    let path = String::from_utf16_lossy(&buf[..len]);
    let folder = Path::new(&path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    Ok(folder)
}

#[cfg(not(windows))]
fn create_profile(_sid: &str, _name: &str) -> Result<String, String> {
    Err("only available on Windows".into())
}

/// Opens a page in a given browser (`chrome`, `msedge`...), for its own settings pages.
pub fn open_in_browser(browser: &str, url: &str) {
    #[cfg(windows)]
    {
        let _ = hidden(Command::new("cmd").args(["/c", "start", "", browser, url])).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = (browser, url);
    }
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        let _ = hidden(Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(url)).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

pub fn open_path(path: &Path) {
    #[cfg(windows)]
    {
        let _ = hidden(Command::new("explorer").arg(path)).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

/// Where gathered items wait (in the temp folder) until they're copied into the backup.
pub fn staging_root() -> PathBuf {
    std::env::temp_dir().join("SafeHarbor-staging")
}

/// A fresh, empty staging folder for a gathered item, under the temp folder.
pub fn staging(name: &str) -> Result<PathBuf, String> {
    let dir = staging_root().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[cfg(windows)]
fn reg_export(key: &str, file: &Path) -> bool {
    hidden(Command::new("reg").args(["export", key, &file.to_string_lossy(), "/y"]))
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Gather one "passwords & keys" item from this machine into a staging folder, then return it.
/// Everything here reads only the current machine's own data, for backup and migration.
pub fn gather(g: crate::items::Gen) -> Result<PathBuf, String> {
    use crate::items::Gen;
    let dir = staging(&format!("{:?}", g))?;
    #[cfg(windows)]
    match g {
        Gen::EnvVars => {
            reg_export(r"HKCU\Environment", &dir.join("user_environment.reg"));
            reg_export(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment", &dir.join("system_environment.reg"));
        }
        Gen::WifiKeys => {
            let out = hidden(Command::new("netsh").args(["wlan", "export", "profile", "key=clear"]).arg(format!("folder={}", dir.display()))).output();
            let ok = matches!(&out, Ok(o) if o.status.success());
            if !ok {
                let msg = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
                let _ = std::fs::write(dir.join("README.txt"), format!("No Wi-Fi profiles were exported (no wireless adapter, or none saved).\n{}\n", msg));
            }
        }
        Gen::ProductKeys => {
            std::fs::write(dir.join("product-key.txt"), crate::creds::product_key_report()).map_err(|e| e.to_string())?;
        }
        Gen::OutlookProfiles => {
            let mut any = false;
            for (key, name) in [
                (r"HKCU\Software\Microsoft\Office\16.0\Outlook\Profiles", "outlook_profiles_16.reg"),
                (r"HKCU\Software\Microsoft\Office\15.0\Outlook\Profiles", "outlook_profiles_15.reg"),
                (r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Windows Messaging Subsystem\Profiles", "mapi_profiles.reg"),
            ] {
                any |= reg_export(key, &dir.join(name));
            }
            if !any {
                let _ = std::fs::write(dir.join("README.txt"), "No Outlook profiles were found in the registry on this machine.\n");
            }
        }
        Gen::BrowserPasswords => {
            crate::creds::export_browser_passwords(&dir)?;
        }
        Gen::Printers => {
            if !is_admin() {
                return Err("saving printers needs SafeHarbor to run as administrator".into());
            }
            // Always saved, so the backup can also be restored on Windows Home, which has no PrintBrm.
            let portable = save_printers(&dir);
            let tool = printbrm();
            let file = dir.join("printers.printerExport");
            if tool.is_file() {
                let out = hidden(Command::new(&tool).args(["-B", "-F"]).arg(&file).args(["-O", "FORCE"])).output().map_err(|e| e.to_string())?;
                if !file.is_file() && portable.is_err() {
                    return Err(format!("Windows couldn't save the printers ({})", output_tail(&out)));
                }
            } else {
                portable?;
            }
            let mut how = String::from("SafeHarbor puts these printers back automatically when it restores this backup as administrator.\r\n");
            if file.is_file() {
                how.push_str(
                    "\r\nTo do it by hand (not on Windows Home), open a Command Prompt as administrator and run:\r\n\
                     %WINDIR%\\System32\\spool\\tools\\PrintBrm.exe -R -F printers.printerExport -O FORCE\r\n\
                     (run it from this folder, or give the full path to printers.printerExport)\r\n",
                );
            }
            how.push_str("\r\nThe drivers folder has the printer drivers: to install one by hand, right-click its .inf file and click Install.\r\n");
            let _ = std::fs::write(dir.join("HOW TO RESTORE.txt"), how);
        }
        Gen::OfficeKeys => {
            std::fs::write(dir.join("office-keys.txt"), crate::creds::office_key_report()).map_err(|e| e.to_string())?;
        }
        Gen::WindowsCredentials => crate::creds::export_credentials(&dir)?,
        Gen::MailPasswords => crate::creds::export_mail_passwords(&dir)?,
        Gen::MappedDrives | Gen::Accessibility | Gen::RdpHistory | Gen::Putty => {
            let mut any = false;
            for (key, file) in g.reg_keys() {
                any |= reg_export(key, &dir.join(file));
            }
            if any {
                let _ = std::fs::write(
                    dir.join("HOW TO RESTORE.txt"),
                    "SafeHarbor puts these settings back automatically when it restores this backup for the signed-in user.\r\n\r\n\
                     To do it by hand: double-click each .reg file, click Yes, then sign out and back in.\r\n",
                );
            } else {
                let _ = std::fs::write(dir.join("README.txt"), "Nothing was saved: this user has none of these settings.\r\n");
            }
        }
        Gen::Fonts | Gen::UserFonts => return Err("fonts are copied as a folder".into()),
        Gen::LocalPolicies => return Err("local group policies are copied as a folder".into()),
        Gen::DesktopLayout => {
            if reg_export(r"HKCU\Software\Microsoft\Windows\Shell\Bags\1\Desktop", &dir.join("desktop_icon_layout.reg")) {
                let _ = std::fs::write(
                    dir.join("HOW TO RESTORE.txt"),
                    "To put the desktop icons back where they were:\r\n\r\n\
                     1. Restore the Desktop folder first, so the icons exist.\r\n\
                     2. Double-click desktop_icon_layout.reg and click Yes.\r\n\
                     3. Sign out and back in (or restart Explorer in Task Manager).\r\n\r\n\
                     Positions match best when the screen resolution and scaling are the same as on the old PC.\r\n",
                );
            } else {
                let _ = std::fs::write(dir.join("README.txt"), "No saved desktop icon layout was found for this user.\r\n");
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = g;
        std::fs::write(dir.join("README.txt"), "Only available on Windows.\n").map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

pub fn run_powershell(script: &str) -> Result<String, String> {
    powershell(script)
}

fn powershell(script: &str) -> Result<String, String> {
    // Ask for UTF-8 output so names with accents or other alphabets come through intact.
    let script = format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; {script}");
    let out = hidden(Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script]))
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() && out.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Installed programs as CSV text (name, version, publisher, install date).
pub fn installed_software_csv() -> Result<String, String> {
    powershell(
        "$k='HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*';\
         Get-ItemProperty $k -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName } | \
         Sort-Object DisplayName -Unique | Select-Object DisplayName,DisplayVersion,Publisher,InstallDate | ConvertTo-Csv -NoTypeInformation",
    )
}

/// The installed programs of another Windows (a drive from the old PC), as CSV text: read from that
/// Windows' own registry files (SOFTWARE, plus each user's NTUSER.DAT for per-user installs).
/// The files are opened for a moment under temporary names and closed again. Needs administrator.
pub fn installed_software_csv_offline(software_hive: &Path, user_hives: &[PathBuf]) -> Result<String, String> {
    if !is_admin() {
        return Err("reading the old drive's programs needs SafeHarbor to run as administrator".into());
    }
    if !software_hive.is_file() {
        return Err(format!("no Windows program list at \"{}\"", software_hive.display()));
    }
    let script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Continue'
$loaded = @()
try {
    # Left over from an earlier run that didn't finish
    & reg.exe unload 'HKLM\SH_OLD_SW' 2>&1 | Out-Null
    & reg.exe load 'HKLM\SH_OLD_SW' $env:SH_HIVE 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Windows couldn't open the old drive's program list" }
    $loaded += 'HKLM\SH_OLD_SW'
    $keys = @('Registry::HKEY_LOCAL_MACHINE\SH_OLD_SW\Microsoft\Windows\CurrentVersion\Uninstall\*',
              'Registry::HKEY_LOCAL_MACHINE\SH_OLD_SW\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*')
    $i = 0
    foreach ($h in ($env:SH_USER_HIVES -split '\|' | Where-Object { $_ })) {
        $name = "SH_OLD_U$i"
        $i++
        & reg.exe unload "HKU\$name" 2>&1 | Out-Null
        & reg.exe load "HKU\$name" $h 2>&1 | Out-Null
        if ($LASTEXITCODE -eq 0) {
            $loaded += "HKU\$name"
            $keys += "Registry::HKEY_USERS\$name\Software\Microsoft\Windows\CurrentVersion\Uninstall\*"
        }
    }
    $csv = Get-ItemProperty $keys -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName } |
        Sort-Object DisplayName -Unique | Select-Object DisplayName, DisplayVersion, Publisher, InstallDate |
        ConvertTo-Csv -NoTypeInformation
    $csv -join "`r`n"
} catch {
    'ERROR:' + $_.Exception.Message
} finally {
    # Let go of every handle before closing the files again
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
    foreach ($k in $loaded) { & reg.exe unload $k 2>&1 | Out-Null }
}
"#;
    let hives: Vec<String> = user_hives.iter().filter(|h| h.is_file()).map(|h| h.to_string_lossy().to_string()).collect();
    let out = hidden(
        Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .env("SH_HIVE", software_hive)
            .env("SH_USER_HIVES", hives.join("|")),
    )
    .output()
    .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if let Some(err) = text.lines().find_map(|l| l.trim().strip_prefix("ERROR:")) {
        return Err(err.trim().to_string());
    }
    if !text.contains("DisplayName") {
        return Err(format!("no programs found on the old drive ({})", output_tail(&out)));
    }
    Ok(text)
}

/// Printers as CSV text (name, driver, port).
pub fn printers_csv() -> Result<String, String> {
    powershell(
        "Get-CimInstance Win32_Printer -ErrorAction SilentlyContinue | Select-Object Name,DriverName,PortName,Network,Shared | ConvertTo-Csv -NoTypeInformation",
    )
}

// ------------------------------------------------------------------ Snapshots (VSS) for files in use

/// Take a Volume Shadow Copy snapshot of a drive (like `C:\`), so files that programs keep open
/// can still be copied. Returns (snapshot ID, device path). Needs administrator.
pub fn vss_create(volume: &str) -> Result<(String, String), String> {
    if !is_admin() {
        return Err("needs SafeHarbor running as administrator".into());
    }
    let script = r#"
try {
  $r = (Get-WmiObject -List Win32_ShadowCopy).Create($env:SH_VOLUME, 'ClientAccessible')
  if ($r.ReturnValue -ne 0) { throw "Windows refused (code $($r.ReturnValue))" }
  $s = Get-WmiObject Win32_ShadowCopy | Where-Object { $_.ID -eq $r.ShadowID }
  'OK|' + $s.ID + '|' + $s.DeviceObject
} catch { 'ERROR:' + $_.Exception.Message }
"#;
    let out = hidden(Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]).env("SH_VOLUME", volume))
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    for line in text.lines() {
        let line = line.trim();
        if let Some(e) = line.strip_prefix("ERROR:") {
            return Err(e.trim().to_string());
        }
        if let Some(rest) = line.strip_prefix("OK|") {
            let mut parts = rest.splitn(2, '|');
            let (id, device) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
            if !id.is_empty() && !device.is_empty() {
                return Ok((id, device));
            }
        }
    }
    Err(format!("no snapshot was made ({})", output_tail(&out)))
}

/// Remove a snapshot made by `vss_create`.
pub fn vss_delete(id: &str) {
    let script = "Get-WmiObject Win32_ShadowCopy | Where-Object { $_.ID -eq $env:SH_ID } | ForEach-Object { $_.Delete() }";
    let _ = hidden(Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]).env("SH_ID", id)).output();
}

/// Where a file is inside a snapshot: `C:\Users\Sam\x.pst` → `<device>\Users\Sam\x.pst`.
pub fn snapshot_path(device: &str, file: &Path) -> Option<PathBuf> {
    let s = file.to_string_lossy();
    let rest = s.get(3..)?;
    if s.as_bytes().get(1) != Some(&b':') || s.as_bytes().get(2) != Some(&b'\\') {
        return None;
    }
    let device = device.trim_end_matches('\\');
    // `\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy3` is reached as a path once prefixed.
    let base = if device.starts_with("\\\\?\\") { device.to_string() } else { format!("\\\\?\\GLOBALROOT{}", device.trim_start_matches("\\\\?\\GLOBALROOT")) };
    Some(PathBuf::from(format!("{base}\\{rest}")))
}

// ------------------------------------------------------------------ Windows event log

/// Write a line to the Windows Application event log (source "SafeHarbor"), so RMM tools can watch
/// backups. `kind` is INFORMATION, WARNING or ERROR. Quietly does nothing if Windows refuses
/// (the first event needs administrator rights to register the source).
pub fn write_event(kind: &str, id: u32, text: &str) {
    let text: String = text.replace('"', "'").chars().take(30000).collect();
    let _ = hidden(Command::new("eventcreate").args(["/L", "APPLICATION", "/SO", "SafeHarbor", "/T", kind, "/ID", &id.to_string(), "/D", &text])).output();
}

// ------------------------------------------------------------------ Email

/// Send an email through an SMTP server (STARTTLS when `tls`). The body is HTML.
pub fn send_mail(mail: &crate::settings::EmailSettings, subject: &str, html_body: &str) -> Result<(), String> {
    if mail.server.trim().is_empty() || mail.to.trim().is_empty() || mail.from.trim().is_empty() {
        return Err("the email settings aren't complete (server, from and to are needed)".into());
    }
    let body_file = std::env::temp_dir().join(format!("SafeHarbor-mail-{}.htm", std::process::id()));
    std::fs::write(&body_file, html_body).map_err(|e| e.to_string())?;
    let script = r#"
try {
  $m = New-Object System.Net.Mail.MailMessage
  $m.From = $env:SH_FROM
  foreach ($t in ($env:SH_TO -split '[;,]' | ForEach-Object { $_.Trim() } | Where-Object { $_ })) { $m.To.Add($t) }
  $m.Subject = $env:SH_SUBJECT
  $m.IsBodyHtml = $true
  $m.Body = [System.IO.File]::ReadAllText($env:SH_BODY, [System.Text.Encoding]::UTF8)
  $c = New-Object System.Net.Mail.SmtpClient($env:SH_SERVER, [int]$env:SH_PORT)
  $c.EnableSsl = ($env:SH_TLS -eq '1')
  if ($env:SH_USER) { $c.Credentials = New-Object System.Net.NetworkCredential($env:SH_USER, $env:SH_PASS) }
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  $c.Send($m)
  'OK'
} catch { 'ERROR:' + $_.Exception.GetBaseException().Message }
"#;
    let out = hidden(
        Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .env("SH_FROM", mail.from.trim())
            .env("SH_TO", mail.to.trim())
            .env("SH_SUBJECT", subject)
            .env("SH_BODY", &body_file)
            .env("SH_SERVER", mail.server.trim())
            .env("SH_PORT", mail.port.to_string())
            .env("SH_TLS", if mail.tls { "1" } else { "0" })
            .env("SH_USER", mail.user.trim())
            .env("SH_PASS", crate::creds::unprotect(&mail.password)),
    )
    .output();
    let _ = std::fs::remove_file(&body_file);
    let out = out.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if text.lines().any(|l| l.trim() == "OK") {
        return Ok(());
    }
    match text.lines().find_map(|l| l.trim().strip_prefix("ERROR:")) {
        Some(e) => Err(e.trim().to_string()),
        None => Err(output_tail(&out)),
    }
}

// ------------------------------------------------------------------ Scheduled tasks

/// When a scheduled backup runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum When {
    Once,
    Daily,
    Weekly,
    AtSignIn,
}

impl When {
    pub const ALL: [When; 4] = [When::Daily, When::Weekly, When::Once, When::AtSignIn];
    pub fn label(self) -> &'static str {
        match self {
            When::Once => "Once",
            When::Daily => "Every day",
            When::Weekly => "Every week",
            When::AtSignIn => "When I sign in",
        }
    }
}

pub const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Create (or replace) a task in Task Scheduler's "SafeHarbor" folder that runs `exe args`.
/// `at` is "yyyy-mm-dd HH:MM". With a password the task runs whether the user is signed in or not.
pub fn create_scheduled_task(name: &str, exe: &Path, args: &str, when: When, at: &str, weekday: &str, password: &str) -> Result<(), String> {
    let script = r#"
try {
  $ErrorActionPreference = 'Stop'
  $user = "$env:USERDOMAIN\$env:USERNAME"
  $a = New-ScheduledTaskAction -Execute $env:SH_EXE -Argument $env:SH_ARGS
  $at = [datetime]::ParseExact($env:SH_AT, 'yyyy-MM-dd HH:mm', [Globalization.CultureInfo]::InvariantCulture)
  switch ($env:SH_WHEN) {
    'once'   { $t = New-ScheduledTaskTrigger -Once -At $at }
    'daily'  { $t = New-ScheduledTaskTrigger -Daily -At $at }
    'weekly' { $t = New-ScheduledTaskTrigger -Weekly -DaysOfWeek $env:SH_DAY -At $at }
    'signin' { $t = New-ScheduledTaskTrigger -AtLogOn -User $user }
  }
  $s = New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 72)
  if ($env:SH_PW) {
    Register-ScheduledTask -TaskName $env:SH_NAME -TaskPath '\SafeHarbor\' -Action $a -Trigger $t -Settings $s -User $user -Password $env:SH_PW -RunLevel Highest -Force | Out-Null
  } else {
    $p = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
    Register-ScheduledTask -TaskName $env:SH_NAME -TaskPath '\SafeHarbor\' -Action $a -Trigger $t -Settings $s -Principal $p -Force | Out-Null
  }
  'OK'
} catch { 'ERROR:' + $_.Exception.Message }
"#;
    let when_s = match when {
        When::Once => "once",
        When::Daily => "daily",
        When::Weekly => "weekly",
        When::AtSignIn => "signin",
    };
    let out = hidden(
        Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .env("SH_NAME", name)
            .env("SH_EXE", exe)
            .env("SH_ARGS", args)
            .env("SH_WHEN", when_s)
            .env("SH_AT", at)
            .env("SH_DAY", weekday)
            .env("SH_PW", password),
    )
    .output()
    .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if text.lines().any(|l| l.trim() == "OK") {
        return Ok(());
    }
    match text.lines().find_map(|l| l.trim().strip_prefix("ERROR:")) {
        Some(e) => Err(e.trim().to_string()),
        None => Err(output_tail(&out)),
    }
}

/// Format a byte count the way people read it.
pub fn human_size(bytes: u64) -> String {
    const U: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{} bytes", bytes);
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{:.2} {}", v, U[i])
}

#[cfg(test)]
mod user_name_tests {
    use super::valid_user_name;
    #[test]
    fn profile_folder_names() {
        use super::profile_folder_name;
        assert_eq!(profile_folder_name(r"C:\Users\Sam.OFFICE").as_deref(), Some("Sam.OFFICE"));
        assert_eq!(profile_folder_name(r"C:\Users\Sam\").as_deref(), Some("Sam"));
        assert_eq!(profile_folder_name(r"C:\Windows\system32\config\systemprofile"), None);
    }

    #[test]
    fn user_names() {
        assert!(valid_user_name("Sam").is_ok());
        assert!(valid_user_name("Mary Jo").is_ok());
        assert!(valid_user_name("").is_err());
        assert!(valid_user_name("a/b").is_err());
        assert!(valid_user_name("...").is_err());
        assert!(valid_user_name("abcdefghijklmnopqrstu").is_err());
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::snapshot_path;
    use std::path::{Path, PathBuf};

    #[test]
    fn paths_inside_a_snapshot() {
        let dev = r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy3";
        assert_eq!(snapshot_path(dev, Path::new(r"C:\Users\Sam\a.pst")), Some(PathBuf::from(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy3\Users\Sam\a.pst")));
        let bare = r"\Device\HarddiskVolumeShadowCopy3";
        assert_eq!(snapshot_path(bare, Path::new(r"D:\x.txt")), Some(PathBuf::from(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy3\x.txt")));
        assert_eq!(snapshot_path(dev, Path::new(r"\\server\share\x")), None);
    }
}

#[cfg(test)]
mod printer_tests {
    use super::*;

    #[test]
    fn summary_names_each_printer() {
        let ok = printer_summary("OK|Office\r\nPLUG|Canon USB\r\nHAVE|Kitchen\r\n").unwrap();
        assert!(ok.contains("put back Office") && ok.contains("Settings: Canon USB") && ok.contains("already on this PC: Kitchen"));
        assert!(printer_summary("OK|A\nFAIL|B: no driver\n").unwrap_err().contains("couldn't put back B: no driver"));
        assert!(printer_summary("ERROR:spooler stopped").is_err());
        assert!(printer_summary("").is_ok());
    }

    /// Changes this PC's printers, so it only runs when asked for (as administrator).
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn printers_survive_a_round_trip_without_printbrm() {
        let ps = |s: &str| powershell(s).unwrap().trim().to_string();
        ps("Add-PrinterDriver -Name 'Generic / Text Only'; Add-PrinterPort -Name 'SH_Test' -PrinterHostAddress 192.0.2.10 -PortNumber 9101; \
            Add-Printer -Name 'SH Tëst (1)' -DriverName 'Generic / Text Only' -PortName 'SH_Test' -Comment 'hello'; \
            Set-PrintConfiguration -PrinterName 'SH Tëst (1)' -PaperSize A5");
        let paper = "(Get-PrintConfiguration -PrinterName 'SH Tëst (1)').PaperSize";
        assert_eq!(ps(paper), "A5");
        let dir = staging("printer-test").unwrap();
        save_printers(&dir).unwrap();
        println!("{}", std::fs::read_to_string(dir.join("printers.json")).unwrap());
        // Set-PrintConfiguration above can leave Windows refusing to delete the port until its print
        // service restarts, with or without a backup.
        ps("Remove-Printer -Name 'SH Tëst (1)'; Restart-Service Spooler -Force -WarningAction SilentlyContinue; Start-Sleep 3; Remove-PrinterPort -Name 'SH_Test'; Remove-PrinterDriver -Name 'Generic / Text Only'");
        assert_eq!(ps("@(Get-Printer | Where-Object Name -like 'SH*').Count"), "0");
        let msg = restore_printers(&dir).unwrap();
        println!("{msg}");
        assert!(msg.contains("put back SH Tëst (1)"));
        assert_eq!(ps("$p = Get-Printer -Name 'SH Tëst (1)'; $o = Get-PrinterPort -Name 'SH_Test'; \"$($p.DriverName)|$($p.PortName)|$($p.Comment)|$($o.PrinterHostAddress)|$($o.PortNumber)\""), "Generic / Text Only|SH_Test|hello|192.0.2.10|9101");
        assert_eq!(ps(paper), "A5");
        assert!(restore_printers(&dir).unwrap().contains("already on this PC: SH Tëst (1)"));
    }
}

#[cfg(test)]
mod moved_folder_tests {
    use super::*;

    #[test]
    fn paths_from_another_windows() {
        let old = |raw: &str, profile: &str| old_path(raw, profile).unwrap_or_default();
        assert_eq!(old(r"%USERPROFILE%\OneDrive\Documents", r"E:\Users\Sam"), r"E:\Users\Sam\OneDrive\Documents");
        assert_eq!(old(r"C:\Users\sam\OneDrive\Documents", r"E:\Users\Sam"), r"E:\Users\Sam\OneDrive\Documents");
        assert_eq!(old(r"C:\Users\Samuel\x", r"E:\Users\Sam"), r"E:\Users\Samuel\x");
        assert_eq!(old(r"C:\Docs", r"C:\Windows.old\Users\Sam"), r"C:\Windows.old\Docs");
        // Another drive of the old PC isn't the one with that letter here.
        assert_eq!(old(r"Q:\Docs", r"E:\Users\Sam"), "");
    }

    #[test]
    fn links_and_markers_are_not_files() {
        let base = std::env::temp_dir().join(format!("sh_hasfiles_{}", std::process::id()));
        std::fs::create_dir_all(base.join("music")).unwrap();
        std::fs::create_dir_all(base.join("docs").join("Custom Office Templates")).unwrap();
        std::fs::write(base.join("music").join("song.mp3"), "x").unwrap();
        std::fs::write(base.join("docs").join("desktop.ini"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("music"), base.join("docs").join("My Music")).unwrap();
        #[cfg(windows)]
        assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(base.join("docs").join("My Music")).arg(base.join("music")).output().unwrap().status.success());
        assert!(!has_files(&base.join("docs")));
        assert!(has_files(&base.join("music")) && has_files(&base));
        let _ = std::fs::remove_dir_all(&base);
    }
}
