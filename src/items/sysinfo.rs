//! Generated "export" items: things that aren't a folder to copy but a snapshot of system state
//! written into the backup as a file — environment variables, the installed-programs list, and
//! Outlook's account/profile settings. All read only the current machine and write into staging.

use anyhow::Result;
use std::path::Path;

/// `reg export <key> <file> /y`, ignoring a missing key (returns false if the key wasn't there).
#[cfg(windows)]
fn reg_export(key: &str, file: &Path) -> bool {
    std::process::Command::new("reg")
        .args(["export", key, &file.to_string_lossy(), "/y"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Export the user's (and system) environment variables as `.reg` files.
#[cfg(windows)]
pub fn export_env_vars(dir: &Path) -> Result<()> {
    reg_export(r"HKCU\Environment", &dir.join("user_environment.reg"));
    reg_export(
        r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        &dir.join("system_environment.reg"),
    );
    Ok(())
}

/// Export Outlook account/profile settings across the Office versions that might be installed.
#[cfg(windows)]
pub fn export_outlook_profiles(dir: &Path) -> Result<()> {
    let candidates = [
        (r"HKCU\Software\Microsoft\Office\16.0\Outlook\Profiles", "outlook_profiles_16.reg"),
        (r"HKCU\Software\Microsoft\Office\15.0\Outlook\Profiles", "outlook_profiles_15.reg"),
        (r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Windows Messaging Subsystem\Profiles", "mapi_profiles.reg"),
    ];
    let mut any = false;
    for (key, name) in candidates {
        if reg_export(key, &dir.join(name)) {
            any = true;
        }
    }
    if !any {
        std::fs::write(dir.join("README.txt"), "No Outlook profiles were found in the registry on this machine.\n")?;
    }
    Ok(())
}

/// Write a readable list of installed programs (name, version, publisher) via PowerShell's view
/// of the uninstall registry — covers per-machine (64/32-bit) and per-user installs.
#[cfg(windows)]
pub fn export_installed_programs(dir: &Path) -> Result<()> {
    let out = dir.join("installed_programs.txt");
    let script = format!(
        "$keys=@('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',\
'HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*',\
'HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'); \
Get-ItemProperty $keys -ErrorAction SilentlyContinue | Where-Object {{$_.DisplayName}} | \
Select-Object DisplayName,DisplayVersion,Publisher | Sort-Object DisplayName -Unique | \
Format-Table -AutoSize | Out-File -Encoding UTF8 -FilePath '{}'",
        out.to_string_lossy().replace('\'', "''")
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output();
    if !out.exists() {
        std::fs::write(&out, "Could not enumerate installed programs on this machine.\n")?;
    }
    Ok(())
}

/// Write a readable list of installed printers (name, driver, port) via PowerShell.
#[cfg(windows)]
pub fn export_printers(dir: &Path) -> Result<()> {
    let out = dir.join("printers.txt");
    let script = format!(
        "Get-Printer -ErrorAction SilentlyContinue | \
Select-Object Name,DriverName,PortName,Shared | Format-Table -AutoSize | \
Out-File -Encoding UTF8 -FilePath '{}'",
        out.to_string_lossy().replace('\'', "''")
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output();
    if !out.exists() {
        std::fs::write(&out, "Could not enumerate printers on this machine.\n")?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn export_printers(_dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn export_env_vars(_dir: &Path) -> Result<()> {
    Ok(())
}
#[cfg(not(windows))]
pub fn export_outlook_profiles(_dir: &Path) -> Result<()> {
    Ok(())
}
#[cfg(not(windows))]
pub fn export_installed_programs(_dir: &Path) -> Result<()> {
    Ok(())
}
