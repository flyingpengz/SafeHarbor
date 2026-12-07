//! A native Win32 window for SafeHarbor. First usable version: tick built-in items, add
//! folders, choose a destination (folder or zip), and run a backup with a live log and
//! progress bar; plus Restore (from a zip) and Verify. Raw Win32 via the `windows` crate — no
//! UI framework — so the only runtime dependency is the OS.
//!
//! Layout and wording here are SafeHarbor's own.

#![allow(non_snake_case)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetStockObject, InvalidateRect, UpdateWindow, COLOR_WINDOW, DEFAULT_GUI_FONT, HFONT,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, BST_CHECKED, EM_REPLACESEL, EM_SETSEL, ICC_LISTVIEW_CLASSES,
    ICC_PROGRESS_CLASS, INITCOMMONCONTROLSEX, LVCFMT_LEFT, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW,
    LVIF_PARAM, LVIF_TEXT, LVITEMW, LVM_GETITEMCOUNT, LVM_GETITEMSTATE, LVM_GETITEMW,
    LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE,
    LVS_EX_CHECKBOXES, LVS_EX_FULLROWSELECT, LVS_REPORT, PBM_SETPOS, PBM_SETRANGE32,
    PROGRESS_CLASSW, WC_LISTVIEWW,
};
use windows::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BROWSEINFOW, BIF_RETURNONLYFSDIRS, BIF_NEWDIALOGSTYLE};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{DestKind, Job};
use crate::engine;
use crate::items;
use crate::logging::{self, RunLog};

// Control ids.
const IDC_LIST: i32 = 1001;
const IDC_DEST: i32 = 1002;
const IDC_BROWSE: i32 = 1003;
const IDC_ZIP: i32 = 1004;
const IDC_ADDFOLDER: i32 = 1005;
const IDC_BACKUP: i32 = 1006;
const IDC_RESTORE: i32 = 1007;
const IDC_VERIFY: i32 = 1008;
const IDC_PROGRESS: i32 = 1009;
const IDC_LOG: i32 = 1010;
const IDC_STATUS: i32 = 1011;

const TIMER_ID: usize = 1;

/// A row in the item list: either a built-in item (by id) or an ad-hoc folder (by path).
struct Row {
    item_id: Option<String>,
    path: Option<PathBuf>,
}

/// Shared state between the backup worker thread and the UI timer.
#[derive(Default)]
struct Shared {
    lines: Mutex<VecDeque<String>>,
    done: AtomicU64,
    total: AtomicU64,
    running: AtomicBool,
    outcome: Mutex<Option<String>>,
}

struct UiSink(Arc<Shared>);
impl logging::Sink for UiSink {
    fn line(&mut self, e: logging::Entry<'_>) {
        if let Ok(mut q) = self.0.lines.lock() {
            q.push_back(format!("[{}] {}", level_tag(e.level), e.message));
        }
    }
}

fn level_tag(l: logging::Level) -> &'static str {
    match l {
        logging::Level::Info => "info",
        logging::Level::Warning => "warn",
        logging::Level::Error => "ERROR",
    }
}

struct App {
    main: HWND,
    list: HWND,
    dest: HWND,
    zip: HWND,
    log: HWND,
    progress: HWND,
    status: HWND,
    #[allow(dead_code)] // kept alive for the controls' lifetime
    font: HFONT,
    rows: Vec<Row>,
    shared: Arc<Shared>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Entry point: create the window and pump messages. Returns when the window closes.
pub fn run_app() -> anyhow::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_PROGRESS_CLASS,
        };
        let _ = InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(None)?;
        let class_name = w!("SafeHarborMainWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                (COLOR_WINDOW.0 as isize + 1) as *mut _,
            ),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("SafeHarbor"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            820,
            620,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe fn app_ptr(hwnd: HWND) -> *mut App {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CREATE => {
                let app = Box::new(create_controls(hwnd));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app) as isize);
                LRESULT(0)
            }
            WM_SIZE => {
                if !app_ptr(hwnd).is_null() {
                    layout(&*app_ptr(hwnd), loword(lparam.0 as u32) as i32, hiword(lparam.0 as u32) as i32);
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = loword(wparam.0 as u32) as i32;
                if !app_ptr(hwnd).is_null() {
                    on_command(&mut *app_ptr(hwnd), id);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if !app_ptr(hwnd).is_null() {
                    on_tick(&mut *app_ptr(hwnd));
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let p = app_ptr(hwnd);
                if !p.is_null() {
                    drop(Box::from_raw(p));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn loword(v: u32) -> u16 {
    (v & 0xFFFF) as u16
}
fn hiword(v: u32) -> u16 {
    ((v >> 16) & 0xFFFF) as u16
}

unsafe fn create_controls(hwnd: HWND) -> App {
    let hinst = GetModuleHandleW(None).unwrap();
    let font = HFONT(GetStockObject(DEFAULT_GUI_FONT).0);

    let mk = |class: PCWSTR, text: PCWSTR, style: WINDOW_STYLE, id: i32| -> HWND {
        let h = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            text,
            style | WS_CHILD | WS_VISIBLE,
            0,
            0,
            10,
            10,
            Some(hwnd),
            Some(HMENU(id as *mut _)),
            Some(hinst.into()),
            None,
        )
        .unwrap();
        SendMessageW(h, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        h
    };

    let list = mk(
        WC_LISTVIEWW,
        w!(""),
        WINDOW_STYLE(LVS_REPORT as u32) | WS_BORDER,
        IDC_LIST,
    );
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        Some(WPARAM((LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as usize)),
        Some(LPARAM((LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as isize)),
    );

    // Single column.
    let mut col_title = wide("Back up");
    let mut col = LVCOLUMNW {
        mask: LVCF_TEXT | LVCF_WIDTH,
        fmt: LVCFMT_LEFT,
        cx: 360,
        pszText: windows::core::PWSTR(col_title.as_mut_ptr()),
        ..Default::default()
    };
    SendMessageW(list, LVM_INSERTCOLUMNW, Some(WPARAM(0)), Some(LPARAM(&mut col as *mut _ as isize)));

    let dest = mk(w!("EDIT"), w!(""), WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_BORDER, IDC_DEST);
    let _browse = mk(w!("BUTTON"), w!("Destination…"), WINDOW_STYLE(BS_PUSHBUTTON as u32), IDC_BROWSE);
    let zip = mk(w!("BUTTON"), w!("Zip it"), WINDOW_STYLE(BS_AUTOCHECKBOX as u32), IDC_ZIP);
    let _addf = mk(w!("BUTTON"), w!("Add folder…"), WINDOW_STYLE(BS_PUSHBUTTON as u32), IDC_ADDFOLDER);
    let _backup = mk(w!("BUTTON"), w!("Back up now"), WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), IDC_BACKUP);
    let _restore = mk(w!("BUTTON"), w!("Restore…"), WINDOW_STYLE(BS_PUSHBUTTON as u32), IDC_RESTORE);
    let _verify = mk(w!("BUTTON"), w!("Verify…"), WINDOW_STYLE(BS_PUSHBUTTON as u32), IDC_VERIFY);

    let progress = mk(PROGRESS_CLASSW, w!(""), WINDOW_STYLE(0), IDC_PROGRESS);
    SendMessageW(progress, PBM_SETRANGE32, Some(WPARAM(0)), Some(LPARAM(100)));

    let log = mk(
        w!("EDIT"),
        w!(""),
        WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32) | WS_BORDER | WS_VSCROLL,
        IDC_LOG,
    );
    let status = mk(w!("STATIC"), w!("Ready."), WINDOW_STYLE(0), IDC_STATUS);

    let mut app = App {
        main: hwnd,
        list,
        dest,
        zip,
        log,
        progress,
        status,
        font,
        rows: Vec::new(),
        shared: Arc::new(Shared::default()),
    };
    populate_items(&mut app);
    app
}

/// Fill the list with the known-item catalog, grouped by category label.
unsafe fn populate_items(app: &mut App) {
    let mut last_cat = "";
    let mut index = 0;
    for it in items::catalog() {
        let cat = it.category.title();
        if cat != last_cat {
            insert_row(app, &format!("— {cat} —"), None, None, index, false);
            index += 1;
            last_cat = cat;
        }
        insert_row(app, it.label, Some(it.id.to_string()), None, index, true);
        index += 1;
    }
}

unsafe fn insert_row(
    app: &mut App,
    label: &str,
    item_id: Option<String>,
    path: Option<PathBuf>,
    index: i32,
    checkable: bool,
) {
    let mut text = wide(label);
    let mut lvi = LVITEMW {
        mask: LVIF_TEXT | LVIF_PARAM,
        iItem: index,
        pszText: windows::core::PWSTR(text.as_mut_ptr()),
        lParam: LPARAM(app.rows.len() as isize),
        ..Default::default()
    };
    SendMessageW(app.list, LVM_INSERTITEMW, Some(WPARAM(0)), Some(LPARAM(&mut lvi as *mut _ as isize)));
    app.rows.push(Row { item_id, path });
    let _ = checkable;
}

/// Read which rows are checked and build a Job from them.
unsafe fn gather_job(app: &App) -> anyhow::Result<Job> {
    let dest = read_text(app.dest);
    if dest.trim().is_empty() {
        anyhow::bail!("Pick a destination first.");
    }
    let count = SendMessageW(app.list, LVM_GETITEMCOUNT, None, None).0 as i32;
    let mut job = Job::new("SafeHarbor (window)", PathBuf::from(dest));
    job.dest_kind = if is_checked(app.zip) { DestKind::Zip } else { DestKind::Folder };
    job.dated_subfolder = true;
    for i in 0..count {
        let state = SendMessageW(
            app.list,
            LVM_GETITEMSTATE,
            Some(WPARAM(i as usize)),
            Some(LPARAM(0x3000)), // LVIS_STATEIMAGEMASK
        )
        .0;
        let checked = (state >> 12) == 2;
        if !checked {
            continue;
        }
        let row_idx = item_param(app.list, i);
        if let Some(row) = app.rows.get(row_idx) {
            if let Some(id) = &row.item_id {
                job.known_items.push(crate::config::KnownItem {
                    id: id.clone(),
                    path_override: String::new(),
                });
            } else if let Some(p) = &row.path {
                job.sources.push(p.clone());
            }
        }
    }
    if job.known_items.is_empty() && job.sources.is_empty() {
        anyhow::bail!("Tick at least one item or add a folder.");
    }
    Ok(job)
}

unsafe fn item_param(list: HWND, i: i32) -> usize {
    let mut lvi = LVITEMW {
        mask: LVIF_PARAM,
        iItem: i,
        ..Default::default()
    };
    SendMessageW(list, LVM_GETITEMW, Some(WPARAM(0)), Some(LPARAM(&mut lvi as *mut _ as isize)));
    lvi.lParam.0 as usize
}

unsafe fn on_command(app: &mut App, id: i32) {
    match id {
        IDC_BROWSE => {
            if let Some(dir) = pick_folder(app.main, "Choose where backups go") {
                set_text(app.dest, &dir);
            }
        }
        IDC_ADDFOLDER => {
            if let Some(dir) = pick_folder(app.main, "Add a folder to back up") {
                let idx = SendMessageW(app.list, LVM_GETITEMCOUNT, None, None).0 as i32;
                let label = format!("Folder: {dir}");
                insert_row(app, &label, None, Some(PathBuf::from(&dir)), idx, true);
                // tick it by default
                set_check(app.list, idx, true);
            }
        }
        IDC_BACKUP => start_backup(app),
        IDC_RESTORE => do_restore(app),
        IDC_VERIFY => do_verify(app),
        _ => {}
    }
}

unsafe fn start_backup(app: &mut App) {
    if app.shared.running.load(Ordering::Relaxed) {
        return;
    }
    let job = match gather_job(app) {
        Ok(j) => j,
        Err(e) => {
            set_text(app.status, &format!("{e}"));
            return;
        }
    };
    set_text(app.log, "");
    set_text(app.status, "Backing up…");
    let shared = Arc::new(Shared::default());
    shared.running.store(true, Ordering::Relaxed);
    app.shared = shared.clone();

    std::thread::spawn(move || {
        let sink = Box::new(UiSink(shared.clone()));
        let outcome = (|| -> anyhow::Result<String> {
            let log = RunLog::start(&job.name, sink)?;
            let s2 = shared.clone();
            let mut progress = move |_p: &std::path::Path, done: u64, total: u64, _bd: u64, _bt: u64| {
                s2.done.store(done, Ordering::Relaxed);
                s2.total.store(total, Ordering::Relaxed);
            };
            let stats = engine::run_backup(&job, &log, &mut progress)?;
            Ok(format!(
                "Done — {} copied, {} failed. Log: {}",
                stats.files_copied,
                stats.files_failed,
                log.path().display()
            ))
        })();
        *shared.outcome.lock().unwrap() = Some(match outcome {
            Ok(s) => s,
            Err(e) => format!("Failed: {e}"),
        });
        shared.running.store(false, Ordering::Relaxed);
    });

    SetTimer(Some(app.main), TIMER_ID, 150, None);
}

unsafe fn on_tick(app: &mut App) {
    // Drain log lines.
    let mut appended = String::new();
    if let Ok(mut q) = app.shared.lines.lock() {
        while let Some(l) = q.pop_front() {
            appended.push_str(&l);
            appended.push_str("\r\n");
        }
    }
    if !appended.is_empty() {
        append_log(app.log, &appended);
    }
    // Progress.
    let total = app.shared.total.load(Ordering::Relaxed);
    let done = app.shared.done.load(Ordering::Relaxed);
    let pct = if total > 0 { (done * 100 / total) as isize } else { 0 };
    SendMessageW(app.progress, PBM_SETPOS, Some(WPARAM(pct as usize)), None);

    if !app.shared.running.load(Ordering::Relaxed) {
        if let Some(outcome) = app.shared.outcome.lock().unwrap().take() {
            set_text(app.status, &outcome);
            SendMessageW(app.progress, PBM_SETPOS, Some(WPARAM(100)), None);
            KillTimer(Some(app.main), TIMER_ID).ok();
        }
    }
}

unsafe fn do_restore(app: &mut App) {
    let Some(zip) = pick_file(app.main, "Pick a SafeHarbor .zip to restore") else {
        return;
    };
    let Some(into) = pick_folder(app.main, "Restore into which folder?") else {
        return;
    };
    set_text(app.status, "Restoring…");
    let log = match RunLog::start("restore", Box::new(logging::NullSink)) {
        Ok(l) => l,
        Err(e) => {
            set_text(app.status, &format!("Failed: {e}"));
            return;
        }
    };
    match engine::restore::restore_zip(
        std::path::Path::new(&zip),
        std::path::Path::new(&into),
        crate::config::OnConflict::Overwrite,
        &log,
    ) {
        Ok(n) => set_text(app.status, &format!("Restored {n} files to {into}")),
        Err(e) => set_text(app.status, &format!("Restore failed: {e}")),
    }
}

unsafe fn do_verify(app: &mut App) {
    let Some(zip) = pick_file(app.main, "Pick a SafeHarbor .zip to verify") else {
        return;
    };
    let log = RunLog::start("verify", Box::new(logging::NullSink)).unwrap();
    match engine::verify::verify_zip(std::path::Path::new(&zip), &log) {
        Ok(r) if r.missing_manifest => set_text(app.status, "No manifest in that zip — can't verify."),
        Ok(r) => set_text(
            app.status,
            &format!("Verified {}/{} OK, {} mismatched.", r.ok, r.checked, r.mismatched.len()),
        ),
        Err(e) => set_text(app.status, &format!("Verify failed: {e}")),
    }
}

// ---- layout ---------------------------------------------------------------------------

unsafe fn layout(app: &App, w: i32, h: i32) {
    let pad = 10;
    let btn_h = 28;
    let top = pad;
    // destination row
    let dest_w = w - pad * 2 - 110 - 70;
    move_win(app.dest, pad, top, dest_w, btn_h);
    move_win(get_dlg(app.main, IDC_BROWSE), pad + dest_w + 6, top, 104, btn_h);
    move_win(app.zip, pad + dest_w + 6 + 110, top, 64, btn_h);

    let list_top = top + btn_h + pad;
    let list_h = h - list_top - (btn_h * 2 + pad * 3) - 150;
    move_win(app.list, pad, list_top, w - pad * 2, list_h.max(80));

    let btn_row = list_top + list_h.max(80) + pad;
    move_win(get_dlg(app.main, IDC_ADDFOLDER), pad, btn_row, 110, btn_h);
    move_win(get_dlg(app.main, IDC_BACKUP), pad + 120, btn_row, 120, btn_h);
    move_win(get_dlg(app.main, IDC_RESTORE), pad + 250, btn_row, 100, btn_h);
    move_win(get_dlg(app.main, IDC_VERIFY), pad + 360, btn_row, 100, btn_h);

    let prog_top = btn_row + btn_h + pad;
    move_win(app.progress, pad, prog_top, w - pad * 2, 18);

    let log_top = prog_top + 18 + pad;
    let log_h = h - log_top - (btn_h + pad);
    move_win(app.log, pad, log_top, w - pad * 2, log_h.max(60));

    move_win(app.status, pad, h - btn_h, w - pad * 2, 20);
    let _ = InvalidateRect(Some(app.main), None, true);
}

unsafe fn get_dlg(parent: HWND, id: i32) -> HWND {
    GetDlgItem(Some(parent), id).unwrap_or_default()
}

unsafe fn move_win(h: HWND, x: i32, y: i32, w: i32, ht: i32) {
    if !h.is_invalid() {
        let _ = MoveWindow(h, x, y, w, ht, true);
    }
}

// ---- small control helpers -----------------------------------------------------------

unsafe fn is_checked(h: HWND) -> bool {
    SendMessageW(h, BM_GETCHECK, None, None).0 == BST_CHECKED.0 as isize
}

unsafe fn set_check(list: HWND, i: i32, on: bool) {
    let st = if on { 0x2000u32 } else { 0x1000u32 };
    let lvi = LVITEMW {
        state: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(st),
        stateMask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(0x3000),
        ..Default::default()
    };
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        Some(WPARAM(i as usize)),
        Some(LPARAM(&lvi as *const _ as isize)),
    );
}

unsafe fn read_text(h: HWND) -> String {
    let len = GetWindowTextLengthW(h);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(h, &mut buf);
    String::from_utf16_lossy(&buf[..n as usize])
}

unsafe fn set_text(h: HWND, s: &str) {
    let w = wide(s);
    let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
}

unsafe fn append_log(edit: HWND, s: &str) {
    // Move caret to end, then replace selection with the new text.
    let end = GetWindowTextLengthW(edit);
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(end as usize)), Some(LPARAM(end as isize)));
    let w = wide(s);
    SendMessageW(edit, EM_REPLACESEL, Some(WPARAM(0)), Some(LPARAM(w.as_ptr() as isize)));
}

// ---- dialogs --------------------------------------------------------------------------

unsafe fn pick_folder(owner: HWND, title: &str) -> Option<String> {
    let title_w = wide(title);
    let mut bi = BROWSEINFOW {
        hwndOwner: owner,
        lpszTitle: PCWSTR(title_w.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };
    let idl = SHBrowseForFolderW(&mut bi);
    if idl.is_null() {
        return None;
    }
    let mut buf = [0u16; 260];
    let ok = SHGetPathFromIDListW(idl, &mut buf);
    if ok.as_bool() {
        let s = String::from_utf16_lossy(&buf);
        Some(s.trim_end_matches('\0').to_string())
    } else {
        None
    }
}

unsafe fn pick_file(owner: HWND, title: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let title_w = wide(title);
    let filter: Vec<u16> = "Zip backups\0*.zip\0All files\0*.*\0\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_FILEMUSTEXIST,
        ..Default::default()
    };
    if GetOpenFileNameW(&mut ofn).as_bool() {
        let s = String::from_utf16_lossy(&buf);
        Some(s.trim_end_matches('\0').to_string())
    } else {
        None
    }
}
