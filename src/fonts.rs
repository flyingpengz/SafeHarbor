//! Fonts people or programs added, as opposed to the ones every Windows has.

use std::path::{Path, PathBuf};

fn is_font(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|x| ["ttf", "ttc", "otf", "otc", "fon"].iter().any(|k| x.eq_ignore_ascii_case(k)))
}

/// Is this a Windows' own font folder (`<drive>\Windows\Fonts`)?
pub fn is_windows_fonts(dir: &Path) -> bool {
    dir.to_string_lossy().trim_end_matches('\\').to_lowercase().ends_with("\\windows\\fonts")
}

/// The font files in a folder that didn't come with Windows. Windows keeps a second link to each
/// of its own files in WinSxS, and files that were added have just the one.
pub fn added(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| is_font(n) && links(&dir.join(n)).is_none_or(|l| l < 2))
        .collect()
}

/// The added fonts that `to` doesn't have. Ones it has may be in use and can't be replaced.
pub fn missing(from: &Path, to: &Path) -> Vec<String> {
    added(from).into_iter().filter(|n| !to.join(n).exists()).collect()
}

/// How many names the file has on its drive.
fn links(file: &Path) -> Option<u32> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
        let f = std::fs::File::open(file).ok()?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        (unsafe { GetFileInformationByHandle(f.as_raw_handle().cast(), &mut info) } != 0).then_some(info.nNumberOfLinks)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(file).ok().map(|m| m.nlink() as u32)
    }
}

/// Copied fonts only show up in programs once Windows has them in its list. `from` is where they
/// were copied from. `for_everyone`: Windows' own font folder, else the signed-in user's.
pub fn register(from: &Path, for_everyone: bool) -> Result<String, String> {
    let dir = if for_everyone {
        PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts")
    } else {
        PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Fonts")
    };
    let names: Vec<String> = added(from).into_iter().filter(|n| dir.join(n).is_file()).collect();
    #[cfg(windows)]
    {
        let n = windows::register(&dir, &names, for_everyone)?;
        Ok(format!("Fonts: {n} added to Windows"))
    }
    #[cfg(not(windows))]
    {
        let _ = names;
        Err("only available on Windows".into())
    }
}

#[cfg(windows)]
mod windows {
    use std::path::Path;
    use windows_sys::Win32::Graphics::Gdi::AddFontResourceW;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_FONTCHANGE};

    const LIST: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The list's (name, file) pairs.
    fn listed(key: HKEY) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for i in 0.. {
            let (mut name, mut data) = (vec![0u16; 512], vec![0u16; 1024]);
            let (mut name_len, mut size) = (name.len() as u32, (data.len() * 2) as u32);
            let r = unsafe { RegEnumValueW(key, i, name.as_mut_ptr(), &mut name_len, std::ptr::null(), std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut size) };
            match r {
                0 => {
                    let file = String::from_utf16_lossy(&data[..size as usize / 2]);
                    out.push((String::from_utf16_lossy(&name[..name_len as usize]), file.trim_end_matches('\0').to_string()));
                }
                // One entry too long to read doesn't end the list.
                234 => continue,
                _ => break,
            }
        }
        out
    }

    pub fn register(dir: &Path, names: &[String], for_everyone: bool) -> Result<usize, String> {
        let hive = if for_everyone { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        let mut key = std::ptr::null_mut();
        let r = unsafe { RegCreateKeyExW(hive, wide(LIST).as_ptr(), 0, std::ptr::null(), 0, KEY_READ | KEY_WRITE, std::ptr::null(), &mut key, std::ptr::null_mut()) };
        if r != 0 {
            return Err(format!("Fonts: Windows didn't allow adding them ({}). Run SafeHarbor as administrator and restore them again", std::io::Error::from_raw_os_error(r as i32)));
        }
        let mut list = listed(key);
        let mut count = 0;
        for file in names {
            let path = dir.join(file).to_string_lossy().to_string();
            if list.iter().any(|(_, f)| f.eq_ignore_ascii_case(file) || f.eq_ignore_ascii_case(&path)) {
                continue;
            }
            // Programs take the font's name from the file; this one only has to be unique.
            let stem = Path::new(file).file_stem().unwrap_or_default().to_string_lossy().to_string();
            let kind = if file.to_lowercase().ends_with(".fon") { "" } else { " (TrueType)" };
            let mut name = format!("{stem}{kind}");
            if list.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                name = format!("{file}{kind}");
            }
            // Fonts in Windows' own folder are listed without the folder.
            let data = wide(if for_everyone { file } else { &path });
            let r = unsafe { RegSetValueExW(key, wide(&name).as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
            if r == 0 {
                unsafe { AddFontResourceW(wide(&path).as_ptr()) };
                list.push((name, file.clone()));
                count += 1;
            }
        }
        unsafe {
            RegCloseKey(key);
            if count > 0 {
                SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, 0, 0, SMTO_ABORTIFHUNG, 1000, std::ptr::null_mut());
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_added_fonts() {
        let base = std::env::temp_dir().join(format!("sh_fonts_{}", std::process::id()));
        let (fonts, store, new) = (base.join("Fonts"), base.join("WinSxS"), base.join("new"));
        for d in [&fonts, &store, &new] {
            std::fs::create_dir_all(d).unwrap();
        }
        for f in ["arial.ttf", "Mine.otf", "Other.TTF", "desktop.ini"] {
            std::fs::write(fonts.join(f), "x").unwrap();
        }
        std::fs::hard_link(fonts.join("arial.ttf"), store.join("arial.ttf")).unwrap();
        std::fs::write(new.join("Mine.otf"), "x").unwrap();
        let mut found = added(&fonts);
        found.sort();
        assert_eq!(found, ["Mine.otf", "Other.TTF"]);
        assert_eq!(missing(&fonts, &new), ["Other.TTF"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// On a real Windows, its own fonts are recognized and an added one is found and listed.
    #[cfg(windows)]
    #[test]
    fn windows_own_fonts_are_left_out() {
        let dir = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("Fonts");
        let found = added(&dir);
        println!("fonts that didn't come with Windows: {found:?}");
        for own in ["arial.ttf", "segoeui.ttf", "consola.ttf", "times.ttf"] {
            assert!(dir.join(own).is_file() && !found.iter().any(|f| f.eq_ignore_ascii_case(own)), "{own}");
        }
        let from = std::env::temp_dir().join(format!("sh_fonts_new_{}", std::process::id()));
        std::fs::create_dir_all(&from).unwrap();
        let name = "shtestfont.ttf";
        std::fs::copy(dir.join("arial.ttf"), from.join(name)).unwrap();
        let user = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(r"Microsoft\Windows\Fonts");
        std::fs::create_dir_all(&user).unwrap();
        for (to, everyone) in [(&dir, true), (&user, false)] {
            assert_eq!(missing(&from, to), [name]);
            std::fs::copy(from.join(name), to.join(name)).unwrap();
            assert!(added(to).iter().any(|f| f == name));
            assert_eq!(register(&from, everyone).unwrap(), "Fonts: 1 added to Windows");
            assert_eq!(register(&from, everyone).unwrap(), "Fonts: 0 added to Windows");
        }
        let _ = std::fs::remove_dir_all(&from);
    }
}
