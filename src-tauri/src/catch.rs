//! Windows of other programs that Glide stands in for or helps with, watched from
//! outside, without going into those programs:
//! - File Explorer windows that a program opens itself (`explorer /select,file`)
//!   are shown in Glide instead, with the same file selected.
//! - Beside the Open and Save windows of other programs, a small bar of Glide's
//!   folders: a click takes that window there.
use crate::shell::{class, shows, Shows};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

static EXPLORER: AtomicBool = AtomicBool::new(false);
static DOCK: AtomicBool = AtomicBool::new(false);
/// Until then Explorer windows are left alone, as Glide opened them on purpose.
static QUIET: AtomicU64 = AtomicU64::new(0);
static APP: OnceLock<AppHandle> = OnceLock::new();
/// Explorer windows made see-through until it is known what they show, with their own style.
static VEILED: Mutex<Vec<(isize, isize)>> = Mutex::new(Vec::new());
static NEW: OnceLock<Mutex<Sender<isize>>> = OnceLock::new();
static SEEN: Mutex<Option<HashSet<isize>>> = Mutex::new(None);
/// Folders Glide shows already, whose Explorer window is still on its way.
static AHEAD: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());
/// The Open or Save window the bar is beside, and the bar's own window.
static DIALOG: AtomicIsize = AtomicIsize::new(0);
static BAR: AtomicIsize = AtomicIsize::new(0);

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
/// Glide opens File Explorer itself: that window stays.
pub fn quiet() {
    QUIET.store(now() + 5000, SeqCst);
}

pub fn set(app: &AppHandle, explorer: bool, dock: bool) {
    EXPLORER.store(explorer, SeqCst);
    DOCK.store(dock, SeqCst);
    if !dock {
        hide_bar();
    }
    if (explorer || dock) && APP.set(app.clone()).is_ok() {
        start();
    }
}

fn start() {
    let (tx, rx) = channel::<isize>();
    let _ = NEW.set(Mutex::new(tx));
    std::thread::spawn(move || unsafe {
        // Each on its own, so a slow one never leaves the next in plain sight.
        for h in rx {
            std::thread::spawn(move || {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                take(HWND(h as *mut _));
                CoUninitialize();
            });
        }
    });
    std::thread::spawn(|| unsafe {
        // Windows already open are the user's own.
        let mut seen = HashSet::new();
        let mut h = FindWindowExW(None, None, windows::core::w!("CabinetWClass"), None).unwrap_or_default();
        while !h.is_invalid() {
            // Windows keeps a hidden one ready for later. That one isn't open yet.
            if IsWindowVisible(h).as_bool() {
                seen.insert(h.0 as isize);
            }
            h = FindWindowExW(None, Some(h), windows::core::w!("CabinetWClass"), None).unwrap_or_default();
        }
        *SEEN.lock().unwrap() = Some(seen);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let _a = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, flags);
        let _b = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_front), 0, 0, WINEVENT_OUTOFCONTEXT);
        let _c = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_move), 0, 0, flags);
        let _d = SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_gone), 0, 0, flags);
        let _e = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_CREATE, None, Some(on_create), 0, 0, flags);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

/* Explorer windows */

unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    // An Open window that appears behind others gets the bar too.
    if DOCK.load(SeqCst) && class(h) == "#32770" && of_other_program(h) {
        // Its parts may come a moment after the window itself.
        let w = h.0 as isize;
        std::thread::spawn(move || unsafe {
            let h = HWND(w as *mut _);
            for _ in 0..12 {
                if is_file_window(h) {
                    DIALOG.store(w, SeqCst);
                    return place_bar(h);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        return;
    }
    if !EXPLORER.load(SeqCst) || class(h) != "CabinetWClass" {
        return;
    }
    let mut seen = SEEN.lock().unwrap();
    if !seen.get_or_insert_with(HashSet::new).insert(h.0 as isize) || now() < QUIET.load(SeqCst) {
        return;
    }
    if let Some(tx) = NEW.get() {
        let _ = tx.lock().unwrap().send(h.0 as isize);
    }
}

/// Told as soon as the window exists, a moment before it is on the screen.
unsafe extern "system" fn on_create(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != 0 || !EXPLORER.load(SeqCst) || now() < QUIET.load(SeqCst) {
        return;
    }
    let kind = class(h);
    if kind == "OleMainThreadWndClass" {
        return early(h);
    }
    if kind != "CabinetWClass" {
        return;
    }
    let w = h.0 as isize;
    std::thread::spawn(move || unsafe {
        let h = HWND(w as *mut _);
        veil(h);
        // Whatever happens, no window stays see-through.
        std::thread::sleep(Duration::from_secs(6));
        unveil(h);
    });
}

/// `explorer /select,file` first starts a small Explorer process that only passes the
/// wish on. What it was asked for stands in its command line, about half a second
/// before the window comes. So Glide can show it right away.
unsafe fn early(h: HWND) {
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    std::thread::spawn(move || {
        let Some((dir, file)) = command_line(pid).and_then(|l| wanted(&l)) else { return };
        let dir = crate::shell::long(&dir);
        let Some(app) = APP.get().filter(|_| dir.is_dir()) else { return };
        {
            let mut all = AHEAD.lock().unwrap();
            all.retain(|a| a.1.elapsed() < Duration::from_secs(8));
            // The same process makes more than one such window.
            if all.iter().any(|a| a.0 == dir && a.1.elapsed() < Duration::from_millis(400)) {
                return;
            }
            all.push((dir.clone(), Instant::now()));
        }
        crate::files::show_in(app, &dir, file.map(|f| crate::shell::long(&f)).into_iter().collect());
    });
}
/// How a process of Explorer was started.
fn command_line(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(h: HANDLE, class: u32, out: *mut u8, size: u32, got: *mut u32) -> i32;
    }
    const COMMAND_LINE: u32 = 60;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = || {
            let mut name = [0u16; 1024];
            let mut n = name.len() as u32;
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(name.as_mut_ptr()), &mut n).ok()?;
            if !String::from_utf16_lossy(&name[..n as usize]).to_lowercase().ends_with(r"\explorer.exe") {
                return None;
            }
            // The text follows its header in the same buffer. Eight-byte cells keep it aligned.
            let mut b = vec![0u64; 9 << 10];
            if NtQueryInformationProcess(h, COMMAND_LINE, b.as_mut_ptr() as *mut u8, (b.len() * 8) as u32, std::ptr::null_mut()) < 0 {
                return None;
            }
            let s = &*(b.as_ptr() as *const UNICODE_STRING);
            (!s.Buffer.is_null()).then(|| String::from_utf16_lossy(std::slice::from_raw_parts(s.Buffer.0, s.Length as usize / 2)))
        };
        let r = read();
        let _ = CloseHandle(h);
        r
    }
}
/// The folder, and the item in it, that such a command line asks for. `None` for
/// anything else Explorer can be asked: a place without a path, or nothing at all.
fn wanted(line: &str) -> Option<(PathBuf, Option<PathBuf>)> {
    let l = line.trim();
    let args = match l.strip_prefix('"') {
        Some(r) => r.split_once('"')?.1,
        None => l.split_once(' ')?.1,
    };
    let low = args.to_ascii_lowercase();
    let clean = |s: &str| PathBuf::from(s.trim().trim_matches('"').trim());
    if let Some(i) = low.find("/select,") {
        let f = clean(&args[i + 8..]);
        return (f.is_absolute() && f.symlink_metadata().is_ok()).then(|| f.parent().map(|d| (d.to_path_buf(), Some(f.clone())))).flatten();
    }
    let d = clean(args);
    (d.is_absolute() && d.is_dir()).then_some((d, None))
}
/// Whether Glide shows this folder already. Each one counts for one window.
fn ahead(dir: &std::path::Path) -> bool {
    let mut all = AHEAD.lock().unwrap();
    all.retain(|a| a.1.elapsed() < Duration::from_secs(8));
    let low = |p: &std::path::Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let at = all.iter().position(|a| low(&a.0) == low(dir));
    at.map(|i| all.remove(i)).is_some()
}

unsafe fn veil(h: HWND) {
    let mut all = VEILED.lock().unwrap();
    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
    if ex & WS_EX_LAYERED.0 as isize != 0 {
        return;
    }
    SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
    if SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).is_ok() {
        all.push((h.0 as isize, ex));
    } else {
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
    }
}
unsafe fn unveil(h: HWND) {
    let mut all = VEILED.lock().unwrap();
    let Some(i) = all.iter().position(|v| v.0 == h.0 as isize) else { return };
    all.swap_remove(i);
    if IsWindow(Some(h)).as_bool() {
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        let now = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, now & !(WS_EX_LAYERED.0 as isize));
    }
}
/// Glide is closing: every window it was looking at is given back.
pub fn release() {
    let all: Vec<isize> = VEILED.lock().unwrap().iter().map(|v| v.0).collect();
    for h in all {
        unsafe { give_back(HWND(h as *mut _)) };
    }
}
unsafe fn give_back(h: HWND) {
    unveil(h);
    if IsWindow(Some(h)).as_bool() {
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
    }
}

/// A new File Explorer window: when it shows a folder, Glide shows it instead.
unsafe fn take(h: HWND) {
    veil(h);
    let _ = ShowWindow(h, SW_HIDE);
    let end = Instant::now() + Duration::from_secs(5);
    let mut opened: Option<Instant> = None;
    while Instant::now() < end {
        match shows(h) {
            Shows::Other if opened.is_none() => return give_back(h),
            Shows::Folder(d, sel) => {
                let Some(app) = APP.get() else { return give_back(h) };
                // Glide opens at once. Explorer selects the file a moment later.
                if opened.is_none() {
                    if !d.is_dir() {
                        return give_back(h);
                    }
                    if ahead(&d) {
                        opened = Some(Instant::now());
                        break;
                    }
                    crate::files::open_window(app, Some(d.to_string_lossy().into_owned()));
                }
                let since = *opened.get_or_insert_with(Instant::now);
                if !sel.is_empty() {
                    crate::files::point_at(app, sel);
                    break;
                }
                // Glide is open already and this window is out of sight, so waiting costs
                // nothing. In a large folder Explorer takes its time to select.
                if since.elapsed() > Duration::from_millis(2600) {
                    break;
                }
            }
            _ if !IsWindow(Some(h)).as_bool() => return,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    if opened.is_none() {
        return give_back(h);
    }
    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    std::thread::sleep(Duration::from_secs(2));
    // It would not close, so it must not stay hidden.
    if IsWindow(Some(h)).as_bool() {
        give_back(h);
    }
}
/* The bar beside Open and Save windows */

const WIDE: f64 = 236.0;

unsafe fn of_other_program(h: HWND) -> bool {
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    pid != GetCurrentProcessId()
}
/// The box where a file name is typed, in an Open, Save or folder window.
unsafe fn name_box(dlg: HWND) -> Option<HWND> {
    for id in [1148, 1152] {
        let Ok(c) = GetDlgItem(Some(dlg), id) else { continue };
        if class(c) == "Edit" {
            return Some(c);
        }
        let inner = FindWindowExW(Some(c), None, windows::core::w!("ComboBox"), None).ok().unwrap_or(c);
        if let Ok(e) = FindWindowExW(Some(inner), None, windows::core::w!("Edit"), None) {
            return Some(e);
        }
        if let Ok(e) = FindWindowExW(Some(c), None, windows::core::w!("Edit"), None) {
            return Some(e);
        }
    }
    None
}
unsafe fn is_file_window(h: HWND) -> bool {
    class(h) == "#32770" && of_other_program(h) && FindWindowExW(Some(h), None, windows::core::w!("DUIViewWndClassName"), None).is_ok() && name_box(h).is_some()
}

unsafe extern "system" fn on_front(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    if !DOCK.load(SeqCst) || h.0 as isize == BAR.load(SeqCst) {
        return;
    }
    if is_file_window(h) {
        DIALOG.store(h.0 as isize, SeqCst);
        place_bar(h);
    } else {
        hide_bar();
    }
}
unsafe extern "system" fn on_move(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && h.0 as isize == DIALOG.load(SeqCst) && h.0 as isize != 0 {
        place_bar(h);
    }
}
unsafe extern "system" fn on_gone(_: HWINEVENTHOOK, event: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if event == EVENT_OBJECT_DESTROY && obj == OBJID_WINDOW.0 {
        // Windows gives the number to another window later.
        if let Some(s) = SEEN.lock().unwrap().as_mut() {
            s.remove(&(h.0 as isize));
        }
    }
    if obj == OBJID_WINDOW.0 && h.0 as isize == DIALOG.load(SeqCst) && h.0 as isize != 0 {
        hide_bar();
    }
}

fn hide_bar() {
    DIALOG.store(0, SeqCst);
    let b = BAR.load(SeqCst);
    if b != 0 {
        unsafe {
            let _ = ShowWindow(HWND(b as *mut _), SW_HIDE);
        }
    }
}

/// Beside the window, on the side with room, without taking the keyboard from it.
unsafe fn place_bar(dlg: HWND) {
    let Some(app) = APP.get() else { return };
    let mut r = RECT::default();
    if GetWindowRect(dlg, &mut r).is_err() || IsIconic(dlg).as_bool() {
        return hide_bar();
    }
    let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromWindow(dlg, MONITOR_DEFAULTTONEAREST), &mut m);
    let k = app.get_webview_window("bar").and_then(|w| w.scale_factor().ok()).unwrap_or(1.0);
    let wide = (WIDE * k) as i32;
    let gap = (6.0 * k) as i32;
    let x = if r.right + gap + wide <= m.rcWork.right { r.right + gap } else { (r.left - gap - wide).max(m.rcWork.left) };
    let tall = (r.bottom - r.top).min((560.0 * k) as i32);
    let at = (x, r.top.max(m.rcWork.top), wide, tall);
    let b = BAR.load(SeqCst);
    if b != 0 {
        let _ = SetWindowPos(HWND(b as *mut _), Some(HWND_TOPMOST), at.0, at.1, at.2, at.3, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = app.emit_to("bar", "bar", ());
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if BAR.load(SeqCst) != 0 {
            return;
        }
        let Ok(w) = WebviewWindowBuilder::new(&app, "bar", WebviewUrl::App("bar.html".into())).title("Glide folders").decorations(false).shadow(true).always_on_top(true).skip_taskbar(true).resizable(false).focused(false).visible(false).build() else { return };
        let Ok(h) = w.hwnd().map(|h| HWND(h.0)) else { return };
        unsafe {
            // Clicks on the bar must leave the Open window active.
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
            BAR.store(h.0 as isize, SeqCst);
            if DIALOG.load(SeqCst) != 0 {
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), at.0, at.1, at.2, at.3, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_explorer_was_asked() {
        let d = std::env::temp_dir().join("glide asked, by explorer");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a, b.txt");
        std::fs::write(&f, "x").unwrap();
        let (ds, fs) = (d.display().to_string(), f.display().to_string());
        let both = Some((d.clone(), Some(f.clone())));
        assert_eq!(wanted(&format!("explorer.exe /select,\"{fs}\"")), both);
        assert_eq!(wanted(&format!("\"C:\\Windows\\explorer.exe\" /select, \"{fs}\"")), both);
        assert_eq!(wanted(&format!("explorer.exe \"/select,{fs}\"")), both);
        assert_eq!(wanted(&format!("C:\\Windows\\explorer.exe /e,/Select,{fs}")), both);
        assert_eq!(wanted(&format!("explorer \"{ds}\"")), Some((d.clone(), None)));
        for other in ["C:\\WINDOWS\\Explorer.EXE", "explorer.exe /factory,{75dff2b7-6936-4c06-a8bb-676a7b00b24b} -Embedding", "explorer.exe shell:Downloads", "explorer.exe https://example.com", "explorer.exe /select,Q:\\no\\such.txt"] {
            assert_eq!(wanted(other), None, "{other}");
        }
        assert_eq!(wanted(&format!("explorer.exe \"{fs}\"")), None);
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// Takes the Open or Save window to a folder, the way typing it there would, and
/// puts back the file name that was typed.
#[tauri::command(async)]
pub fn bar_go(path: PathBuf) -> Result<(), String> {
    let d = DIALOG.load(SeqCst);
    if d == 0 {
        return Err("The Open window is closed".into());
    }
    unsafe {
        let dlg = HWND(d as *mut _);
        let edit = name_box(dlg).ok_or("This window has no box for a name")?;
        let mut old = vec![0u16; 1024];
        let n = SendMessageW(edit, WM_GETTEXT, Some(WPARAM(old.len())), Some(LPARAM(old.as_mut_ptr() as isize))).0.max(0) as usize;
        old.truncate(n);
        old.push(0);
        let z: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
        SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(z.as_ptr() as isize)));
        let ok = GetDlgItem(Some(dlg), 1).map_err(|_| "This window has no Open button")?;
        SendMessageW(ok, BM_CLICK, None, None);
        std::thread::sleep(Duration::from_millis(250));
        if IsWindow(Some(dlg)).as_bool() {
            SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(old.as_ptr() as isize)));
            let _ = SetForegroundWindow(dlg);
        }
    }
    Ok(())
}
