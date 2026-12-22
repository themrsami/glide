//! The clipboard that remembers: texts, pictures and files that were copied,
//! kept encrypted for this Windows user, and pasted again with two keys.
use crate::files::{err, Res};
use crate::{shell, thumbs};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_V};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Item {
    id: u32,
    /// text, link, code, color, image or files
    kind: String,
    /// For a picture, the words that were read in it.
    text: String,
    html: String,
    rtf: String,
    files: Vec<PathBuf>,
    /// Width and height of a picture.
    size: (u32, u32),
    bytes: u64,
    app: String,
    time: f64,
    pinned: bool,
    sum: String,
}
#[derive(Default)]
struct Store {
    dir: PathBuf,
    items: Vec<Item>,
    next: u32,
}
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
/// The window that gets what is pasted.
static BACK: AtomicIsize = AtomicIsize::new(0);
/// The clipboard window itself.
static MINE: AtomicIsize = AtomicIsize::new(0);
static SAVES: AtomicU32 = AtomicU32::new(0);

const KEEP: usize = 500;
const DAYS: f64 = 30.0 * 86_400.0;
const PICTURES: u64 = 300 << 20;

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}
fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/* Encryption by Windows, tied to the signed-in user */

fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
}
fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut c_void)));
        v
    }
}
pub fn lock_up(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptProtectData(&blob(b), PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
    Some(take(out))
}
pub fn open_up(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&blob(b), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
    Some(take(out))
}

/* Keeping */

impl Store {
    fn picture(&self, id: u32, small: bool) -> PathBuf {
        self.dir.join(format!("{id}{}", if small { "s" } else { "" }))
    }
    fn forget(&mut self, id: u32) {
        self.items.retain(|i| i.id != id);
        let _ = std::fs::remove_file(self.picture(id, false));
        let _ = std::fs::remove_file(self.picture(id, true));
    }
    /// What is old or too much goes, but never anything pinned.
    fn trim(&mut self) {
        let (mut n, mut bytes, old) = (0, 0, now() - DAYS);
        let mut out = Vec::new();
        for i in self.items.iter().filter(|i| !i.pinned) {
            n += 1;
            bytes += if i.kind == "image" { i.bytes } else { 0 };
            if n > KEEP || i.time < old || (bytes > PICTURES && i.kind == "image") {
                out.push(i.id);
            }
        }
        out.into_iter().for_each(|id| self.forget(id));
    }
}
/// Writes a moment later, so copying many things in a row writes once.
fn save() {
    let my = SAVES.fetch_add(1, SeqCst) + 1;
    if let Some(a) = APP.get() {
        let _ = a.emit("clips", ());
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        if SAVES.load(SeqCst) == my {
            write();
        }
    });
}
pub fn write() {
    let s = store();
    if s.dir.as_os_str().is_empty() {
        return;
    }
    if let Some(b) = serde_json::to_vec(&s.items).ok().and_then(|b| lock_up(&b)) {
        let t = s.dir.join("list.new");
        if std::fs::write(&t, b).is_ok() {
            let _ = std::fs::rename(&t, s.dir.join("list"));
        }
    }
}

fn kind_of(t: &str) -> &'static str {
    let s = t.trim();
    let one = !s.contains(char::is_whitespace);
    if one && s.len() > 9 && ["http://", "https://"].iter().any(|p| s.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p))) {
        return "link";
    }
    let hex = s.strip_prefix('#').is_some_and(|h| matches!(h.len(), 3 | 4 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()));
    if hex || (s.len() < 60 && s.ends_with(')') && ["rgb(", "rgba(", "hsl(", "hsla(", "oklch("].iter().any(|p| s.starts_with(p))) {
        return "color";
    }
    // Code shows in the ends of its lines and in words that prose doesn't have.
    let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let ends = lines.iter().filter(|l| l.ends_with([';', '{', '}', '>']) || l.ends_with("},") || l.ends_with(");") || l.ends_with("):")).count();
    let words = ["const ", "let ", "function ", "def ", "import ", "class ", "public ", "return ", "fn ", "#include", "SELECT ", "</", "=> ", "var ", "npm ", "pnpm ", "git ", "sudo ", "pip "];
    let starts = lines.iter().filter(|l| words.iter().any(|w| l.starts_with(w) || (w.len() < 4 && l.contains(w)))).count();
    if !lines.is_empty() && (ends * 2 > lines.len() || (starts * 3 >= lines.len() && (lines.len() > 1 || starts == 1 && s.contains(['(', '/', '=', '-', ';'])))) {
        return "code";
    }
    "text"
}

fn add(mut i: Item, picture: Option<Vec<u8>>) {
    let mut s = store();
    i.time = now();
    // Copied again, it moves to the top and stays pinned.
    if let Some(k) = s.items.iter().position(|o| o.sum == i.sum) {
        let mut o = s.items.remove(k);
        o.time = i.time;
        if !i.html.is_empty() {
            (o.html, o.rtf) = (i.html, i.rtf);
        }
        s.items.insert(0, o);
        drop(s);
        return save();
    }
    s.next += 1;
    i.id = s.next;
    let id = i.id;
    let path = s.picture(id, false);
    let small = s.picture(id, true);
    if let Some(p) = &picture {
        // Never in the clear on the disk.
        let Some(b) = lock_up(p) else { return };
        if std::fs::write(&path, b).is_err() {
            return;
        }
    }
    s.items.insert(0, i);
    s.trim();
    drop(s);
    if let Some(p) = picture {
        std::thread::spawn(move || {
            let t = std::env::temp_dir().join(format!("glide-clip-{}-{id}", std::process::id()));
            if std::fs::write(&t, &p).is_ok() {
                if let Some(b) = thumbs::decode(&t, 560).ok().and_then(|d| d.png()).and_then(|b| lock_up(&b)) {
                    let _ = std::fs::write(small, b);
                }
                // Words in a screenshot make it possible to find it.
                let words = crate::media::read_text(t.clone()).unwrap_or_default();
                let _ = std::fs::remove_file(&t);
                if let Some(i) = store().items.iter_mut().find(|i| i.id == id) {
                    i.text = words.chars().take(20_000).collect();
                }
                save();
            }
        });
    }
    save();
}

/* Listening */

unsafe fn app_of(h: HWND) -> String {
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == 0 {
        return String::new();
    }
    let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
    let mut b = [0u16; 1024];
    let mut n = b.len() as u32;
    let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
    let _ = CloseHandle(p);
    if r.is_err() {
        return String::new();
    }
    Path::new(&String::from_utf16_lossy(&b[..n as usize])).file_stem().unwrap_or_default().to_string_lossy().into_owned()
}
const SECRET: [&str; 12] = ["1password", "keepass", "keepassxc", "bitwarden", "lastpass", "dashlane", "enpass", "nordpass", "roboform", "protonpass", "proton pass", "keeper"];

/// What other programs ask not to be remembered, such as passwords.
unsafe fn private() -> bool {
    let has = |n: PCWSTR| IsClipboardFormatAvailable(RegisterClipboardFormatW(n)).is_ok();
    if has(w!("ExcludeClipboardContentFromMonitorProcessing")) || has(w!("Clipboard Viewer Ignore")) {
        return true;
    }
    shell::clip_format("CanIncludeInClipboardHistory").is_some_and(|b| b.iter().take(4).all(|&x| x == 0))
}

fn heard() {
    if !ON.load(SeqCst) || PAUSED.load(SeqCst) {
        return;
    }
    let app = unsafe {
        if private() {
            return;
        }
        let owner = GetClipboardOwner().map(|h| app_of(h)).unwrap_or_default();
        if owner.is_empty() || owner.eq_ignore_ascii_case("svchost") { app_of(GetForegroundWindow()) } else { owner }
    };
    if SECRET.iter().any(|s| app.to_lowercase().starts_with(s)) {
        return;
    }
    let sum = |b: &[u8]| blake3::hash(b).to_hex()[..32].to_string();
    if let Some(c) = shell::clipboard() {
        let all = c.files.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
        return add(Item { kind: "files".into(), sum: sum(all.to_lowercase().as_bytes()), files: c.files, app, ..Default::default() }, None);
    }
    match shell::clip_content() {
        Some(("txt", b)) if b.len() <= 2 << 20 => {
            let text = String::from_utf8_lossy(&b).into_owned();
            if text.trim().is_empty() {
                return;
            }
            let rich = |n: &str| shell::clip_format(n).filter(|b| b.len() < 1 << 20).map(|b| String::from_utf8_lossy(&b).trim_end_matches('\0').to_string()).unwrap_or_default();
            add(Item { kind: kind_of(&text).into(), bytes: b.len() as u64, sum: sum(&b), text, html: rich("HTML Format"), rtf: rich("Rich Text Format"), app, ..Default::default() }, None);
        }
        Some(("png", b)) if b.len() <= 60 << 20 => {
            let size = png::Decoder::new(&b[..]).read_info().map(|r| (r.info().width, r.info().height)).unwrap_or_default();
            add(Item { kind: "image".into(), bytes: b.len() as u64, sum: sum(&b), size, app, ..Default::default() }, Some(b));
        }
        _ => {}
    }
}

/// Remembers the window in use, so pasting still goes to the right one when
/// this window stays open, or was opened from the tray.
unsafe fn follow(h: HWND) {
    if h.is_invalid() || h.0 as isize == MINE.load(SeqCst) {
        return;
    }
    let mut b = [0u16; 64];
    let n = GetClassNameW(h, &mut b).max(0) as usize;
    let c = String::from_utf16_lossy(&b[..n]);
    // Glide has helper windows without a face that can come to the front too.
    let mut p = 0;
    GetWindowThreadProcessId(h, Some(&mut p));
    let n = GetWindowTextW(h, &mut b).max(0) as usize;
    if p == std::process::id() && (c != "Tauri Window" || String::from_utf16_lossy(&b[..n]) == "Glide clipboard") {
        return;
    }
    if !["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland", "XamlExplorerHostIslandWindow", "ForegroundStaging", "MultitaskingViewFrame", "#32768", "tray_icon_app"].contains(&c.as_str()) {
        BACK.store(h.0 as isize, SeqCst);
    }
}
unsafe extern "system" fn on_front(_: windows::Win32::UI::Accessibility::HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == 0 {
        follow(h);
    }
}

unsafe extern "system" fn on_message(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CLIPBOARDUPDATE => {
            // Programs write several formats one after another; the last word counts.
            SetTimer(Some(h), 1, 120, None);
        }
        WM_TIMER => {
            let _ = KillTimer(Some(h), 1);
            let _ = std::panic::catch_unwind(heard);
        }
        WM_HOTKEY => {
            if let Some(a) = APP.get() {
                show(a);
            }
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

/// Starts remembering. Called once.
pub fn start(app: &AppHandle, dir: PathBuf, on: bool) {
    let _ = APP.set(app.clone());
    ON.store(on, SeqCst);
    let _ = std::fs::create_dir_all(&dir);
    {
        let mut s = store();
        s.items = std::fs::read(dir.join("list")).ok().and_then(|b| open_up(&b)).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.next = s.items.iter().map(|i| i.id).max().unwrap_or(0);
        s.dir = dir;
        s.trim();
        // Pictures whose entry is gone.
        let known: std::collections::HashSet<u32> = s.items.iter().map(|i| i.id).collect();
        for f in std::fs::read_dir(&s.dir).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().trim_end_matches('s').parse::<u32>();
            if n.is_ok_and(|n| !known.contains(&n)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
    std::thread::spawn(|| unsafe {
        let module = GetModuleHandleW(None).map(|h| HINSTANCE(h.0)).unwrap_or_default();
        let class = WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: module, lpszClassName: w!("GlideClipboard"), ..Default::default() };
        RegisterClassW(&class);
        let Ok(h) = CreateWindowExW(Default::default(), w!("GlideClipboard"), w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module), None) else { return };
        let _ = AddClipboardFormatListener(h);
        let _ = RegisterHotKey(Some(h), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_V.0 as u32);
        let _hook = windows::Win32::UI::Accessibility::SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_front), 0, 0, WINEVENT_OUTOFCONTEXT);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}
pub fn set_on(on: bool) {
    ON.store(on, SeqCst);
}

/* The window */

const WIDE: f64 = 440.0;
const TALL: f64 = 600.0;

/// Opens beside the mouse, on the screen it is on.
pub fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("clips").filter(|w| w.is_visible().unwrap_or(false)) {
        let _ = w.hide();
        return;
    }
    let (x, y) = unsafe {
        follow(GetForegroundWindow());
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut i);
        let k = app.monitor_from_point(p.x as f64, p.y as f64).ok().flatten().map_or(1.0, |m| m.scale_factor());
        let (wide, tall) = ((WIDE * k) as i32, (TALL * k) as i32);
        let r = i.rcWork;
        ((p.x + 12).min(r.right - wide - 8).max(r.left + 8), (p.y - 60).min(r.bottom - tall - 8).max(r.top + 8))
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let at = tauri::PhysicalPosition::new(x, y);
        if let Some(w) = app.get_webview_window("clips") {
            let _ = w.set_position(at);
            let _ = app.emit_to("clips", "open", ());
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }
        if let Ok(w) = WebviewWindowBuilder::new(&app, "clips", WebviewUrl::App("clips.html".into())).title("Glide clipboard").inner_size(WIDE, TALL).resizable(false).decorations(false).shadow(true).always_on_top(true).skip_taskbar(true).visible(false).build() {
            MINE.store(w.hwnd().map_or(0, |h| h.0 as isize), SeqCst);
            let _ = w.set_position(at);
        }
    });
}

#[derive(Serialize)]
pub struct Card {
    id: u32,
    kind: String,
    text: String,
    /// How long the whole text is.
    long: usize,
    rich: bool,
    files: Vec<(PathBuf, bool, bool)>,
    count: usize,
    size: (u32, u32),
    bytes: u64,
    app: String,
    time: f64,
    pinned: bool,
}
#[derive(Serialize)]
pub struct Cards {
    items: Vec<Card>,
    paused: bool,
}
/// Newest first. Long texts are cut, as only their start shows.
#[tauri::command(async)]
pub fn clips(find: String) -> Cards {
    let words: Vec<String> = find.to_lowercase().split_whitespace().map(String::from).collect();
    let found: Vec<Item> = store().items.iter().filter(|i| {
        words.is_empty() || {
            let all = format!("{} {} {}", i.text, i.app, i.files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join(" ")).to_lowercase();
            words.iter().all(|w| all.contains(w.as_str()))
        }
    }).cloned().collect();
    let items = found.into_iter().map(|i| Card {
        id: i.id,
        long: i.text.chars().count(),
        text: i.text.chars().take(700).collect(),
        rich: !i.html.is_empty() || !i.rtf.is_empty(),
        count: i.files.len(),
        files: i.files.into_iter().take(4).map(|f| { let m = f.metadata(); (f, m.as_ref().is_ok_and(|m| m.is_dir()), m.is_ok()) }).collect(),
        kind: i.kind,
        size: i.size,
        bytes: i.bytes,
        app: i.app,
        time: i.time,
        pinned: i.pinned,
    }).collect();
    Cards { items, paused: PAUSED.load(SeqCst) }
}
fn one(id: u32) -> Res<Item> {
    store().items.iter().find(|i| i.id == id).cloned().ok_or_else(|| "This is no longer here".into())
}
#[tauri::command(async)]
pub fn clip_text(id: u32) -> Res<String> {
    one(id).map(|i| i.text)
}
fn picture(id: u32, small: bool) -> Res<Vec<u8>> {
    let (a, b) = { let s = store(); (s.picture(id, small), s.picture(id, false)) };
    let f = std::fs::read(a).or_else(|_| std::fs::read(b)).map_err(err)?;
    open_up(&f).ok_or_else(|| "This picture can't be read any more".into())
}
#[tauri::command(async)]
pub fn clip_picture(id: u32, small: bool) -> Res<tauri::ipc::Response> {
    picture(id, small).map(tauri::ipc::Response::new)
}
#[tauri::command(async)]
pub fn clip_pin(id: u32, on: bool) {
    if let Some(i) = store().items.iter_mut().find(|i| i.id == id) {
        i.pinned = on;
    }
    save();
}
#[tauri::command(async)]
pub fn clip_edit(id: u32, text: String) {
    if let Some(i) = store().items.iter_mut().find(|i| i.id == id && i.kind != "image" && i.kind != "files") {
        i.kind = kind_of(&text).into();
        i.sum = blake3::hash(text.as_bytes()).to_hex()[..32].to_string();
        i.bytes = text.len() as u64;
        i.text = text;
        (i.html, i.rtf) = Default::default();
    }
    save();
}
/// Without ids, everything that isn't pinned.
#[tauri::command(async)]
pub fn clip_forget(ids: Vec<u32>) {
    let mut s = store();
    let ids = if ids.is_empty() { s.items.iter().filter(|i| !i.pinned).map(|i| i.id).collect() } else { ids };
    ids.into_iter().for_each(|id| s.forget(id));
    drop(s);
    save();
}
#[tauri::command]
pub fn clip_pause(on: bool) {
    PAUSED.store(on, SeqCst);
}
#[tauri::command]
pub fn clip_show(app: AppHandle) {
    show(&app);
}

fn own(app: &AppHandle, h: HWND) -> Option<tauri::WebviewWindow> {
    app.webview_windows().into_values().find(|w| w.label().starts_with("files") && w.hwnd().is_ok_and(|x| x.0 == h.0))
}
/// Where pasting goes: the folder of a Glide window, or the name of a program,
/// and the window itself, so it goes exactly where the button says.
#[tauri::command(async)]
pub fn clip_target(app: AppHandle) -> (String, bool, i64) {
    let h = HWND(BACK.load(SeqCst) as *mut c_void);
    if unsafe { !IsWindow(Some(h)).as_bool() } {
        return Default::default();
    }
    if let Some(w) = own(&app, h) {
        return (w.title().unwrap_or_default(), true, h.0 as i64);
    }
    (unsafe { app_of(h) }, false, h.0 as i64)
}

/// Puts an entry back on the clipboard, and into the window that was in use before.
#[tauri::command(async)]
pub fn clip_use(app: AppHandle, ids: Vec<u32>, plain: bool, paste: bool, stay: bool, to: i64) -> Res<()> {
    let h = HWND(to as isize as *mut c_void);
    if paste && unsafe { !IsWindow(Some(h)).as_bool() } {
        return Err("The window to paste into was closed".into());
    }
    let all = ids.iter().map(|&id| one(id)).collect::<Res<Vec<_>>>()?;
    let first = all.first().ok_or("Nothing selected")?;
    let ok = if all.len() > 1 {
        let files: Vec<PathBuf> = all.iter().flat_map(|i| i.files.clone()).filter(|f| f.exists()).collect();
        if all.iter().all(|i| i.kind == "files") {
            shell::set_clipboard(&files, false)
        } else {
            let t: Vec<String> = all.iter().map(|i| if i.kind == "files" { i.files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\r\n") } else { i.text.clone() }).filter(|t| !t.is_empty()).collect();
            shell::set_text(&t.join("\r\n"), "", "")
        }
    } else if plain && first.kind == "image" {
        if first.text.is_empty() {
            return Err("There is no text in this picture".into());
        }
        shell::set_text(&first.text, "", "")
    } else if plain && first.kind == "files" {
        shell::set_text(&first.files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\r\n"), "", "")
    } else {
        match first.kind.as_str() {
            "files" => {
                let files: Vec<PathBuf> = first.files.iter().filter(|f| f.exists()).cloned().collect();
                if files.is_empty() {
                    return Err("These files were moved or deleted".into());
                }
                shell::set_clipboard(&files, false)
            }
            "image" => shell::set_picture(&picture(first.id, false)?),
            _ if plain => shell::set_text(&first.text, "", ""),
            _ => shell::set_text(&first.text, &first.html, &first.rtf),
        }
    };
    if !ok {
        return Err("Another program is using the clipboard".into());
    }
    if let Some(w) = app.get_webview_window("clips") {
        // Focus goes back first: a hidden window can't hand it over.
        if paste || !stay {
            unsafe {
                let _ = SetForegroundWindow(h);
            }
        }
        if !stay {
            let _ = w.hide();
        }
        if paste {
            // Glide's own windows paste into the folder they show, whatever has the focus there.
            match own(&app, h) {
                Some(f) => {
                    let files = shell::clipboard().is_some();
                    let text = if files || (first.kind == "image" && !plain) { String::new() } else { shell::clip_content().filter(|c| c.0 == "txt").map(|c| String::from_utf8_lossy(&c.1).into_owned()).unwrap_or_default() };
                    app.emit_to(f.label(), "paste", serde_json::json!({ "files": files, "text": text })).map_err(|e| e.to_string())?;
                }
                None => shell::press_paste(h),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorts_into_kinds() {
        for (t, k) in [
            ("https://example.com/a?b=1", "link"), ("see https://example.com now", "text"), ("#2c5b60", "color"), ("rgb(1, 2, 3)", "color"), ("#hashtag", "text"),
            ("const a = 1;\nlet b = 2;", "code"), ("<div>\n  <p>x</p>\n</div>", "code"), ("git commit -m \"x\"", "code"), ("def f(x):\n    return x", "code"),
            ("Hello, how are you?\nI am fine.", "text"), ("let me know", "text"), ("Import duties rose", "text"), ("", "text"),
        ] {
            assert_eq!(kind_of(t), k, "{t}");
        }
    }
    #[test]
    fn kept_unreadable() {
        let b = lock_up(b"a secret text").unwrap();
        assert!(!b.windows(6).any(|w| w == b"secret"));
        assert_eq!(open_up(&b).unwrap(), b"a secret text");
        assert!(open_up(b"broken").is_none());
    }
}
