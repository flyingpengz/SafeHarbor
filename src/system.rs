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
    let _ = hidden(Command::new("shutdown").args(["/s", "/t", "60", "/c", "Backup finished. Shutting down in 60 seconds."])).spawn();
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

/// A fresh, empty staging folder for a gathered item, under the temp folder.
fn staging(name: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("SafeHarbor-staging").join(name);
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
    }
    #[cfg(not(windows))]
    {
        let _ = g;
        std::fs::write(dir.join("README.txt"), "Only available on Windows.\n").map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn powershell(script: &str) -> Result<String, String> {
    let out = hidden(Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]))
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
