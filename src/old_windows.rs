//! Reads from a Windows that isn't running: the one on a PC started from a rescue disk, or on a
//! drive taken out of another PC. Its registry files are opened for a moment under temporary
//! names and closed again, which needs administrator rights.

use std::path::{Path, PathBuf};

use crate::items::Gen;

#[derive(Clone, Debug)]
pub struct OldWindows {
    /// Its Windows folder, like `D:\Windows`.
    pub dir: PathBuf,
    /// The chosen users' registry files (NTUSER.DAT).
    pub user_hives: Vec<PathBuf>,
}

/// What was gathered: a staging folder with small files, and folders to copy straight from the
/// old drive (where from, and the subfolder to put them in). A rescue disk's temp folder is only
/// memory, so printer drivers never wait there.
pub struct Gathered {
    pub staging: PathBuf,
    pub folders: Vec<(PathBuf, PathBuf)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OldPrinter {
    pub name: String,
    /// A printer shared by another computer, that one user connected to.
    pub connection: bool,
    pub driver: String,
    pub port: String,
    pub host: String,
    pub port_number: u32,
    pub lpr_queue: String,
    pub shared: bool,
    pub share_name: String,
    pub comment: String,
    pub location: String,
}

/// A printer driver's name and where its .inf file is on the old drive (when it can be installed
/// on another PC).
type Driver = (String, Option<PathBuf>);

impl OldWindows {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn config(&self, hive: &str) -> PathBuf {
        self.dir.join("System32").join("config").join(hive)
    }

    pub fn software_hive(&self) -> PathBuf {
        self.config("SOFTWARE")
    }

    /// The items that can be gathered from a Windows that isn't running.
    pub fn can_gather(g: Gen) -> bool {
        matches!(g, Gen::Printers | Gen::ProductKeys)
    }

    pub fn gather(&self, g: Gen) -> Result<Gathered, String> {
        let staging = crate::system::staging(&format!("{g:?}"))?;
        let mut folders = Vec::new();
        match g {
            Gen::ProductKeys => std::fs::write(staging.join("product-key.txt"), self.product_key_report()?).map_err(|e| e.to_string())?,
            Gen::Printers => {
                let (printers, drivers) = self.printers()?;
                let (json, packages) = printers_json(&printers, &drivers);
                folders = packages;
                std::fs::write(staging.join("printers.json"), json).map_err(|e| e.to_string())?;
                let _ = std::fs::write(
                    staging.join("HOW TO RESTORE.txt"),
                    "SafeHarbor puts these printers back automatically when it restores this backup as administrator.\r\n\r\n\
                     They were read from a Windows that wasn't running, so printing preferences (paper size, duplex...) aren't included.\r\n\r\n\
                     The drivers folder has the printer drivers: to install one by hand, right-click its .inf file and click Install.\r\n",
                );
            }
            _ => return Err("this can only be read from the Windows that's running".into()),
        }
        Ok(Gathered { staging, folders })
    }

    /// The printers as CSV text, with the same columns as `system::printers_csv`.
    pub fn printers_csv(&self) -> Result<String, String> {
        Ok(printers_csv(&self.printers()?.0))
    }

    #[cfg(not(windows))]
    fn product_key_report(&self) -> Result<String, String> {
        Err("only available on Windows".into())
    }

    #[cfg(not(windows))]
    fn printers(&self) -> Result<(Vec<OldPrinter>, Vec<Driver>), String> {
        Err("only available on Windows".into())
    }

    #[cfg(windows)]
    fn product_key_report(&self) -> Result<String, String> {
        let software = reg::Hive::load(r"HKLM\SH_OLD_SW", &self.software_hive())?;
        Ok(crate::creds::product_key_report_from(software.key(), "read from the drive"))
    }

    #[cfg(windows)]
    fn printers(&self) -> Result<(Vec<OldPrinter>, Vec<Driver>), String> {
        use reg::{Hive, Key};
        let system = Hive::load(r"HKLM\SH_OLD_SYS", &self.config("SYSTEM"))?;
        let software = Hive::load(r"HKLM\SH_OLD_SW", &self.software_hive())?;
        let (system, software) = (system.key(), software.key());
        let current = Key::machine(&format!(r"{system}\Select")).and_then(|k| k.number("Current")).unwrap_or(1);
        let control = format!(r"{system}\ControlSet{current:03}\Control");
        let print = format!(r"{control}\Print");

        // Windows keeps the printers in one of these and makes the other a link to it. Links are
        // never followed: they'd lead to the printers of the Windows that's running.
        let mut printers: Vec<OldPrinter> = Vec::new();
        for list in [format!(r"{print}\Printers"), format!(r"{software}\Microsoft\Windows NT\CurrentVersion\Print\Printers")] {
            for key in Key::machine(&list).map(|k| k.children()).unwrap_or_default() {
                let Some(name) = key.text("Name") else { continue };
                if printers.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    continue;
                }
                const ATTRIBUTE_SHARED: u32 = 0x8;
                printers.push(OldPrinter {
                    name,
                    driver: key.text("Printer Driver").unwrap_or_default(),
                    port: key.text("Port").unwrap_or_default(),
                    shared: key.number("Attributes").unwrap_or(0) & ATTRIBUTE_SHARED != 0,
                    share_name: key.text("Share Name").unwrap_or_default(),
                    comment: key.text("Description").unwrap_or_default(),
                    location: key.text("Location").unwrap_or_default(),
                    ..Default::default()
                });
            }
        }
        let ports = Key::machine(&format!(r"{print}\Monitors\Standard TCP/IP Port\Ports"));
        for p in &mut printers {
            let Some(port) = ports.as_ref().and_then(|k| k.child(&p.port)) else { continue };
            p.host = port.text("HostName").or_else(|| port.text("IPAddress")).unwrap_or_default();
            p.port_number = port.number("PortNumber").unwrap_or(0);
            const LPR: u32 = 2;
            if port.number("Protocol") == Some(LPR) {
                p.lpr_queue = port.text("Queue").unwrap_or_default();
            }
        }

        let native = match Key::machine(&format!(r"{control}\Session Manager\Environment")).and_then(|k| k.text("PROCESSOR_ARCHITECTURE")).as_deref() {
            Some("ARM64") => "Windows ARM64",
            Some("x86") => "Windows NT x86",
            _ => "Windows x64",
        };
        let versions = Key::machine(&format!(r"{print}\Environments\{native}\Drivers")).map(|k| k.children()).unwrap_or_default();
        let mut drivers: Vec<Driver> = Vec::new();
        for p in printers.iter().filter(|p| !built_in(&p.driver)) {
            if !drivers.iter().any(|(n, _)| *n == p.driver) {
                let inf = versions.iter().find_map(|v| v.child(&p.driver)?.text("InfPath"));
                drivers.push((p.driver.clone(), inf.and_then(|i| self.driver_inf(&i))));
            }
        }

        // Printers shared by other computers are kept with each user.
        for (i, file) in self.user_hives.iter().filter(|h| h.is_file()).enumerate() {
            // One user's damaged file shouldn't lose the PC's own printers.
            let Ok(user) = Hive::load(&format!(r"HKU\SH_OLD_U{i}"), file) else { continue };
            for key in Key::user(&format!(r"{}\Printers\Connections", user.key())).map(|k| k.child_names()).unwrap_or_default() {
                let name = connection_name(&key);
                if !printers.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    printers.push(OldPrinter { name, connection: true, ..Default::default() });
                }
            }
        }
        printers.sort_by_key(|p| p.name.to_lowercase());
        Ok((printers, drivers))
    }

    /// Where a driver's .inf file is on this drive. The registry has it as the old PC saw it
    /// (`C:\Windows\System32\DriverStore\FileRepository\<package>\<file>.inf`). None when the
    /// package has no signature file, because Windows wouldn't install it on another PC.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn driver_inf(&self, saved: &str) -> Option<PathBuf> {
        let mut parts = saved.rsplit('\\');
        let (file, package, store) = (parts.next()?, parts.next()?, parts.next()?);
        if !store.eq_ignore_ascii_case("FileRepository") {
            return None;
        }
        let dir = self.dir.join("System32").join("DriverStore").join("FileRepository").join(package);
        let signed = std::fs::read_dir(&dir).ok()?.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("cat")));
        let inf = dir.join(file);
        (signed && inf.is_file()).then_some(inf)
    }
}

/// Drivers of the printers Windows makes itself on every PC (as in printers_backup.ps1).
fn built_in(driver: &str) -> bool {
    matches!(driver, "Microsoft Print To PDF" | "Microsoft Shared Fax Driver" | "Remote Desktop Easy Print")
        || driver.starts_with("Microsoft XPS Document Writer")
        || driver.starts_with("Send to Microsoft OneNote")
}

/// The registry keeps `\\server\printer` as `,,server,printer`.
#[cfg_attr(not(windows), allow(dead_code))]
fn connection_name(key: &str) -> String {
    key.replace(',', "\\")
}

/// printers.json as printers_restore.ps1 reads it, and the driver folders that go with it.
fn printers_json(printers: &[OldPrinter], drivers: &[Driver]) -> (String, Vec<(PathBuf, PathBuf)>) {
    let mut folders: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut saved_drivers = Vec::new();
    for (name, inf) in drivers {
        let package = inf.as_deref().and_then(|i| Some((i.parent()?, i.parent()?.file_name()?.to_string_lossy(), i.file_name()?.to_string_lossy())));
        let path = match package {
            Some((dir, folder, file)) => {
                if !folders.iter().any(|(from, _)| from == dir) {
                    folders.push((dir.to_path_buf(), Path::new("drivers").join(&*folder)));
                }
                format!("drivers\\{folder}\\{file}")
            }
            None => String::new(),
        };
        saved_drivers.push(serde_json::json!({ "Name": name, "Inf": path }));
    }
    let saved_printers: Vec<_> = printers
        .iter()
        .filter(|p| !built_in(&p.driver))
        .map(|p| {
            serde_json::json!({
                "Name": p.name, "Connection": p.connection, "Driver": p.driver, "Port": p.port,
                "Host": p.host, "PortNumber": p.port_number, "LprQueue": p.lpr_queue,
                "Shared": p.shared, "ShareName": p.share_name, "Comment": p.comment, "Location": p.location, "Settings": "",
            })
        })
        .collect();
    (format!("{:#}", serde_json::json!({ "Drivers": saved_drivers, "Printers": saved_printers })), folders)
}

fn printers_csv(printers: &[OldPrinter]) -> String {
    let mut out = String::from("\"Name\",\"DriverName\",\"PortName\",\"Network\",\"Shared\"\r\n");
    let yes_no = |b: bool| if b { "True" } else { "False" }.to_string();
    for p in printers {
        // The address is what's needed to add a network printer again.
        let port = if p.host.is_empty() || p.port.contains(&p.host) { p.port.clone() } else { format!("{} ({})", p.port, p.host) };
        let row = [p.name.clone(), p.driver.clone(), port, yes_no(p.connection), yes_no(p.shared)];
        out.push_str(&row.map(|f| format!("\"{}\"", f.replace('"', "\"\""))).join(","));
        out.push_str("\r\n");
    }
    out
}

#[cfg(windows)]
pub mod reg {
    use crate::locked::TempCopy;
    use std::path::Path;
    use std::process::Command;
    use windows_sys::Win32::System::Registry::*;

    /// A registry file opened under a temporary name, closed again when dropped. Keys opened in it
    /// must be dropped first, or Windows keeps the file open.
    pub struct Hive {
        name: String,
        /// Set when a copy had to be opened, deleted after closing it.
        _copy: Option<TempCopy>,
    }

    impl Hive {
        /// Its key's name, under HKEY_LOCAL_MACHINE or HKEY_USERS.
        pub fn key(&self) -> &str {
            self.name.split_once('\\').map_or(&self.name, |(_, key)| key)
        }

        pub fn load(name: &str, file: &Path) -> Result<Hive, String> {
            // Left over from an earlier run that didn't finish
            unload(name);
            // Still there: something is using it, so take another name.
            let name = if exists(name) { &format!("{name}_{}", std::process::id()) } else { name };
            let Err(why) = load(name, file) else { return Ok(Hive { name: name.to_string(), _copy: None }) };
            // Another program can have it open (backup and repair tools load these files too), or
            // the drive can't be written to. A copy has neither problem.
            let folder = format!("hive_{}", name.rsplit('\\').next().unwrap_or(name));
            let copied = TempCopy::new(file, &folder).map_err(|e| e.to_string()).and_then(|c| load(name, &c.file).map(|()| c));
            match copied {
                Ok(copy) => Ok(Hive { name: name.to_string(), _copy: Some(copy) }),
                Err(e) => Err(format!("Windows couldn't open the old registry file ({why}), nor a copy of it ({e}): \"{}\"", file.display())),
            }
        }
    }

    fn exists(name: &str) -> bool {
        match name.split_once('\\') {
            Some(("HKU", key)) => Key::user(key).is_some(),
            Some((_, key)) => Key::machine(key).is_some(),
            None => false,
        }
    }

    fn load(name: &str, file: &Path) -> Result<(), String> {
        let out = crate::system::hidden(Command::new("reg").args(["load", name]).arg(file)).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(crate::system::output_tail(&out)) }
    }

    impl Drop for Hive {
        fn drop(&mut self) {
            unload(&self.name);
        }
    }

    fn unload(name: &str) {
        let _ = crate::system::hidden(Command::new("reg").args(["unload", name])).output();
    }

    pub struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl Key {
        pub fn machine(path: &str) -> Option<Key> {
            Key::open(HKEY_LOCAL_MACHINE, path)
        }

        pub fn user(path: &str) -> Option<Key> {
            Key::open(HKEY_USERS, path)
        }

        /// A link to another key is opened as itself (it has no subkeys), not followed.
        fn open(parent: HKEY, path: &str) -> Option<Key> {
            let mut h = std::ptr::null_mut();
            let ok = unsafe { RegOpenKeyExW(parent, wide(path).as_ptr(), REG_OPTION_OPEN_LINK, KEY_READ, &mut h) } == 0;
            ok.then_some(Key(h))
        }

        pub fn child(&self, name: &str) -> Option<Key> {
            // An empty name would open this key again.
            if name.is_empty() { None } else { Key::open(self.0, name) }
        }

        pub fn child_names(&self) -> Vec<String> {
            let mut out = Vec::new();
            loop {
                // Key names have at most 255 characters.
                let mut buf = [0u16; 256];
                let mut len = buf.len() as u32;
                use std::ptr::{null, null_mut};
                if unsafe { RegEnumKeyExW(self.0, out.len() as u32, buf.as_mut_ptr(), &mut len, null(), null_mut(), null_mut(), null_mut()) } != 0 {
                    return out;
                }
                out.push(String::from_utf16_lossy(&buf[..len as usize]));
            }
        }

        pub fn children(&self) -> Vec<Key> {
            self.child_names().iter().filter_map(|n| self.child(n)).collect()
        }

        /// A text value (None when it's missing or empty).
        pub fn text(&self, value: &str) -> Option<String> {
            let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
            let v = wide(value);
            let mut size = 0u32;
            let none = std::ptr::null_mut();
            unsafe {
                if RegGetValueW(self.0, std::ptr::null(), v.as_ptr(), flags, none, std::ptr::null_mut(), &mut size) != 0 {
                    return None;
                }
                let mut buf = vec![0u16; (size as usize).div_ceil(2)];
                if RegGetValueW(self.0, std::ptr::null(), v.as_ptr(), flags, none, buf.as_mut_ptr().cast(), &mut size) != 0 {
                    return None;
                }
                let text = String::from_utf16_lossy(&buf);
                Some(text.split('\0').next().unwrap_or("").trim().to_string()).filter(|t| !t.is_empty())
            }
        }

        pub fn number(&self, value: &str) -> Option<u32> {
            let (mut n, mut size) = (0u32, 4u32);
            let ok = unsafe { RegGetValueW(self.0, std::ptr::null(), wide(value).as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut n as *mut u32).cast(), &mut size) } == 0;
            ok.then_some(n)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn office() -> OldPrinter {
        OldPrinter {
            name: "Office \"big\"".into(),
            driver: "HP Universal".into(),
            port: "Reception".into(),
            host: "192.0.2.10".into(),
            port_number: 9100,
            shared: true,
            share_name: "Office".into(),
            ..Default::default()
        }
    }

    #[test]
    fn list_shows_the_address() {
        let ip = OldPrinter { name: "B".into(), port: "IP_192.0.2.11".into(), host: "192.0.2.11".into(), ..Default::default() };
        let csv = printers_csv(&[office(), ip]);
        assert!(csv.contains("\"Office \"\"big\"\"\",\"HP Universal\",\"Reception (192.0.2.10)\",\"False\",\"True\"\r\n"));
        assert!(csv.contains("\"IP_192.0.2.11\""));
        assert_eq!(connection_name(",,server,Front desk"), r"\\server\Front desk");
    }

    #[test]
    fn setup_leaves_out_windows_own_printers() {
        let pdf = OldPrinter { name: "PDF".into(), driver: "Microsoft Print To PDF".into(), ..Default::default() };
        let shared = OldPrinter { name: r"\\server\p".into(), connection: true, ..Default::default() };
        let inf = Path::new("repo").join("hp.inf_amd64_1").join("hp.inf");
        let drivers = [("HP Universal".to_string(), Some(inf.clone())), ("HP Two".into(), Some(inf)), ("Canon".into(), None)];
        let (json, folders) = printers_json(&[office(), pdf, shared], &drivers);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["Printers"].as_array().unwrap().len(), 2);
        assert_eq!(v["Printers"][0]["Host"], "192.0.2.10");
        assert_eq!(v["Printers"][1]["Connection"], true);
        assert_eq!(v["Drivers"][0]["Inf"], r"drivers\hp.inf_amd64_1\hp.inf");
        assert_eq!(v["Drivers"][2]["Inf"], "");
        assert_eq!(folders, vec![(Path::new("repo").join("hp.inf_amd64_1"), Path::new("drivers").join("hp.inf_amd64_1"))]);
    }

    #[test]
    fn only_signed_drivers_are_taken() {
        let dir = std::env::temp_dir().join(format!("sh_oldwin_{}", std::process::id()));
        let package = dir.join("System32").join("DriverStore").join("FileRepository").join("hp.inf_amd64_1");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("hp.inf"), "x").unwrap();
        let old = OldWindows { dir: dir.clone(), user_hives: vec![] };
        let saved = r"C:\Windows\System32\DriverStore\FileRepository\hp.inf_amd64_1\hp.inf";
        assert_eq!(old.driver_inf(saved), None);
        std::fs::write(package.join("hp.cat"), "x").unwrap();
        assert_eq!(old.driver_inf(saved), Some(package.join("hp.inf")));
        assert_eq!(old.driver_inf(r"C:\Windows\INF\oem1.inf"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Changes this PC's printers, so it only runs when asked for (as administrator). Copies this
    /// PC's registry files to a folder laid out like an old drive, and reads them back from there.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn reads_a_windows_that_is_not_running() {
        let ps = |s: &str| crate::system::run_powershell(s).unwrap().trim().to_string();
        let drive = std::env::temp_dir().join("sh_old_drive");
        let _ = std::fs::remove_dir_all(&drive);
        let old = OldWindows { dir: drive.join("Windows"), user_hives: vec![drive.join(r"Users\Sam\NTUSER.DAT")] };
        std::fs::create_dir_all(old.config("")).unwrap();
        std::fs::create_dir_all(drive.join(r"Users\Sam")).unwrap();
        // One printer on a network port with a slash in its driver's name, and one shared by a server.
        ps("Add-PrinterDriver -Name 'Generic / Text Only'; Add-PrinterPort -Name 'SH_Old' -PrinterHostAddress 192.0.2.20 -PortNumber 9101; \
            Add-Printer -Name 'SH Öld (1)' -DriverName 'Generic / Text Only' -PortName 'SH_Old' -Comment 'hello' -Location 'Lobby'; \
            Set-Printer -Name 'SH Öld (1)' -Shared $true -ShareName 'shold'; \
            New-Item 'HKCU:\\Printers\\Connections\\,,sh-server,Front desk' -Force | Out-Null; Start-Sleep 2");
        for (key, file) in [(r"HKLM\SYSTEM", old.config("SYSTEM")), (r"HKLM\SOFTWARE", old.software_hive()), ("HKCU", old.user_hives[0].clone())] {
            assert!(std::process::Command::new("reg").args(["save", key]).arg(&file).arg("/y").status().unwrap().success(), "{key}");
        }
        // The driver's package, with a stand-in for the signature file other makers' packages have.
        let inf = PathBuf::from(ps("(Get-PrinterDriver -Name 'Generic / Text Only').InfPath"));
        let package = inf.parent().unwrap();
        let copy = old.dir.join(r"System32\DriverStore\FileRepository").join(package.file_name().unwrap());
        std::fs::create_dir_all(&copy).unwrap();
        for f in std::fs::read_dir(package).unwrap().flatten().filter(|f| f.path().is_file()) {
            std::fs::copy(f.path(), copy.join(f.file_name())).unwrap();
        }
        std::fs::write(copy.join("test.cat"), "x").unwrap();
        let live = ps("(Get-Printer | Where-Object Type -eq 'Local' | Sort-Object Name).Name -join '|'");
        ps("Remove-Item -LiteralPath 'HKCU:\\Printers\\Connections\\,,sh-server,Front desk'; Remove-Printer -Name 'SH Öld (1)'; Restart-Service Spooler -Force; Start-Sleep 3; Remove-PrinterPort -Name 'SH_Old'");

        let (printers, _) = old.printers().unwrap();
        println!("{printers:#?}");
        let mut names: Vec<&str> = printers.iter().filter(|p| !p.connection).map(|p| p.name.as_str()).collect();
        let mut live: Vec<&str> = live.split('|').collect();
        names.sort();
        live.sort();
        assert_eq!(names, live);
        let p = printers.iter().find(|p| p.name == "SH Öld (1)").unwrap();
        assert_eq!((p.driver.as_str(), p.port.as_str(), p.host.as_str(), p.port_number), ("Generic / Text Only", "SH_Old", "192.0.2.20", 9101));
        assert_eq!((p.shared, p.share_name.as_str(), p.comment.as_str(), p.location.as_str()), (true, "shold", "hello", "Lobby"));
        assert!(printers.iter().any(|p| p.connection && p.name == r"\\sh-server\Front desk"));

        // The same key and edition as Windows itself reports.
        let body = |s: String| s.split_once('\n').unwrap().1.to_string();
        let key = old.product_key_report().unwrap();
        println!("{key}");
        assert_eq!(body(key), body(crate::creds::product_key_report()));
        assert!(crate::system::installed_software_csv_offline(&old.software_hive(), &old.user_hives).unwrap().contains("Git"));

        // Nothing stays open, and the saved setup restores.
        assert!(!ps("reg query HKLM; reg query HKU").contains("SH_OLD"));
        let found = old.gather(Gen::Printers).unwrap();
        assert_eq!(found.folders.len(), 1);
        let to = found.staging.join(&found.folders[0].1);
        std::fs::create_dir_all(&to).unwrap();
        std::fs::copy(copy.join(inf.file_name().unwrap()), to.join(inf.file_name().unwrap())).unwrap();
        let msg = crate::system::restore_printers(&found.staging).unwrap_or_else(|e| e);
        println!("{msg}");
        // (The server doesn't exist, so its printer can't be added.)
        assert!(msg.contains("put back SH Öld (1)"));
        assert_eq!(ps("$p = Get-Printer -Name 'SH Öld (1)'; $o = Get-PrinterPort -Name 'SH_Old'; \"$($p.DriverName)|$($p.ShareName)|$($p.Location)|$($o.PrinterHostAddress)|$($o.PortNumber)\""), "Generic / Text Only|shold|Lobby|192.0.2.20|9101");
    }
}
