//! Programs that are open while their files are being put back. Windows won't replace a file a
//! program has open ("access is denied"), and what does get replaced can be lost when the program
//! saves its own copy again. Browsers are the usual ones: Microsoft Edge keeps running in the
//! background from the first sign-in, with no window to show for it.

use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Program {
    pub name: &'static str,
    /// Its processes, without ".exe".
    processes: &'static [&'static str],
    /// Part of the program's path, when others use the same process name.
    folder: Option<&'static str>,
    /// The catalog items whose files it uses.
    items: &'static [&'static str],
}

const fn program(name: &'static str, processes: &'static [&'static str], items: &'static [&'static str]) -> Program {
    Program { name, processes, folder: None, items }
}

const fn program_in(name: &'static str, processes: &'static [&'static str], folder: &'static str, items: &'static [&'static str]) -> Program {
    Program { name, processes, folder: Some(folder), items }
}

/// Not here, because closing them does harm: remote control programs and VPNs (the person may be
/// working through them) and screen readers. Lively Wallpaper is closed and started again by the
/// job itself (see lively.rs).
const PROGRAMS: &[Program] = &[
    program("Microsoft Edge", &["msedge"], &["Edge"]),
    program_in("Google Chrome", &["chrome"], "\\Google\\Chrome", &["Chrome"]),
    program_in("Chromium", &["chrome"], "\\Chromium\\", &["Chromium"]),
    program("Mozilla Firefox", &["firefox"], &["Firefox"]),
    program_in("Opera", &["opera"], "\\Opera\\", &["Opera"]),
    program_in("Opera GX", &["opera"], "\\Opera GX\\", &["OperaGX"]),
    program("Brave", &["brave"], &["Brave"]),
    program("Vivaldi", &["vivaldi"], &["Vivaldi"]),
    program("SeaMonkey", &["seamonkey"], &["SeaMonkey"]),
    program("Waterfox", &["waterfox"], &["Waterfox"]),
    program("LibreWolf", &["librewolf"], &["LibreWolf"]),
    program("Pale Moon", &["palemoon"], &["PaleMoon"]),
    program("Comodo Dragon", &["dragon"], &["ComodoDragon"]),
    program("Comodo IceDragon", &["icedragon"], &["IceDragon"]),
    program("Epic Privacy Browser", &["epic"], &["Epic"]),
    program("Avast Secure Browser", &["AvastBrowser"], &["AvastBrowser"]),
    program("AVG Secure Browser", &["AVGBrowser"], &["AVGBrowser"]),
    program("360 Browser", &["360chrome"], &["Browser360"]),
    program("Maxthon", &["maxthon"], &["Maxthon"]),
    program("Mozilla Thunderbird", &["thunderbird"], &["Thunderbird"]),
    program("Microsoft Outlook", &["outlook"], &["OutlookPst", "OutlookSignatures", "OutlookAutoComplete", "OutlookRules", "OfficeCustomUI"]),
    program("Microsoft Word", &["winword"], &["WordStartup", "Templates", "WordDictionaries", "WordAutoCorrect", "OfficeCustomUI"]),
    program("Microsoft Excel", &["excel"], &["OfficeCustomUI"]),
    program("Microsoft PowerPoint", &["powerpnt"], &["OfficeCustomUI"]),
    program("Windows Live Mail", &["wlmail"], &["WindowsLiveMail"]),
    program("Opera Mail", &["operamail"], &["OperaMail"]),
    program("Postbox", &["postbox"], &["PostBox"]),
    program("eM Client", &["mailclient"], &["EMClient"]),
    program("Mailbird", &["mailbird"], &["Mailbird"]),
    program("Discord", &["discord"], &["Discord"]),
    program("Slack", &["slack"], &["Slack"]),
    program("Signal", &["signal"], &["Signal"]),
    program("Telegram", &["telegram"], &["Telegram"]),
    program("Microsoft Teams (classic)", &["teams"], &["Teams"]),
    program("WhatsApp", &["whatsapp"], &["WhatsApp"]),
    program("Zoom", &["zoom"], &["Zoom"]),
    program("Skype", &["skype"], &["Skype"]),
    program("Trillian", &["trillian"], &["Trillian"]),
    program("ICQ", &["icq"], &["ICQ"]),
    program("Sticky Notes", &["microsoft.notes", "stikynot"], &["StickyNotes"]),
    program("FileZilla", &["filezilla"], &["FileZillaClient"]),
    program("Ultimaker Cura", &["ultimaker-cura", "cura"], &["Cura"]),
    program("Notepad++", &["notepad++"], &["NotepadPP"]),
    program_in("Visual Studio Code", &["code"], "\\Microsoft VS Code\\", &["VSCode"]),
    program("JetBrains IDE", &["idea64", "pycharm64", "webstorm64", "phpstorm64", "rider64", "clion64", "goland64", "rubymine64", "datagrip64"], &["JetBrains"]),
    program("OBS Studio", &["obs64", "obs32"], &["OBS"]),
    program("Audacity", &["audacity"], &["Audacity"]),
    program("VLC", &["vlc"], &["VLC"]),
    program_in("DaVinci Resolve", &["resolve"], "\\Blackmagic Design\\", &["DaVinci"]),
    program("Everything", &["everything"], &["Everything"]),
    program("SyncBack", &["syncbackfree", "syncbackse", "syncbackpro"], &["SyncBack"]),
    program("mRemoteNG", &["mremoteng"], &["MRemoteNG"]),
    program("MyPhoneExplorer", &["myphoneexplorer"], &["MyPhoneExplorer"]),
    program("MicroSIP", &["microsip"], &["MicroSIP"]),
    program("Zoiper", &["zoiper5"], &["Zoiper"]),
    program("Enpass", &["enpass"], &["Enpass"]),
    program("SafeInCloud", &["safeincloud"], &["SafeInCloud"]),
    program("Google Earth", &["googleearth"], &["GoogleEarth"]),
    program("Picasa", &["picasa3"], &["Picasa"]),
    program("QuickBooks", &["qbw", "qbw32"], &["QuickBooks"]),
    program("Express Invoice", &["expressinvoice"], &["ExpressInvoice"]),
    program("Steam", &["steam"], &["Steam"]),
];

impl Program {
    fn is(&self, process: &str, path: Option<&str>) -> bool {
        let name = process.to_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        self.processes.iter().any(|p| p.eq_ignore_ascii_case(name))
            && self.folder.is_none_or(|f| path.is_some_and(|p| p.to_lowercase().contains(&f.to_lowercase())))
    }
}

/// A catalog item being put back: its programs must not run for that person.
#[derive(Clone, Debug)]
pub struct InUse {
    pub item: String,
    /// The profile it goes to. None: shared data, so it doesn't matter who runs the program.
    pub profile: Option<PathBuf>,
}

/// A running process.
struct Process {
    id: u32,
    name: String,
    path: Option<String>,
    /// The profile folder of whoever runs it (None when Windows won't say).
    profile: Option<PathBuf>,
    /// It runs on this desktop.
    here: bool,
}

/// An open program that has to be closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub name: &'static str,
    pub processes: Vec<u32>,
    /// It has a window (otherwise it only runs in the background).
    pub window: bool,
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let text = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    text(a) == text(b)
}

fn blocks(p: &Process, program: &Program, files: &[InUse], me: Option<&Path>) -> bool {
    program.is(&p.name, p.path.as_deref())
        && files.iter().filter(|f| program.items.contains(&f.item.as_str())).any(|f| match (&f.profile, &p.profile) {
            (None, _) => true,
            (Some(to), Some(owner)) => same_folder(to, owner),
            (Some(to), None) => p.here && me.is_some_and(|me| same_folder(to, me)),
        })
}

fn matching(processes: &[Process], files: &[InUse], me: Option<&Path>, windows: &[u32]) -> Vec<Running> {
    PROGRAMS
        .iter()
        .filter_map(|program| {
            let ids: Vec<u32> = processes.iter().filter(|p| blocks(p, program, files, me)).map(|p| p.id).collect();
            (!ids.is_empty()).then(|| Running { name: program.name, window: ids.iter().any(|id| windows.contains(id)), processes: ids })
        })
        .collect()
}

/// The open programs that use the files being put back.
pub fn find(files: &[InUse]) -> Vec<Running> {
    if files.is_empty() {
        return Vec::new();
    }
    #[cfg(windows)]
    {
        let me = std::env::var_os("USERPROFILE").map(PathBuf::from);
        matching(&win::processes(), files, me.as_deref(), &win::with_windows())
    }
    #[cfg(not(windows))]
    {
        matching(&[], files, None, &[])
    }
}

/// Force close them, as Task Manager's "End task" does. Returns what is still open afterwards.
pub fn close(files: &[InUse]) -> Vec<Running> {
    // More than once: a browser can start another process while its others are being closed.
    for _ in 0..3 {
        let found = find(files);
        if found.is_empty() {
            return found;
        }
        #[cfg(windows)]
        win::end(&found.iter().flat_map(|r| r.processes.iter().copied()).collect::<Vec<_>>());
    }
    find(files)
}

/// "Microsoft Edge, Discord and Slack".
pub fn names(list: &[Running]) -> String {
    let names: Vec<&str> = list.iter().map(|r| r.name).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {}", rest.join(", "), last),
        _ => names.concat(),
    }
}

#[cfg(windows)]
mod win {
    use super::Process;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM};
    use windows_sys::Win32::Security::TOKEN_QUERY;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::Shell::GetUserProfileDirectoryW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible};

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    fn text(buffer: &[u16]) -> String {
        String::from_utf16_lossy(&buffer[..buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len())])
    }

    fn open(id: u32, access: u32) -> Option<Handle> {
        let h = unsafe { OpenProcess(access, 0, id) };
        (!h.is_null()).then_some(Handle(h))
    }

    fn session(id: u32) -> Option<u32> {
        let mut session = 0;
        (unsafe { ProcessIdToSessionId(id, &mut session) } != 0).then_some(session)
    }

    fn path(process: &Handle) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        (unsafe { QueryFullProcessImageNameW(process.0, 0, buffer.as_mut_ptr(), &mut len) } != 0).then(|| text(&buffer))
    }

    fn owner_profile(process: &Handle) -> Option<PathBuf> {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        let token = Handle(token);
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        (unsafe { GetUserProfileDirectoryW(token.0, buffer.as_mut_ptr(), &mut len) } != 0).then(|| text(&buffer).into())
    }

    pub fn processes() -> Vec<Process> {
        let mut out = Vec::new();
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return out;
        }
        let snapshot = Handle(snapshot);
        let mine = session(std::process::id());
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) } != 0;
        while more {
            let id = entry.th32ProcessID;
            let name = text(&entry.szExeFile);
            // Only the ones that matter are looked into.
            if super::PROGRAMS.iter().any(|p| p.processes.iter().any(|n| name.len() == n.len() + 4 && name[..n.len()].eq_ignore_ascii_case(n))) {
                let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION);
                out.push(Process {
                    id,
                    name,
                    path: process.as_ref().and_then(path),
                    profile: process.as_ref().and_then(owner_profile),
                    here: mine.is_some() && session(id) == mine,
                });
            }
            more = unsafe { Process32NextW(snapshot.0, &mut entry) } != 0;
        }
        out
    }

    /// The processes with a window the person can see.
    pub fn with_windows() -> Vec<u32> {
        unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
            let found = unsafe { &mut *(found as *mut Vec<u32>) };
            if unsafe { IsWindowVisible(window) != 0 && GetWindowTextLengthW(window) > 0 } {
                let mut id = 0;
                unsafe { GetWindowThreadProcessId(window, &mut id) };
                found.push(id);
            }
            1
        }
        let mut found: Vec<u32> = Vec::new();
        unsafe { EnumWindows(Some(each), &raw mut found as LPARAM) };
        found
    }

    /// End these processes and wait (a few seconds at most) until they're gone and their files free.
    pub fn end(ids: &[u32]) {
        let ending: Vec<Handle> = ids
            .iter()
            .filter_map(|id| open(*id, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE))
            .filter(|p| unsafe { TerminateProcess(p.0, 1) } != 0)
            .collect();
        let until = Instant::now() + Duration::from_secs(3);
        for p in &ending {
            unsafe { WaitForSingleObject(p.0, until.saturating_duration_since(Instant::now()).as_millis() as u32) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: u32, name: &str, path: &str, profile: Option<&str>, here: bool) -> Process {
        Process { id, name: name.into(), path: Some(path.into()), profile: profile.map(PathBuf::from), here }
    }

    fn file(item: &str, profile: Option<&str>) -> InUse {
        InUse { item: item.into(), profile: profile.map(PathBuf::from) }
    }

    #[test]
    fn every_program_is_for_a_known_item() {
        for p in PROGRAMS {
            assert!(!p.items.is_empty());
            for i in p.items {
                assert!(crate::items::find(i).is_some(), "{i}");
            }
        }
        // No browser is forgotten.
        for i in crate::items::CATALOG.iter().filter(|i| i.browser) {
            assert!(PROGRAMS.iter().any(|p| p.items.contains(&i.id)), "{}", i.id);
        }
    }

    #[test]
    fn only_programs_that_use_the_files_are_found() {
        let (sam, ann) = ("C:\\Users\\Sam", "C:\\Users\\Ann");
        let edge = "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe";
        let running = [
            process(1, "msedge.exe", edge, Some(sam), true),
            process(2, "MSEDGE.EXE", edge, Some(sam), true),
            process(3, "msedge.exe", edge, Some(ann), false),
            process(4, "msedgewebview2.exe", "C:\\x\\msedgewebview2.exe", Some(sam), true),
            process(5, "chrome.exe", "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", Some(sam), true),
            process(6, "opera.exe", "C:\\Users\\Sam\\AppData\\Local\\Programs\\Opera GX\\opera.exe", Some(sam), true),
            process(7, "slack.exe", "C:\\slack.exe", None, true),
            process(8, "slack.exe", "C:\\slack.exe", None, false),
            process(9, "QBW.EXE", "C:\\qbw.exe", Some(ann), false),
        ];
        let find = |files: &[InUse]| matching(&running, files, Some(Path::new(sam)), &[2]).into_iter().map(|r| (r.name, r.processes, r.window)).collect::<Vec<_>>();
        assert_eq!(find(&[file("Edge", Some("c:\\users\\sam\\"))]), [("Microsoft Edge", vec![1, 2], true)]);
        assert_eq!(find(&[file("Edge", Some(ann))]), [("Microsoft Edge", vec![3], false)]);
        assert_eq!(find(&[file("Chrome", Some(sam)), file("Chromium", Some(sam)), file("Desktop", Some(sam))]), [("Google Chrome", vec![5], false)]);
        assert_eq!(find(&[file("Opera", Some(sam)), file("OperaGX", Some(sam))]), [("Opera GX", vec![6], false)]);
        assert_eq!(find(&[file("Slack", Some(sam))]), [("Slack", vec![7], false)]);
        assert_eq!(find(&[file("Slack", Some(ann))]), []);
        assert_eq!(find(&[file("QuickBooks", None)]), [("QuickBooks", vec![9], false)]);
    }

    #[test]
    fn names_in_a_sentence() {
        let list: Vec<Running> = ["A", "B", "C"].into_iter().map(|name| Running { name, processes: vec![], window: false }).collect();
        assert_eq!((names(&list[..0]).as_str(), names(&list[..1]).as_str(), names(&list).as_str()), ("", "A", "A, B and C"));
    }
}
