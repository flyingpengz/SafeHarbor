//! Which PC the files come from: its name, model, serial number and Windows version. For a Windows
//! that isn't running (on a rescue disk, or a drive from another PC) they're read from its registry
//! files: asking Windows would describe the rescue disk or this PC instead.

use crate::hive::Hive;
use crate::system;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PcInfo {
    pub name: String,
    pub maker: String,
    pub model: String,
    pub serial: String,
    pub windows: String,
}

impl PcInfo {
    /// "HP Laptop 17, serial number 5CG..., Windows 11 Home 25H2" (empty when nothing is known).
    pub fn details(&self) -> String {
        let model = if self.model.to_lowercase().starts_with(&self.maker.to_lowercase()) { self.model.clone() } else { format!("{} {}", self.maker, self.model) };
        let serial = if self.serial.is_empty() { String::new() } else { format!("serial number {}", self.serial) };
        [model.trim(), &serial, &self.windows].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    }

    /// The PC SafeHarbor is running on.
    pub fn running() -> PcInfo {
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut pc = PcInfo { name: system::computer_name(), ..Default::default() };
        #[cfg(windows)]
        {
            use crate::creds::reg_sz;
            let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
            pc.windows = windows_name(|v| reg_sz(nt, v));
            if let Some(b) = firmware() {
                (pc.maker, pc.model, pc.serial) = b;
            }
        }
        pc
    }

    /// The PC a Windows folder belongs to. None when its registry files can't be read.
    pub fn of_windows(dir: &Path) -> Option<PcInfo> {
        // The name is asked for on every redraw: read it again only when the file has changed.
        type Seen = (PathBuf, SystemTime, Option<PcInfo>);
        static LAST: Mutex<Option<Seen>> = Mutex::new(None);
        let file = dir.join("System32").join("config").join("SYSTEM");
        let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
        let mut last = LAST.lock().unwrap();
        if let Some((_, _, pc)) = last.as_ref().filter(|(f, t, _)| *f == file && *t == changed) {
            return pc.clone();
        }
        // The printer and Windows key items make Windows open the file for a moment, which touches
        // its date and keeps it from being read: what was read before still holds.
        let pc = Self::read(&file).or_else(|| last.take().filter(|(f, ..)| *f == file)?.2);
        pc.as_ref()?;
        *last = Some((file, changed, pc.clone()));
        pc
    }

    fn read(system: &Path) -> Option<PcInfo> {
        let mut h = Hive::open(system)?;
        let control = format!(r"ControlSet{:03}\Control", h.number("Select", "Current").unwrap_or(1));
        let name = h.text(&format!(r"{control}\ComputerName\ComputerName"), "ComputerName")?;
        // Windows can leave the first of these out of the file: it's filled in at every start.
        let info = format!(r"{control}\SystemInformation");
        let last = h.text("HardwareConfig", "LastConfig").map(|id| format!(r"HardwareConfig\{id}"));
        let mut hardware = |v: &str| h.text(&info, v).or_else(|| h.text(last.as_ref()?, v)).map(real).unwrap_or_default();
        let (maker, model) = (hardware("SystemManufacturer"), hardware("SystemProductName"));
        let windows = Hive::open(&system.with_file_name("SOFTWARE")).map(|mut s| windows_name(|v| s.text(r"Microsoft\Windows NT\CurrentVersion", v))).unwrap_or_default();
        // The serial number is only in the PC's own firmware: that's the same PC on a rescue disk,
        // unless the drive came from another one.
        let serial = firmware().filter(|f| system::is_winpe() && !model.is_empty() && f.0 == maker && f.1 == model).map(|f| f.2).unwrap_or_default();
        Some(PcInfo { name, maker, model, serial, windows })
    }
}

/// What PC makers leave in when they don't fill in a field.
fn real(text: String) -> String {
    let t = text.trim();
    let filler = ["to be filled by o.e.m.", "system manufacturer", "system product name", "system serial number", "default string", "not specified", "none", "o.e.m."];
    if filler.contains(&t.to_lowercase().as_str()) { String::new() } else { t.to_string() }
}

/// "Windows 11 Home 25H2 (build 26300)". Windows 11 still calls itself Windows 10 in the registry.
fn windows_name(mut value: impl FnMut(&str) -> Option<String>) -> String {
    let Some(mut name) = value("ProductName") else { return String::new() };
    let build = value("CurrentBuild").unwrap_or_default();
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        name = name.replacen("Windows 10", "Windows 11", 1);
    }
    if let Some(version) = value("DisplayVersion") {
        name = format!("{name} {version}");
    }
    if build.is_empty() { name } else { format!("{name} (build {build})") }
}

/// This PC's (maker, model, serial number), from its firmware.
fn firmware() -> Option<(String, String, String)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
        const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
        let mut data = vec![0u8; size as usize];
        let got = unsafe { GetSystemFirmwareTable(RSMB, 0, data.as_mut_ptr().cast(), size) };
        // Eight bytes of version and length come before the tables.
        system_table(data.get(8..got.min(size) as usize)?)
    }
    #[cfg(not(windows))]
    None
}

/// The "system information" record of the SMBIOS tables.
#[cfg_attr(not(windows), allow(dead_code))]
fn system_table(mut t: &[u8]) -> Option<(String, String, String)> {
    loop {
        let (kind, len) = (*t.first()?, *t.get(1)? as usize);
        let fields = t.get(..len.max(4))?;
        // The record's texts follow it, each ending in a zero, with one more zero after the last.
        let texts = t.get(len.max(4)..)?;
        let end = texts.windows(2).position(|w| w == [0, 0])?;
        if kind == 1 {
            let list: Vec<&[u8]> = texts[..end].split(|b| *b == 0).collect();
            let text = |at: usize| {
                let n = fields.get(at).copied().unwrap_or(0) as usize;
                n.checked_sub(1).and_then(|i| list.get(i)).map(|b| real(String::from_utf8_lossy(b).to_string())).unwrap_or_default()
            };
            return Some((text(4), text(5), text(7)));
        }
        t = &texts[end + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_pc_from_its_drive() {
        let dir = std::env::temp_dir().join(format!("sh_pc_{}", std::process::id()));
        let config = dir.join("System32").join("config");
        std::fs::create_dir_all(&config).unwrap();
        assert_eq!(PcInfo::of_windows(&dir), None);
        let control = r"ControlSet001\Control";
        std::fs::write(
            config.join("SYSTEM"),
            crate::hive::testing::hive(&[
                (&format!(r"{control}\ComputerName\ComputerName"), "ComputerName", "FRONT-DESK"),
                (&format!(r"{control}\SystemInformation"), "SystemManufacturer", "HP"),
                ("HardwareConfig", "LastConfig", "{1}"),
                (r"HardwareConfig\{1}", "SystemProductName", "HP Laptop 17"),
            ]),
        )
        .unwrap();
        let nt = r"Microsoft\Windows NT\CurrentVersion";
        std::fs::write(config.join("SOFTWARE"), crate::hive::testing::hive(&[(nt, "ProductName", "Windows 10 Home"), (nt, "CurrentBuild", "26300"), (nt, "DisplayVersion", "25H2")])).unwrap();
        let pc = PcInfo::of_windows(&dir).unwrap();
        assert_eq!(pc.name, "FRONT-DESK");
        assert_eq!(pc.details(), "HP Laptop 17, Windows 11 Home 25H2 (build 26300)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_firmware_table() {
        let mut t = vec![0, 5, 0, 0, 1];
        t.extend(b"BIOS\0\0");
        t.extend([1, 8, 1, 0, 1, 2, 0, 3]);
        t.extend(b"HP\0HP Laptop 17\0ABC123\0\0");
        assert_eq!(system_table(&t), Some(("HP".into(), "HP Laptop 17".into(), "ABC123".into())));
        assert_eq!(system_table(&t[..20]), None);
    }
}
