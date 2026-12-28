//! Reads a Windows registry file (NTUSER.DAT, SYSTEM, SOFTWARE) directly, without Windows opening
//! it. That needs no administrator rights and changes nothing on the drive, so it also works for
//! other people's profiles and for a drive from another PC. Only what's needed is read: these
//! files can be hundreds of MB.

use crate::locked::{self, ReadSeek};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Where the first block of keys starts. Every position in the file counts from here.
const BASE: u64 = 0x1000;
/// Larger pieces than this are a damaged file.
const MAX_CELL: u32 = 1 << 20;

pub struct Hive {
    file: Box<dyn ReadSeek>,
    root: u32,
}

/// A key's record: where its subkeys and values are listed.
struct Key {
    name: String,
    subkeys: u32,
    values: u32,
    value_count: u32,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Names are stored one byte a letter when they fit, else as UTF-16.
fn name_at(b: &[u8], at: usize, len: usize, one_byte: bool) -> Option<String> {
    let raw = b.get(at..at + len)?;
    Some(if one_byte { raw.iter().map(|c| *c as char).collect() } else { utf16(raw) })
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Hive {
    /// None when the file isn't there, isn't a registry file, or is locked and can't be read anyway.
    pub fn open(path: &Path) -> Option<Hive> {
        let mut file = locked::open(path).ok()?;
        let mut head = [0u8; 0x28];
        file.read_exact(&mut head).ok()?;
        if &head[..4] != b"regf" {
            return None;
        }
        Some(Hive { file, root: u32_at(&head, 0x24)? })
    }

    fn cell(&mut self, at: u32) -> Option<Vec<u8>> {
        self.file.seek(SeekFrom::Start(BASE + at as u64)).ok()?;
        let mut size = [0u8; 4];
        self.file.read_exact(&mut size).ok()?;
        // Pieces in use have a negative size.
        let size = i32::from_le_bytes(size).unsigned_abs();
        if !(8..=MAX_CELL).contains(&size) {
            return None;
        }
        let mut data = vec![0u8; size as usize - 4];
        self.file.read_exact(&mut data).ok()?;
        Some(data)
    }

    fn key(&mut self, at: u32) -> Option<Key> {
        let c = self.cell(at)?;
        if !c.starts_with(b"nk") {
            return None;
        }
        let one_byte = u16_at(&c, 2)? & 0x20 != 0;
        Some(Key {
            name: name_at(&c, 0x4C, u16_at(&c, 0x48)? as usize, one_byte)?,
            subkeys: if u32_at(&c, 0x14)? == 0 { u32::MAX } else { u32_at(&c, 0x1C)? },
            value_count: u32_at(&c, 0x24)?,
            values: u32_at(&c, 0x28)?,
        })
    }

    /// The positions of a key's subkeys. Long lists are split into a list of lists.
    fn subkeys(&mut self, list: u32, nested: bool) -> Vec<u32> {
        let Some(c) = (if list == u32::MAX { None } else { self.cell(list) }) else { return Vec::new() };
        let count = u16_at(&c, 2).unwrap_or(0) as usize;
        let step = match c.get(..2) {
            Some(b"lf" | b"lh") => 8,
            Some(b"li" | b"ri") => 4,
            _ => return Vec::new(),
        };
        let found: Vec<u32> = (0..count).filter_map(|i| u32_at(&c, 4 + i * step)).collect();
        if !c.starts_with(b"ri") {
            return found;
        }
        if nested {
            return Vec::new();
        }
        found.into_iter().flat_map(|l| self.subkeys(l, true)).collect()
    }

    fn find(&mut self, path: &str) -> Option<Key> {
        let mut key = self.key(self.root)?;
        for part in path.split('\\').filter(|p| !p.is_empty()) {
            let children = self.subkeys(key.subkeys, false);
            key = children.into_iter().find_map(|c| self.key(c).filter(|k| same(&k.name, part)))?;
        }
        Some(key)
    }

    /// A value's type and data.
    fn value(&mut self, path: &str, name: &str) -> Option<(u32, Vec<u8>)> {
        let key = self.find(path)?;
        if key.value_count == 0 {
            return None;
        }
        let list = self.cell(key.values)?;
        for i in 0..key.value_count as usize {
            let Some(v) = u32_at(&list, i * 4).and_then(|at| self.cell(at)) else { continue };
            if !v.starts_with(b"vk") {
                continue;
            }
            let one_byte = u16_at(&v, 0x10)? & 1 != 0;
            if !name_at(&v, 0x14, u16_at(&v, 2)? as usize, one_byte).is_some_and(|n| same(&n, name)) {
                continue;
            }
            let (size, kind) = (u32_at(&v, 4)?, u32_at(&v, 0xC)?);
            // Up to four bytes are kept in the record itself.
            let data = if size & 0x8000_0000 != 0 {
                v.get(8..8 + (size & 0x7FFF_FFFF).min(4) as usize)?.to_vec()
            } else {
                let mut d = self.cell(u32_at(&v, 8)?)?;
                d.truncate(size as usize);
                d
            };
            return Some((kind, data));
        }
        None
    }

    /// A text value as stored (`%VARS%` not expanded). None when it's missing or empty.
    pub fn text(&mut self, path: &str, name: &str) -> Option<String> {
        let (kind, data) = self.value(path, name)?;
        if !matches!(kind, 1 | 2) {
            return None;
        }
        Some(utf16(&data).split('\0').next().unwrap_or("").trim().to_string()).filter(|t| !t.is_empty())
    }

    pub fn number(&mut self, path: &str, name: &str) -> Option<u32> {
        let (kind, data) = self.value(path, name)?;
        if kind == 4 { u32_at(&data, 0) } else { None }
    }
}

/// Makes small registry files for the tests here and in other modules.
#[cfg(test)]
pub mod testing {
    /// (key path, value name, text)
    pub fn hive(values: &[(&str, &str, &str)]) -> Vec<u8> {
        #[derive(Default)]
        struct Node<'a> {
            name: &'a str,
            children: Vec<Node<'a>>,
            values: Vec<(&'a str, &'a str)>,
        }
        fn cell(out: &mut Vec<u8>, data: &[u8]) -> u32 {
            let at = out.len() as u32;
            let size = (data.len() + 4).div_ceil(8) * 8;
            out.extend((-(size as i32)).to_le_bytes());
            out.extend(data);
            out.resize(at as usize + size, 0);
            at
        }
        fn offsets(items: &[u32]) -> Vec<u8> {
            items.iter().flat_map(|o| o.to_le_bytes()).collect()
        }
        fn write(out: &mut Vec<u8>, node: &Node) -> u32 {
            let children: Vec<u32> = node.children.iter().map(|c| write(out, c)).collect();
            let values: Vec<u32> = node
                .values
                .iter()
                .map(|(name, text)| {
                    let data: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
                    let at = cell(out, &data);
                    let mut vk = b"vk".to_vec();
                    vk.extend((name.len() as u16).to_le_bytes());
                    vk.extend((data.len() as u32).to_le_bytes());
                    vk.extend(at.to_le_bytes());
                    vk.extend(1u32.to_le_bytes());
                    vk.extend([1, 0, 0, 0]);
                    vk.extend(name.as_bytes());
                    cell(out, &vk)
                })
                .collect();
            // A list of lists, as Windows writes for keys with many subkeys.
            let mut li = b"li".to_vec();
            li.extend((children.len() as u16).to_le_bytes());
            li.extend(offsets(&children));
            let li = cell(out, &li);
            let mut ri = b"ri".to_vec();
            ri.extend(1u16.to_le_bytes());
            ri.extend(li.to_le_bytes());
            let ri = cell(out, &ri);
            let list = cell(out, &offsets(&values));
            let mut nk = vec![0u8; 0x4C];
            nk[..2].copy_from_slice(b"nk");
            nk[2] = 0x20;
            nk[0x14..0x18].copy_from_slice(&(children.len() as u32).to_le_bytes());
            nk[0x1C..0x20].copy_from_slice(&ri.to_le_bytes());
            nk[0x24..0x28].copy_from_slice(&(values.len() as u32).to_le_bytes());
            nk[0x28..0x2C].copy_from_slice(&list.to_le_bytes());
            nk[0x48..0x4A].copy_from_slice(&(node.name.len() as u16).to_le_bytes());
            nk.extend(node.name.as_bytes());
            cell(out, &nk)
        }
        let mut root = Node { name: "ROOT", ..Default::default() };
        for (path, name, text) in values {
            let mut node = &mut root;
            for part in path.split('\\') {
                let i = node.children.iter().position(|c| c.name == part).unwrap_or_else(|| {
                    node.children.push(Node { name: part, ..Default::default() });
                    node.children.len() - 1
                });
                node = &mut node.children[i];
            }
            node.values.push((name, text));
        }
        let mut cells = vec![0u8; 0x20];
        let root = write(&mut cells, &root);
        let mut file = vec![0u8; super::BASE as usize];
        file[..4].copy_from_slice(b"regf");
        file[0x24..0x28].copy_from_slice(&root.to_le_bytes());
        file.extend(cells);
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values_and_survives_damage() {
        let path = std::env::temp_dir().join(format!("sh_hive_{}", std::process::id()));
        let bytes = testing::hive(&[(r"Control Panel\Desktop", "WallPaper", r"C:\a.jpg"), (r"Control Panel\Mouse", "Speed", "1"), ("Software", "Empty", "")]);
        std::fs::write(&path, &bytes).unwrap();
        let mut h = Hive::open(&path).unwrap();
        assert_eq!(h.text(r"control panel\DESKTOP", "Wallpaper").as_deref(), Some(r"C:\a.jpg"));
        assert_eq!(h.text(r"Control Panel\Mouse", "Speed").as_deref(), Some("1"));
        assert_eq!(h.text("Software", "Empty"), None);
        assert_eq!(h.text(r"Control Panel\Nothing", "x"), None);
        // Cut short or overwritten anywhere, it must not panic.
        for cut in (0..bytes.len()).step_by(37) {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            let _ = Hive::open(&path).and_then(|mut h| h.text(r"Control Panel\Desktop", "WallPaper"));
            let mut bad = bytes.clone();
            bad[cut..].iter_mut().take(9).for_each(|b| *b = 0xFF);
            std::fs::write(&path, &bad).unwrap();
            let _ = Hive::open(&path).and_then(|mut h| h.text(r"Control Panel\Desktop", "WallPaper"));
        }
        let _ = std::fs::remove_file(&path);
    }

    /// The registry files Windows itself writes give the same answers as Windows.
    #[cfg(windows)]
    #[test]
    fn reads_what_windows_saved() {
        let dir = std::env::temp_dir().join(format!("sh_hive_win_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (key, file) in [(r"HKLM\SYSTEM", "SYSTEM"), (r"HKLM\SOFTWARE\Microsoft\Windows NT", "NT"), ("HKCU", "NTUSER.DAT")] {
            let ok = std::process::Command::new("reg").args(["save", key]).arg(dir.join(file)).arg("/y").output().unwrap().status.success();
            assert!(ok, "{key} (needs administrator)");
        }
        let mut system = Hive::open(&dir.join("SYSTEM")).unwrap();
        let set = system.number("Select", "Current").unwrap();
        let name = system.text(&format!(r"ControlSet{set:03}\Control\ComputerName\ComputerName"), "ComputerName").unwrap();
        assert!(name.eq_ignore_ascii_case(&std::env::var("COMPUTERNAME").unwrap()), "{name}");
        assert!(Hive::open(&dir.join("NT")).unwrap().text("CurrentVersion", "ProductName").unwrap().contains("Windows"));
        let shell = r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
        assert!(Hive::open(&dir.join("NTUSER.DAT")).unwrap().text(shell, "Personal").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
