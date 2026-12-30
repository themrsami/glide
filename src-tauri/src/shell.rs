//! Explorer integration: Ctrl+V, Delete and Win+E takeover, clipboard, menu entries.
//!
//! Anything Glide cannot handle (a protected folder, a virtual location, a
//! clipboard without files) is handed back to Explorer by replaying the key.
use std::ffi::c_void;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Marks keystrokes Glide itself sends, so the hook lets them through.
const MAGIC: usize = 0x474C_4944;
/// Key whose press was taken, so its repeat and release are taken too.
static SWALLOWED: AtomicU32 = AtomicU32::new(0);
static TAKE_FILES: AtomicBool = AtomicBool::new(false);
static TAKE_WIN_E: AtomicBool = AtomicBool::new(false);
static TAKE_WIN_V: AtomicBool = AtomicBool::new(false);
static TAKE_SPACE: AtomicBool = AtomicBool::new(false);
/// Space was taken from Explorer and is still down.
static SPACE_DOWN: AtomicBool = AtomicBool::new(false);
/// When Space was last heard of, in case its release was missed.
static SPACE_AT: AtomicU32 = AtomicU32::new(0);
/// When a letter or digit was last typed. A space right after it belongs to a name.
static TYPED: AtomicU32 = AtomicU32::new(0);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
type Press = (isize, u16, bool);
static TX: OnceLock<Mutex<Sender<Press>>> = OnceLock::new();

pub struct Clip {
    pub files: Vec<PathBuf>,
    pub cut: bool,
    pub seq: u32,
}

pub enum Ask {
    Paste(Clip, PathBuf),
    /// Selected items, and whether to skip the Recycle Bin.
    Delete(Vec<PathBuf>, bool),
    Window,
    /// Space on selected files.
    Look(Vec<PathBuf>),
    /// Win+V.
    Clips,
}

/// Starts the thread that serves intercepted keys.
pub fn serve(on: impl Fn(Ask) + Send + 'static) {
    let (tx, rx) = channel::<Press>();
    let _ = TX.set(Mutex::new(tx));
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for (hwnd, key, shift) in rx {
            let top = HWND(hwnd as *mut c_void);
            if key == VK_E.0 {
                on(Ask::Window);
                continue;
            }
            if key == VK_V.0 && hwnd == 0 {
                on(Ask::Clips);
                continue;
            }
            if key == VK_SPACE.0 {
                match selection(top) {
                    Some(s) => on(Ask::Look(s)),
                    None => replay(VK_SPACE, false),
                }
                continue;
            }
            // Explorer can be too busy to answer at first. Giving up then would
            // bring up its own dialog, so it is asked a few times.
            let mut ask = None;
            for i in 0..4 {
                if i > 0 {
                    std::thread::sleep(Duration::from_millis(60));
                }
                let Some(t) = folder_of(top) else { continue };
                if !writable(&t) {
                    break;
                }
                ask = if key == VK_DELETE.0 { selection(top).map(|s| Ask::Delete(s, shift)) } else { clipboard().map(|c| Ask::Paste(c, t)) };
                if ask.is_some() {
                    break;
                }
            }
            match ask {
                Some(a) => on(a),
                None => replay(VIRTUAL_KEY(key), shift),
            }
        }
    });
}

/// `files` takes Ctrl+V and Delete in Explorer; `win_e` and `win_v` take those keys.
pub fn set_hook(files: bool, win_e: bool, win_v: bool, space: bool) {
    TAKE_SPACE.store(space, SeqCst);
    if !space {
        SPACE_DOWN.store(false, SeqCst);
    }
    TAKE_WIN_V.store(win_v, SeqCst);
    TAKE_FILES.store(files, SeqCst);
    TAKE_WIN_E.store(win_e, SeqCst);
    let on = files || win_e || win_v || space;
    if on == (HOOK_THREAD.load(SeqCst) != 0) {
        return;
    }
    if !on {
        let id = HOOK_THREAD.swap(0, SeqCst);
        unsafe {
            let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        return;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || unsafe {
        let mut m = MSG::default();
        // Creates the message queue before anyone can post to it.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let module = GetModuleHandleW(None).map(|h| HINSTANCE(h.0)).ok();
        // Windows passes a key on, and in time drops the hook, when this thread
        // answers late. So it goes first, and the hook is renewed now and then.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0);
        let _ = tx.send(GetCurrentThreadId());
        SetTimer(None, 0, 60_000, None);
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER {
                if let Ok(new) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) {
                    if let Ok(old) = std::mem::replace(&mut hook, Ok(new)) {
                        let _ = UnhookWindowsHookEx(old);
                    }
                }
            }
        }
        if let Ok(h) = hook {
            let _ = UnhookWindowsHookEx(h);
        }
    });
    if let Ok(id) = rx.recv() {
        HOOK_THREAD.store(id, SeqCst);
    }
}

/// Must stay tiny: every key press on the PC passes through here.
unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
    let vk = k.vkCode as u16;
    if code == HC_ACTION as i32 && TAKE_SPACE.load(SeqCst) && k.dwExtraInfo != MAGIC {
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if vk == VK_SPACE.0 {
            if take_space(down, k.time) {
                return LRESULT(1);
            }
        } else if down && (0x30..=0x5A).contains(&vk) && !held(VK_CONTROL) {
            TYPED.store(k.time, SeqCst);
        }
    }
    if code == HC_ACTION as i32 && (vk == VK_V.0 || vk == VK_DELETE.0 || vk == VK_E.0) && k.dwExtraInfo != MAGIC {
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let taken = SWALLOWED.load(SeqCst) == vk as u32;
        if !down {
            if taken {
                SWALLOWED.store(0, SeqCst);
                return LRESULT(1);
            }
            return CallNextHookEx(None, code, w, l);
        }
        let (ctrl, shift) = (held(VK_CONTROL), held(VK_SHIFT));
        let win = held(VK_LWIN) || held(VK_RWIN);
        let plain = !held(VK_MENU) && !win;
        let files = TAKE_FILES.load(SeqCst);
        let hit = if vk == VK_V.0 && files && ctrl && !shift && plain {
            file_view_focused().filter(|_| IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok())
        } else if vk == VK_DELETE.0 && files && !ctrl && plain {
            file_view_focused()
        } else if vk == VK_E.0 && TAKE_WIN_E.load(SeqCst) && win && !ctrl && !shift && !held(VK_MENU) {
            Some(HWND::default())
        } else if vk == VK_V.0 && TAKE_WIN_V.load(SeqCst) && win && !ctrl && !shift && !held(VK_MENU) {
            Some(HWND::default())
        } else {
            None
        };
        if let Some(h) = hit {
            if taken {
                return LRESULT(1); // key repeat
            }
            if TX.get().is_some_and(|t| t.lock().is_ok_and(|t| t.send((h.0 as isize, vk, shift)).is_ok())) {
                SWALLOWED.store(vk as u32, SeqCst);
                if h.is_invalid() {
                    // Without another key in between, releasing Win would open Start.
                    press(&[(VIRTUAL_KEY(0xE8), false), (VIRTUAL_KEY(0xE8), true)]);
                }
                return LRESULT(1);
            }
        } else if taken {
            SWALLOWED.store(0, SeqCst);
        }
    }
    CallNextHookEx(None, code, w, l)
}

/// Takes Space from the file list of Explorer until it is let go.
unsafe fn take_space(down: bool, time: u32) -> bool {
    let quiet = time.wrapping_sub(SPACE_AT.swap(time, SeqCst));
    if SPACE_DOWN.load(SeqCst) && (!down || quiet < 1500) {
        if !down {
            SPACE_DOWN.store(false, SeqCst);
        }
        return true; // key repeat, or the release
    }
    let more = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(|k| held(k));
    if !down || more || time.wrapping_sub(TYPED.load(SeqCst)) < 1000 {
        return false;
    }
    let Some(h) = file_view_focused() else { return false };
    SPACE_DOWN.store(true, SeqCst);
    let sent = TX.get().is_some_and(|t| t.lock().is_ok_and(|t| t.send((h.0 as isize, VK_SPACE.0, false)).is_ok()));
    if !sent {
        SPACE_DOWN.store(false, SeqCst);
    }
    sent
}

/// Whether Space is down now. Windows doesn't count a key that was taken.
pub fn space_down() -> bool {
    SPACE_DOWN.load(SeqCst) || unsafe { held(VK_SPACE) }
}

/// Ctrl and Shift right now.
pub fn modifiers() -> (bool, bool) {
    unsafe { (held(VK_CONTROL), held(VK_SHIFT)) }
}

unsafe fn held(k: VIRTUAL_KEY) -> bool {
    GetAsyncKeyState(k.0 as i32) < 0
}

pub unsafe fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = GetClassNameW(h, &mut b);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// The Explorer or desktop window, but only when its file list has the
/// keyboard. Renaming, the address bar and search keep normal Ctrl+V.
unsafe fn file_view_focused() -> Option<HWND> {
    let top = GetForegroundWindow();
    if !matches!(class(top).as_str(), "CabinetWClass" | "Progman" | "WorkerW") {
        return None;
    }
    let mut g = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    GetGUIThreadInfo(GetWindowThreadProcessId(top, None), &mut g).ok()?;
    // In an open menu the keys belong to the menu.
    if g.flags.0 & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE).0 != 0 {
        return None;
    }
    matches!(class(g.hwndFocus).as_str(), "DirectUIHWND" | "SysListView32" | "SHELLDLL_DefView").then_some(top)
}

fn press(keys: &[(VIRTUAL_KEY, bool)]) {
    let v: Vec<INPUT> = keys
        .iter()
        .map(|&(k, up)| {
            let mut f = if up { KEYEVENTF_KEYUP } else { Default::default() };
            if k == VK_DELETE {
                f |= KEYEVENTF_EXTENDEDKEY;
            }
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: f, dwExtraInfo: MAGIC, ..Default::default() } } }
        })
        .collect();
    unsafe {
        SendInput(&v, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Hands a taken key back to whatever has the keyboard.
fn replay(k: VIRTUAL_KEY, shift: bool) {
    let m = if k == VK_V { VK_CONTROL } else { VK_SHIFT };
    let add = (k == VK_V || shift) && unsafe { !held(m) };
    let mut v = vec![(k, false), (k, true)];
    if add {
        v.insert(0, (m, false));
        v.push((m, true));
    }
    press(&v);
}

/// The shell view behind an Explorer window's active tab, or behind the desktop.
unsafe fn browser(top: HWND) -> Option<IShellBrowser> {
    let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
    let of = |d: IDispatch| -> windows::core::Result<IShellBrowser> { d.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser) };
    if class(top) != "CabinetWClass" {
        let (loc, none, mut h) = (VARIANT::from(0i32), VARIANT::default(), 0i32);
        return of(all.FindWindowSW(&loc, &none, SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH).ok()?).ok();
    }
    let active = FindWindowExW(Some(top), None, w!("ShellTabWindowClass"), None).ok();
    (0..all.Count().ok()?).find_map(|i| {
        let d = all.Item(&VARIANT::from(i)).ok()?;
        if d.cast::<IWebBrowser2>().ok()?.HWND().ok()?.0 != top.0 as isize {
            return None;
        }
        let b = of(d).ok()?;
        (!active.is_some_and(|a| b.GetWindow().is_ok_and(|h| h != a))).then_some(b)
    })
}

/// Folder shown in an Explorer window, or the desktop folder.
pub fn folder_of(top: HWND) -> Option<PathBuf> {
    unsafe {
        if class(top) != "CabinetWClass" {
            let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
            let r = p.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(p.0 as *const c_void));
            return r;
        }
        let folder: IPersistFolder2 = browser(top)?.QueryActiveShellView().ok()?.cast::<IFolderView>().ok()?.GetFolder().ok()?;
        let pidl = folder.GetCurFolder().ok()?;
        let mut b = vec![0u16; 32768];
        let ok = SHGetPathFromIDListEx(pidl, &mut b, GPFIDL_DEFAULT).as_bool();
        CoTaskMemFree(Some(pidl as *const c_void));
        let n = b.iter().position(|&c| c == 0).unwrap_or(0);
        (ok && n > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&b[..n])))
    }
}

/// What an Explorer window shows, once it shows something.
pub enum Shows {
    NotYet,
    /// Control Panel, This PC and other places that are not folders.
    Other,
    Folder(PathBuf, Vec<PathBuf>),
}
pub fn shows(top: HWND) -> Shows {
    unsafe {
        let Some(b) = browser(top) else { return Shows::NotYet };
        let Some(v) = b.QueryActiveShellView().ok().and_then(|v| v.cast::<IFolderView>().ok()) else { return Shows::NotYet };
        let Some(pidl) = v.GetFolder::<IPersistFolder2>().ok().and_then(|f| f.GetCurFolder().ok()) else { return Shows::NotYet };
        let mut b = vec![0u16; 32768];
        let ok = SHGetPathFromIDListEx(pidl, &mut b, GPFIDL_DEFAULT).as_bool();
        CoTaskMemFree(Some(pidl as *const c_void));
        let n = b.iter().position(|&c| c == 0).unwrap_or(0);
        if !ok || n == 0 {
            return Shows::Other;
        }
        let dir = PathBuf::from(std::ffi::OsString::from_wide(&b[..n]));
        let sel = v.Items::<IShellItemArray>(SVGIO_SELECTION).ok().and_then(|a| crate::ops::items_of(&a)).unwrap_or_default();
        Shows::Folder(dir, sel)
    }
}

/// Selected files. `None` if nothing is selected or any item is not a real file.
fn selection(top: HWND) -> Option<Vec<PathBuf>> {
    unsafe {
        let v: IFolderView = browser(top)?.QueryActiveShellView().ok()?.cast().ok()?;
        let a: IShellItemArray = v.Items(SVGIO_SELECTION).ok()?;
        crate::ops::items_of(&a).filter(|v| !v.is_empty())
    }
}

/// Name, root, total, free, and whether it can be unplugged.
pub fn drives() -> Vec<(String, String, u64, u64, bool)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| unsafe {
            let root = format!("{}:\\", (b'A' + i) as char);
            let z: Vec<u16> = root.encode_utf16().chain([0]).collect();
            let p = PCWSTR(z.as_ptr());
            let (mut free, mut total) = (0, 0);
            GetDiskFreeSpaceExW(p, Some(&mut free), Some(&mut total), None).ok()?;
            let mut n = [0u16; 64];
            let _ = GetVolumeInformationW(p, Some(&mut n), None, None, None, None);
            let label = String::from_utf16_lossy(&n[..n.iter().position(|&c| c == 0).unwrap_or(0)]);
            let kind = GetDriveTypeW(p);
            let name = match (label.is_empty(), kind) {
                (false, _) => label,
                (_, 2) => "USB drive".into(),
                (_, 4) => "Network drive".into(),
                _ => "Local Disk".into(),
            };
            Some((format!("{name} ({})", &root[..2]), root, total, free, kind == 2))
        })
        .collect()
}

/// The full form of a path that may hold short names such as `LENOVO~1`.
pub fn long(p: &Path) -> PathBuf {
    if !p.as_os_str().encode_wide().any(|c| c == b'~' as u16) {
        return p.to_path_buf();
    }
    let z = crate::ops::z(p);
    let mut b = vec![0u16; 32768];
    let n = unsafe { GetLongPathNameW(PCWSTR(z.as_ptr()), Some(&mut b)) } as usize;
    if n == 0 || n >= b.len() { p.to_path_buf() } else { std::ffi::OsString::from_wide(&b[..n]).into() }
}

/// Checks for permission to add files without creating anything.
pub fn writable(dir: &Path) -> bool {
    let z: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let h = CreateFileW(
            PCWSTR(z.as_ptr()),
            FILE_ADD_FILE.0 | FILE_ADD_SUBDIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        );
        h.map(|h| CloseHandle(h)).is_ok()
    }
}

fn open_clipboard() -> bool {
    (0..10).any(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(15));
        }
        unsafe { OpenClipboard(None).is_ok() }
    })
}

/// Files on the clipboard, if any.
pub fn clipboard() -> Option<Clip> {
    if !open_clipboard() {
        return None;
    }
    unsafe {
        let read = || -> Option<Clip> {
            let drop = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            let files: Vec<_> = (0..n)
                .map(|i| {
                    let mut b = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                    let l = DragQueryFileW(drop, i, Some(&mut b)) as usize;
                    PathBuf::from(std::ffi::OsString::from_wide(&b[..l]))
                })
                .collect();
            let mut effect = 0u32;
            if let Ok(h) = GetClipboardData(RegisterClipboardFormatW(w!("Preferred DropEffect"))) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u32;
                if !p.is_null() {
                    effect = p.read_unaligned();
                    let _ = GlobalUnlock(g);
                }
            }
            const MOVE: u32 = 2;
            const COPY: u32 = 1;
            let cut = effect & MOVE != 0 && effect & COPY == 0;
            (!files.is_empty()).then(|| Clip { files, cut, seq: GetClipboardSequenceNumber() })
        };
        let r = read();
        let _ = CloseClipboard();
        r
    }
}

/// A picture as PNG, or text, when the clipboard holds no files.
pub fn clip_content() -> Option<(&'static str, Vec<u8>)> {
    if !open_clipboard() {
        return None;
    }
    unsafe {
        let bytes = |format: u32| -> Option<Vec<u8>> {
            let g = HGLOBAL(GetClipboardData(format).ok()?.0);
            let p = GlobalLock(g) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
            let _ = GlobalUnlock(g);
            Some(v)
        };
        let read = || {
            // Office offers text and a picture of it; there the text is meant.
            if let Some(b) = bytes(13) {
                let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                if !w.is_empty() {
                    return Some(("txt", String::from_utf16_lossy(&w).into_bytes()));
                }
            }
            if let Some(b) = bytes(RegisterClipboardFormatW(w!("PNG"))).filter(|b| b.starts_with(b"\x89PNG")) {
                return Some(("png", b));
            }
            let bmp = windows::Win32::Graphics::Gdi::HBITMAP(GetClipboardData(2).ok()?.0);
            crate::ops::bitmap(bmp).map(|b| ("png", b))
        };
        let r = read();
        let _ = CloseClipboard();
        r
    }
}

/// The bytes of a clipboard format known by its name.
pub fn clip_format(name: &str) -> Option<Vec<u8>> {
    let z: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe {
        let f = RegisterClipboardFormatW(PCWSTR(z.as_ptr()));
        if IsClipboardFormatAvailable(f).is_err() || !open_clipboard() {
            return None;
        }
        let read = || {
            let g = HGLOBAL(GetClipboardData(f).ok()?.0);
            let p = GlobalLock(g) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
            let _ = GlobalUnlock(g);
            Some(v)
        };
        let r = read();
        let _ = CloseClipboard();
        r
    }
}
/// Replaces what is on the clipboard.
fn put_all(list: &[(u32, Vec<u8>)]) -> bool {
    if !open_clipboard() {
        return false;
    }
    unsafe {
        let put = |format: u32, data: &[u8]| -> windows::core::Result<()> {
            let g = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            let p = GlobalLock(g) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(format, Some(HANDLE(g.0))).map(|_| ())
        };
        let ok = EmptyClipboard().is_ok() && list.iter().all(|(f, d)| put(*f, d).is_ok());
        let _ = CloseClipboard();
        ok
    }
}
pub fn set_text(text: &str, html: &str, rtf: &str) -> bool {
    let mut v = vec![(13, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())];
    unsafe {
        for (n, t) in [(w!("HTML Format"), html), (w!("Rich Text Format"), rtf)] {
            if !t.is_empty() {
                v.push((RegisterClipboardFormatW(n), [t.as_bytes(), &[0]].concat()));
            }
        }
    }
    put_all(&v)
}
/// As PNG for newer programs, and as the plain picture every program knows.
pub fn set_picture(file: &[u8]) -> bool {
    let mut d = png::Decoder::new(file);
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let Ok(mut r) = d.read_info() else { return false };
    let mut px = vec![0; r.output_buffer_size()];
    let Ok(i) = r.next_frame(&mut px) else { return false };
    let (wide, tall, n) = (i.width as usize, i.height as usize, i.color_type.samples());
    let mut dib: Vec<u8> = Vec::with_capacity(40 + wide * tall * 4);
    for v in [40u32, wide as u32, tall as u32, 1 | 32 << 16, 0, (wide * tall * 4) as u32, 0, 0, 0, 0] {
        dib.extend(v.to_le_bytes());
    }
    for row in px.chunks_exact(i.line_size).take(tall).rev() {
        for p in row.chunks_exact(n).take(wide) {
            let (c, a) = match n {
                1 => ([p[0]; 3], 255),
                2 => ([p[0]; 3], p[1]),
                3 => ([p[0], p[1], p[2]], 255),
                _ => ([p[0], p[1], p[2]], p[3]),
            };
            // Programs that know no transparency get white behind it.
            let on = |v: u8| ((v as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
            dib.extend([on(c[2]), on(c[1]), on(c[0]), 255]);
        }
    }
    put_all(&[(unsafe { RegisterClipboardFormatW(w!("PNG")) }, file.to_vec()), (8, dib)])
}
/// Ctrl+V for the window `h`, once it has the keyboard again.
pub fn press_paste(h: HWND) {
    unsafe {
        for _ in 0..40 {
            if GetForegroundWindow() == h && ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_CONTROL].iter().any(|&k| held(k)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if GetForegroundWindow() != h {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
        let top = class(h);
        press(&[(VK_CONTROL, false)]);
        if matches!(top.as_str(), "CabinetWClass" | "Progman" | "WorkerW") && TAKE_FILES.load(SeqCst) {
            // In Explorer Glide itself does the pasting, so this one isn't marked as ours.
            if let Some(h) = file_view_focused().filter(|_| IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok()) {
                if TX.get().is_some_and(|t| t.lock().is_ok_and(|t| t.send((h.0 as isize, VK_V.0, false)).is_ok())) {
                    return press(&[(VK_CONTROL, true)]);
                }
            }
        }
        press(&[(VK_V, false), (VK_V, true), (VK_CONTROL, true)]);
    }
}

/// Makes a USB drive safe to unplug. Fails while anything on it is open.
pub fn eject(root: &Path) -> Result<(), String> {
    use windows::Win32::Storage::FileSystem::{CreateFileW, FlushFileBuffers, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::IO::DeviceIoControl;
    const LOCK: u32 = 0x0009_0018;
    const DISMOUNT: u32 = 0x0009_0020;
    const REMOVAL: u32 = 0x002D_4804;
    const EJECT: u32 = 0x002D_4808;
    let letter = root.to_string_lossy().chars().next().filter(|c| c.is_ascii_alphabetic()).ok_or("This isn't a drive")?;
    unsafe {
        let name = crate::ops::z(Path::new(&format!(r"\\.\{letter}:")));
        let h = CreateFileW(windows::core::PCWSTR(name.as_ptr()), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).map_err(|e| e.message())?;
        let _ = FlushFileBuffers(h);
        let go = |code: u32, data: Option<u8>| {
            let mut got = 0u32;
            DeviceIoControl(h, code, data.as_ref().map(|d| d as *const u8 as *const c_void), data.is_some() as u32, None, 0, Some(&mut got), None)
        };
        let locked = (0..10).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(150));
            }
            go(LOCK, None).is_ok()
        });
        let r = if !locked {
            Err("Something on this drive is still in use. Close it and try again".to_string())
        } else {
            go(DISMOUNT, None).and_then(|_| go(REMOVAL, Some(0))).and_then(|_| go(EJECT, None)).map_err(|e| e.message())
        };
        let _ = CloseHandle(h);
        r
    }
}

/// Puts files on the clipboard the way Explorer does, so either can paste them.
pub fn set_clipboard(files: &[PathBuf], cut: bool) -> bool {
    let header = DROPFILES { pFiles: std::mem::size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut drop = unsafe { std::slice::from_raw_parts(&header as *const _ as *const u8, std::mem::size_of::<DROPFILES>()) }.to_vec();
    for f in files {
        // Explorer only accepts backslashes.
        let w = f.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c });
        drop.extend(w.chain([0]).flat_map(u16::to_le_bytes));
    }
    drop.extend([0, 0]);
    let effect: u32 = if cut { 2 } else { 5 };
    if !open_clipboard() {
        return false;
    }
    unsafe {
        let put = |format: u32, data: &[u8]| -> windows::core::Result<()> {
            let g = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            let p = GlobalLock(g) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(format, Some(HANDLE(g.0))).map(|_| ())
        };
        let ok = EmptyClipboard().is_ok()
            && put(CF_HDROP.0 as u32, &drop).is_ok()
            && put(RegisterClipboardFormatW(w!("Preferred DropEffect")), &effect.to_le_bytes()).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

/// After a finished cut, the old paths are gone, so drop them from the clipboard.
pub fn clear_clipboard(seq: u32) {
    unsafe {
        if GetClipboardSequenceNumber() == seq && open_clipboard() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}

const MENUS: [&str; 2] = [r"Software\Classes\Directory\Background\shell\Glide", r"Software\Classes\Directory\shell\Glide"];
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Adds or removes the context menu entries and start-with-Windows.
pub fn register(on: bool, resident: bool) -> std::io::Result<()> {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let exe = std::env::current_exe()?.display().to_string();
    let (run, _) = hkcu.create_subkey(RUN)?;
    if on {
        for (i, m) in MENUS.iter().enumerate() {
            let (k, _) = hkcu.create_subkey(m)?;
            k.set_value("", &if i == 0 { "Paste with Glide" } else { "Paste into folder with Glide" })?;
            k.set_value("Icon", &exe)?;
            hkcu.create_subkey(format!(r"{m}\command"))?.0.set_value("", &format!("\"{exe}\" --paste \"%V\""))?;
        }
    } else {
        for m in MENUS {
            let _ = hkcu.delete_subkey_all(m);
        }
    }
    if on || resident {
        run.set_value("Glide", &format!("\"{exe}\" --hidden"))
    } else {
        let _ = run.delete_value("Glide");
        Ok(())
    }
}

const EXPLORER: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

/// Makes the File Explorer button on the taskbar open Glide, or undoes it.
pub fn register_taskbar(on: bool) -> std::io::Result<()> {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let cmd = format!(r"{EXPLORER}\shell\opennewwindow\command");
    let ours = format!("\"{}\" --files", std::env::current_exe()?.display());
    if on {
        let (k, _) = hkcu.create_subkey(&cmd)?;
        k.set_value("", &ours)?;
        k.set_value("DelegateExecute", &"")?;
    } else if hkcu.open_subkey(&cmd).and_then(|k| k.get_value::<String, _>("")).is_ok_and(|v| v == ours) {
        hkcu.delete_subkey_all(EXPLORER)?;
    }
    Ok(())
}

const FOLDERS: [&str; 2] = [r"Software\Classes\Directory\shell", r"Software\Classes\Drive\shell"];

/// Makes folders opened from anywhere in Windows open in Glide, or undoes it.
pub fn register_folders(on: bool) -> std::io::Result<()> {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let exe = std::env::current_exe()?.display().to_string();
    for f in FOLDERS {
        let (k, _) = hkcu.create_subkey(f)?;
        if on {
            let (v, _) = k.create_subkey("GlideOpen")?;
            v.set_value("", &"Open in Glide")?;
            v.set_value("Icon", &exe)?;
            v.create_subkey("command")?.0.set_value("", &format!("\"{exe}\" --open \"%V\""))?;
            k.set_value("", &"GlideOpen")?;
        } else {
            let _ = k.delete_subkey_all("GlideOpen");
            // Leave it alone if some other program has taken over since.
            if k.get_value::<String, _>("").is_ok_and(|v| v == "GlideOpen") {
                let _ = k.delete_value("");
            }
        }
    }
    Ok(())
}
