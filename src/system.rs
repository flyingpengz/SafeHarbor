//! Small helpers that talk to Windows: drives, user profiles, admin rights, free space, reports.

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hidden(cmd: &mut Command) -> &mut Command {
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

pub fn current_user() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

/// Drive roots that exist (A: .. Z:).
pub fn drives() -> Vec<String> {
    (b'A'..=b'Z')
        .map(|c| format!("{}:\\", c as char))
        .filter(|d| Path::new(d).exists())
        .collect()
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
    while !p.exists() {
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

fn find_known_folder(profile: &str, name: &str) -> Option<String> {
    let profile_path = Path::new(profile);
    // 1. The signed-in user on this Windows: ask Windows where the folder is.
    let me = std::env::var("USERPROFILE").unwrap_or_default();
    if !me.is_empty() && me.trim_end_matches('\\').eq_ignore_ascii_case(profile.trim_end_matches('\\')) {
        let value_name = match name {
            "Desktop" => "Desktop",
            "Documents" => "Personal",
            "Pictures" => "My Pictures",
            "Music" => "My Music",
            "Videos" => "My Video",
            "Downloads" => "{374DE290-123F-4565-9164-39C4925E467B}",
            _ => return None,
        };
        if let Some(raw) = shell_folders().get(&value_name.to_lowercase()) {
            let path = expand_env(raw, profile);
            if Path::new(&path).is_dir() {
                return if path.trim_end_matches('\\').eq_ignore_ascii_case(&profile_path.join(name).to_string_lossy()) {
                    None
                } else {
                    Some(path)
                };
            }
        }
    }
    // 2. Any other profile (or a drive from another PC): if the usual folder is empty and a
    //    OneDrive folder has one with the same name, that's where the files went.
    let plain = profile_path.join(name);
    let plain_has_files = std::fs::read_dir(&plain)
        .map(|rd| rd.flatten().any(|e| !e.file_name().to_string_lossy().eq_ignore_ascii_case("desktop.ini")))
        .unwrap_or(false);
    if plain_has_files {
        return None;
    }
    let mut onedrives: Vec<PathBuf> = std::fs::read_dir(profile_path)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("onedrive") && e.path().is_dir())
        .map(|e| e.path())
        .collect();
    onedrives.sort();
    onedrives.into_iter().map(|d| d.join(name)).find(|d| d.is_dir()).map(|d| d.to_string_lossy().to_string())
}

/// The signed-in user's "User Shell Folders" (value name in lower case -> raw path).
fn shell_folders() -> &'static std::collections::HashMap<String, String> {
    use std::sync::OnceLock;
    static MAP: OnceLock<std::collections::HashMap<String, String>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = std::collections::HashMap::new();
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
        if let Ok(out) = hidden(Command::new("reg").args(["query", key])).output() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                for kind in ["REG_EXPAND_SZ", "REG_SZ"] {
                    if let Some(idx) = line.find(&format!("    {kind}    ")) {
                        let name = line[..idx].trim().to_lowercase();
                        let value = line[idx + kind.len() + 8..].trim().to_string();
                        if !name.is_empty() && !value.is_empty() {
                            map.insert(name, value);
                        }
                        break;
                    }
                }
            }
        }
        map
    })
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
            if !file.is_file() {
                return Ok("Printers: none in the backup".into());
            }
            if !is_admin() {
                return Err("Printers: SafeHarbor needs to run as administrator to put the printers back. Restart it as administrator and restore again (see HOW TO RESTORE.txt to do it by hand)".into());
            }
            let out = hidden(Command::new(printbrm()).args(["-R", "-F"]).arg(&file).args(["-O", "FORCE"])).output().map_err(|e| format!("Printers: {e}"))?;
            if out.status.success() {
                Ok("Printers put back with their drivers, ports and settings".into())
            } else {
                Err(format!("Printers: Windows couldn't put all of them back ({}). A driver from a different kind of PC (32-bit or ARM) has to be installed by hand", output_tail(&out)))
            }
        }
        _ => Ok(String::new()),
    }
}

/// Windows' own printer migration tool (the one behind "Printer Migration").
fn printbrm() -> PathBuf {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    Path::new(&windir).join("System32").join("spool").join("tools").join("PrintBrm.exe")
}

/// The last few lines a command printed (for the log when it fails).
fn output_tail(out: &std::process::Output) -> String {
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" / ")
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
    let out = hidden(Command::new("reg").args(["query", r"HKCU\Control Panel\Desktop", "/v", "WallPaper"]))
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(idx) = line.find("REG_SZ") {
            let v = line[idx + 6..].trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

pub fn play_sound() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK);
    }
}

/// Shut the computer down after 60 seconds (`shutdown /a` cancels it).
pub fn shutdown() {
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
fn staging(name: &str) -> Result<PathBuf, String> {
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
            let tool = printbrm();
            if !tool.is_file() {
                return Err("Windows' printer migration tool (PrintBrm) isn't on this PC".into());
            }
            if !is_admin() {
                return Err("saving printers needs SafeHarbor to run as administrator".into());
            }
            let file = dir.join("printers.printerExport");
            let out = hidden(Command::new(&tool).args(["-B", "-F"]).arg(&file).args(["-O", "FORCE"])).output().map_err(|e| e.to_string())?;
            if !file.is_file() {
                return Err(format!("Windows couldn't save the printers ({})", output_tail(&out)));
            }
            let _ = std::fs::write(
                dir.join("HOW TO RESTORE.txt"),
                "SafeHarbor puts these printers back automatically when it restores this backup as administrator.\r\n\r\n\
                 To do it by hand, open a Command Prompt as administrator and run:\r\n\
                 %WINDIR%\\System32\\spool\\tools\\PrintBrm.exe -R -F printers.printerExport -O FORCE\r\n\
                 (run it from this folder, or give the full path to printers.printerExport)\r\n",
            );
        }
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

/// Printers as CSV text (name, driver, port).
pub fn printers_csv() -> Result<String, String> {
    powershell(
        "Get-CimInstance Win32_Printer -ErrorAction SilentlyContinue | Select-Object Name,DriverName,PortName,Network,Shared | ConvertTo-Csv -NoTypeInformation",
    )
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
    fn user_names() {
        assert!(valid_user_name("Sam").is_ok());
        assert!(valid_user_name("Mary Jo").is_ok());
        assert!(valid_user_name("").is_err());
        assert!(valid_user_name("a/b").is_err());
        assert!(valid_user_name("...").is_err());
        assert!(valid_user_name("abcdefghijklmnopqrstu").is_err());
    }
}
