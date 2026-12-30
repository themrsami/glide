//! Commands behind the file manager window.
use crate::{begin, menu, ops, remember, shell, track, App, Undo};
use glide_engine::watch::Eye;
use glide_engine::{Job, Op};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub type Res<T> = Result<T, String>;

pub fn err(e: std::io::Error) -> String {
    match e.raw_os_error() {
        Some(53 | 67) => "This computer or shared folder can't be reached".into(),
        Some(267) => "This is a file, not a folder".into(),
        Some(5) => "Access denied".into(),
        Some(2 | 3) => "This folder no longer exists".into(),
        Some(21) => "The drive is not ready".into(),
        Some(32) => "In use by another program".into(),
        Some(80 | 183) => "That name is already taken".into(),
        Some(123) => "That name has characters Windows does not allow".into(),
        _ => e.to_string().split(" (os error").next().unwrap_or("").into(),
    }
}

/* Windows */

/// Windows on their way. One is not in the list of windows until it is built, and
/// asking again in that moment must not make a second one.
static COMING: Mutex<Vec<String>> = Mutex::new(Vec::new());
struct Coming(String);
impl Coming {
    /// `None` when it is being made already, or is there.
    fn claim(app: &AppHandle, label: &str) -> Option<Self> {
        let mut all = COMING.lock().unwrap();
        if app.get_webview_window(label).is_some() || all.iter().any(|l| l == label) {
            return None;
        }
        all.push(label.into());
        Some(Coming(label.into()))
    }
}
impl Drop for Coming {
    fn drop(&mut self) {
        COMING.lock().unwrap().retain(|l| *l != self.0);
    }
}

/// When a folder was last asked for.
static ASKED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

pub fn open_window(app: &AppHandle, path: Option<String>) {
    *ASKED.lock().unwrap() = Some(std::time::Instant::now());
    let st = app.state::<App>();
    if let Some(p) = path {
        st.open.lock().unwrap().push(p);
    }
    if let Some(w) = app.get_webview_window("files") {
        // A window that was closed or minimized still holds its last picture. It
        // stays unseen until the page has drawn the new folder.
        if !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false) {
            cloak(&w, true);
            let w = w.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(450));
                cloak(&w, false);
            });
        }
        let _ = w.emit("open", ());
        insist(app);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    new_window(app, "files".into());
}

/// Opens a folder with these items selected.
pub fn show_in(app: &AppHandle, dir: &Path, items: Vec<PathBuf>) {
    app.state::<App>().reveal.lock().unwrap().extend(items);
    open_window(app, Some(dir.to_string_lossy().into_owned()));
}
/// Selects items in a folder that is open or about to be.
pub fn point_at(app: &AppHandle, items: Vec<PathBuf>) {
    // Kept first: the page asks for them as soon as it hears of them.
    app.state::<App>().reveal.lock().unwrap().extend(items);
    let _ = app.emit_to("files", "reveal", ());
    insist(app);
}
/// A page that is still starting on a busy PC can miss what it is told, without anyone
/// noticing. What it was asked stays here until it takes it, so it is told again.
fn insist(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let st = app.state::<App>();
        for wait in [120, 180, 300, 600, 1200, 2400, 4000] {
            std::thread::sleep(Duration::from_millis(wait));
            if st.open.lock().unwrap().is_empty() && st.reveal.lock().unwrap().is_empty() {
                return;
            }
            let _ = app.emit_to("files", "open", ());
        }
    });
}

/// Keeps a window off the screen while it is open and drawing.
fn cloak(w: &WebviewWindow, on: bool) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
    let Ok(h) = w.hwnd() else { return };
    let v = windows::core::BOOL::from(on);
    unsafe {
        let _ = DwmSetWindowAttribute(windows::Win32::Foundation::HWND(h.0), DWMWA_CLOAK, &v as *const _ as *const std::ffi::c_void, 4);
    }
}
/// The page has drawn what it was asked to open.
#[tauri::command]
pub fn files_ready(window: WebviewWindow) {
    cloak(&window, false);
}

/// The colour behind the page, so nothing white shows before it has drawn.
fn ground(app: &AppHandle) -> tauri::window::Color {
    let theme = app.state::<App>().settings.lock().unwrap().theme.clone();
    let light = match theme.as_str() {
        "light" => true,
        "dark" => false,
        _ => winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
            .map_or(true, |v| v != 0),
    };
    if light { tauri::window::Color(0xe4, 0xe9, 0xe6, 255) } else { tauri::window::Color(0x18, 0x21, 0x23, 255) }
}

/* Where windows were */

#[derive(Serialize, serde::Deserialize, Clone, Copy, PartialEq, Default, Debug)]
struct Spot {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    max: bool,
}
static SPOT: Mutex<Option<Spot>> = Mutex::new(None);
fn spot_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("window.json"))
}
fn spot(app: &AppHandle) -> Option<Spot> {
    if let Some(s) = *SPOT.lock().unwrap() {
        return Some(s);
    }
    serde_json::from_slice(&std::fs::read(spot_file(app)?).ok()?).ok()
}
/// Notes where a file manager window is, so the next one opens there.
pub fn moved(w: &tauri::Window) {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    static WRITING: AtomicBool = AtomicBool::new(false);
    if !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(true) || w.is_fullscreen().unwrap_or(true) {
        return;
    }
    let max = w.is_maximized().unwrap_or(false);
    let (Ok(p), Ok(s)) = (w.outer_position(), w.inner_size()) else { return };
    let was = spot(w.app_handle());
    // Of a maximized window the size it goes back to is kept.
    let new = match (max, was) {
        (true, Some(was)) => Spot { max, ..was },
        _ => Spot { x: p.x, y: p.y, w: s.width, h: s.height, max },
    };
    *SPOT.lock().unwrap() = Some(new);
    if was == Some(new) || WRITING.swap(true, SeqCst) {
        return;
    }
    let app = w.app_handle().clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        WRITING.store(false, SeqCst);
        if let (Some(f), Some(s)) = (spot_file(&app), *SPOT.lock().unwrap()) {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(f, serde_json::to_vec(&s).unwrap());
        }
    });
}
/// Where a new window goes: where the last one was, unless that screen is gone.
fn place_for(app: &AppHandle) -> Option<Spot> {
    let mut s = spot(app).filter(|s| s.w >= 400 && s.h >= 300)?;
    let taken: Vec<_> = app.webview_windows().values().filter(|w| w.label().starts_with("files") && w.is_visible().unwrap_or(false)).filter_map(|w| w.outer_position().ok()).collect();
    while taken.iter().any(|p| (p.x - s.x).abs() < 12 && (p.y - s.y).abs() < 12) {
        s.x += 32;
        s.y += 32;
        s.max = false;
    }
    // The bar at the top has to be within reach.
    let (mx, my) = (s.x + s.w as i32 / 2, s.y + 20);
    let all = app.available_monitors().ok()?;
    all.iter().any(|m| (m.position().x..m.position().x + m.size().width as i32).contains(&mx) && (m.position().y..m.position().y + m.size().height as i32 - 40).contains(&my)).then_some(s)
}

fn new_window(app: &AppHandle, label: String) {
    // The page asks what to open once it is up, so nothing asked meanwhile is lost.
    let Some(coming) = Coming::claim(app, &label) else { return };
    let app = app.clone();
    // Building a window from inside a command would block the event loop.
    std::thread::spawn(move || {
        let w = WebviewWindowBuilder::new(&app, label, WebviewUrl::App("files.html".into()))
            .title("Glide")
            .background_color(ground(&app))
            .inner_size(1180.0, 740.0)
            .min_inner_size(640.0, 420.0)
            .decorations(false)
            .shadow(true)
            .visible(false)
            .center()
            .build();
        drop(coming);
        if let Ok(w) = w {
            if let Some(s) = place_for(&app) {
                let _ = w.set_position(tauri::PhysicalPosition::new(s.x, s.y));
                let _ = w.set_size(tauri::PhysicalSize::new(s.w, s.h));
                if s.max {
                    cloak(&w, true);
                    let _ = w.maximize();
                    // The page takes this away once it has drawn.
                    let w = w.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(2500));
                        cloak(&w, false);
                    });
                }
            }
            std::thread::sleep(Duration::from_secs(4));
            // Normally the page shows itself once it has drawn; this is the safety net.
            let _ = w.show();
        }
    });
}

#[tauri::command]
pub fn window_new(app: AppHandle, path: Option<String>) {
    let st = app.state::<App>();
    if let Some(p) = path {
        st.open.lock().unwrap().push(p);
    }
    let id = st.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    new_window(&app, format!("files-{id}"));
}

#[tauri::command]
pub fn take_open(app: AppHandle) -> Vec<String> {
    std::mem::take(&mut *app.state::<App>().open.lock().unwrap())
}

#[tauri::command]
pub fn take_reveal(app: AppHandle) -> Vec<PathBuf> {
    std::mem::take(&mut *app.state::<App>().reveal.lock().unwrap())
}

#[tauri::command]
pub fn show_copier(app: AppHandle, settings: Option<bool>) {
    crate::show(&app, false);
    if settings == Some(true) {
        let _ = app.emit_to("main", "open-settings", ());
    }
}

/// Space held down shows a file for just that long. After a short press it stays open.
fn until_let_go(app: AppHandle) {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    static TURN: AtomicU32 = AtomicU32::new(0);
    let my = TURN.fetch_add(1, SeqCst) + 1;
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while shell::space_down() {
            std::thread::sleep(std::time::Duration::from_millis(8));
            if TURN.load(SeqCst) != my {
                return;
            }
        }
        if start.elapsed().as_millis() < 300 {
            return;
        }
        if let Some(v) = app.state::<App>().viewing.lock().unwrap().as_mut() {
            v["gone"] = true.into();
        }
        let _ = app.emit_to("viewer", "let-go", ());
    });
}

/// Files picked in File Explorer or on the desktop.
pub fn look(app: &AppHandle, paths: Vec<PathBuf>) {
    let list: Vec<_> = paths
        .iter()
        .filter_map(|p| {
            let m = std::fs::metadata(p).ok()?;
            let name = p.file_name()?.to_string_lossy();
            Some(serde_json::json!({ "name": name, "path": p, "size": m.file_size(), "time": ms(m.last_write_time() as i64), "dir": m.is_dir() }))
        })
        .collect();
    if !list.is_empty() {
        view_open(app.clone(), serde_json::json!({ "list": list, "at": 0, "from": "", "hold": true }));
    }
}

/// Shows files in the viewer window. It is made once and then kept for reuse.
#[tauri::command]
pub fn view_open(app: AppHandle, show: serde_json::Value) {
    let hold = show["hold"] == true;
    *app.state::<App>().viewing.lock().unwrap() = Some(show);
    if hold {
        until_let_go(app.clone());
    }
    if let Some(w) = app.get_webview_window("viewer") {
        let _ = w.unminimize();
        let _ = app.emit_to("viewer", "view", ());
        return;
    }
    make_viewer(app, 0);
}

/// Makes the viewer before it is wanted, so the first file shows at once too.
pub fn warm(app: &AppHandle) {
    // Stay out of the way while Windows is still signing in.
    make_viewer(app.clone(), if std::env::args().any(|a| a == "--hidden") { 25_000 } else { 1500 });
}
fn make_viewer(app: AppHandle, wait: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        // Making a window holds up all others for half a second. While folders are being
        // opened one after the other, that can wait. A file to be shown can't.
        while wait > 0 && ASKED.lock().unwrap().is_some_and(|t| t.elapsed().as_millis() < 1400) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let Some(_coming) = Coming::claim(&app, "viewer") else { return };
        let _ = WebviewWindowBuilder::new(&app, "viewer", WebviewUrl::App("viewer.html".into()))
            .title("Glide")
            .background_color(ground(&app))
            .inner_size(1080.0, 760.0)
            .min_inner_size(560.0, 400.0)
            // It is made while someone may be typing elsewhere.
            .focused(false)
            .decorations(false)
            .shadow(true)
            .visible(false)
            .center()
            .build();
    });
}

#[tauri::command]
pub fn view_take(app: AppHandle) -> Option<serde_json::Value> {
    app.state::<App>().viewing.lock().unwrap().clone()
}

/* Reading */

#[derive(Serialize, Default)]
pub struct Listing {
    path: String,
    names: Vec<String>,
    sizes: Vec<u64>,
    /// Milliseconds since 1970.
    times: Vec<i64>,
    /// 1 folder, 2 hidden, 4 link, 8 system, 16 read-only, 32 video, 64 only in the cloud, 128 always kept here.
    flags: Vec<u8>,
    created: Vec<i64>,
    writable: bool,
    /// OneDrive or another program keeps this folder in the cloud too.
    cloud: bool,
}

pub fn ms(ft: i64) -> i64 {
    ft / 10_000 - 11_644_473_600_000
}

/// Resolves what someone types into the address bar.
fn resolve(s: &str) -> PathBuf {
    let mut t = s.trim().trim_matches('"').replace('/', "\\");
    while let Some(a) = t.find('%') {
        let Some(b) = t[a + 1..].find('%') else { break };
        let Some(v) = std::env::var_os(&t[a + 1..a + 1 + b]) else { break };
        t.replace_range(a..a + b + 2, &v.to_string_lossy());
    }
    if let Some(r) = t.strip_prefix('~') {
        t = format!("{}{r}", std::env::var("USERPROFILE").unwrap_or_default());
    }
    if t.len() == 2 && t.ends_with(':') {
        t.push('\\');
    }
    t.into()
}

#[tauri::command(async)]
pub fn list(path: String) -> Res<Listing> {
    let p = resolve(&path);
    if !p.is_absolute() {
        return Err("This folder could not be found".into());
    }
    let mut l = Listing { writable: shell::writable(&p), cloud: crate::details::in_cloud(&p), ..Default::default() };
    let away = |e: std::io::Error| match p.ancestors().last() {
        Some(r) if matches!(e.raw_os_error(), Some(2 | 3 | 21)) && !r.exists() => "This drive is not connected. The folder comes back when the drive does".into(),
        _ => err(e),
    };
    for e in std::fs::read_dir(&p).map_err(away)?.flatten() {
        // On Windows this comes from the listing itself, not a second lookup.
        let Ok(m) = e.metadata() else { continue };
        let a = m.file_attributes();
        let link = m.file_type().is_symlink();
        let dir = a & 0x10 != 0;
        l.names.push(e.file_name().to_string_lossy().into_owned());
        l.sizes.push(m.file_size());
        l.times.push(ms(m.last_write_time() as i64));
        l.created.push(ms(m.creation_time() as i64));
        l.flags.push(((a & 0x44_1000 != 0) as u8) << 6 | ((a & 0x8_0000 != 0) as u8) << 7 | dir as u8 | ((a & 2 != 0) as u8) << 1 | (link as u8) << 2 | ((a & 4 != 0) as u8) << 3 | ((a & 1 != 0) as u8) << 4 | ((!dir && film(&e.path(), m.file_size(), m.last_write_time())) as u8) << 5);
    }
    l.path = p.display().to_string();
    Ok(l)
}

/// Whether a .ts or .mts file is video. Both TypeScript and recordings use these
/// names; recordings repeat the same byte at the start of every packet.
/// A folder is read again and again, so the answer is kept while the file stays the same.
fn film(p: &Path, size: u64, time: u64) -> bool {
    use std::io::Read;
    type Seen = HashMap<PathBuf, (u64, u64, bool)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    if size < 188 || !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ts") || e.eq_ignore_ascii_case("mts")) {
        return false;
    }
    if let Some(s) = SEEN.lock().unwrap().get_or_insert_default().get(p).filter(|s| (s.0, s.1) == (size, time)) {
        return s.2;
    }
    let mut b = [0u8; 384];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
    let is = [(0, 188), (4, 192)].iter().any(|&(from, step)| n > from + step && (from..n).step_by(step).all(|i| b[i] == 0x47));
    let mut all = SEEN.lock().unwrap();
    let all = all.get_or_insert_default();
    if all.len() > 20_000 {
        all.clear();
    }
    all.insert(p.to_path_buf(), (size, time, is));
    is
}
#[tauri::command(async)]
pub fn is_film(path: PathBuf) -> bool {
    path.metadata().is_ok_and(|m| film(&path, m.len(), m.last_write_time()))
}

/// Whether what was typed is a folder or a file, and where it is. `None` if there is no such thing.
#[tauri::command(async)]
pub fn what_is(path: String) -> Option<(PathBuf, bool, u64, i64)> {
    let p = resolve(&path);
    let m = std::fs::metadata(&p).ok().filter(|_| p.is_absolute())?;
    Some((p, m.is_dir(), m.file_size(), ms(m.last_write_time() as i64)))
}

/// What a finished job put into its folder: the names at the top level.
#[tauri::command(async)]
pub fn made(app: AppHandle, id: u32) -> Vec<PathBuf> {
    let st = app.state::<App>();
    let Some((job, dest)) = st.jobs.lock().unwrap().iter().find(|e| e.id == id).map(|e| (e.job.clone(), e.dest.clone())) else { return vec![] };
    let all: Vec<_> = job.made().into_iter().map(|m| m.1).filter(|p| p.parent() == Some(&dest)).collect();
    if !all.is_empty() {
        return all;
    }
    // Archives and converted pictures note what they made for undo.
    let undo = st.undo.lock().unwrap();
    match undo.last().map(|u| &u.1) {
        Some(Undo::Create(v)) if v.iter().all(|p| p.parent() == Some(&dest)) => v.clone(),
        _ => vec![],
    }
}

/// Makes a file of the picture or text on the clipboard.
#[tauri::command(async)]
pub fn clip_save(app: AppHandle, dir: PathBuf) -> Res<Option<(String, u64)>> {
    let Some((kind, bytes)) = shell::clip_content() else { return Ok(None) };
    let stamp = crate::pack::local_text(std::time::SystemTime::now());
    let p = crate::tools::free(&dir, &format!("{} {}", if kind == "png" { "Picture" } else { "Text" }, stamp.replace('T', " ").replace(':', ".")), &format!(".{kind}"));
    std::fs::write(&p, bytes).map_err(err)?;
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let step = remember(&app, Undo::Create(vec![p]));
    Ok(Some((name, step)))
}

#[derive(Serialize)]
pub struct Place {
    name: String,
    path: String,
    icon: &'static str,
}
#[tauri::command(async)]
pub fn places(app: AppHandle) -> (Vec<Place>, Vec<crate::drives::Drive>) {
    let ix = app.state::<App>().index.clone();
    std::thread::spawn(move || ix.sync_drives());
    let p = app.path();
    let known = [
        ("Desktop", p.desktop_dir(), "desktop"),
        ("Downloads", p.download_dir(), "downloads"),
        ("Documents", p.document_dir(), "documents"),
        ("Pictures", p.picture_dir(), "pictures"),
        ("Music", p.audio_dir(), "music"),
        ("Videos", p.video_dir(), "videos"),
        ("Home", p.home_dir(), "home"),
    ];
    let places = known.into_iter().filter_map(|(n, d, icon)| Some(Place { name: n.into(), path: d.ok()?.display().to_string(), icon })).collect();
    (places, crate::drives::all(&app))
}

#[derive(Serialize)]
pub struct Found {
    paths: Vec<String>,
    sizes: Vec<u64>,
    times: Vec<i64>,
    flags: Vec<u8>,
    total: usize,
    micros: u64,
    indexing: bool,
    indexed: usize,
    /// The place is not indexed and is being read right now.
    live: bool,
}

/// A search that reads folders itself, for places that are not indexed.
struct Live {
    key: (String, String),
    hits: Mutex<Vec<glide_engine::index::Hit>>,
    stop: std::sync::atomic::AtomicBool,
    done: std::sync::atomic::AtomicBool,
    start: std::time::Instant,
}
static LIVE: Mutex<Option<HashMap<String, std::sync::Arc<Live>>>> = Mutex::new(None);

fn live(win: &str, query: &str, scope: &str) -> std::sync::Arc<Live> {
    use std::sync::atomic::Ordering::SeqCst;
    let key = (query.to_string(), scope.to_string());
    let mut all = LIVE.lock().unwrap();
    let all = all.get_or_insert_default();
    if let Some(l) = all.get(win).filter(|l| l.key == key && (!l.done.load(SeqCst) || l.start.elapsed() < Duration::from_secs(20))) {
        return l.clone();
    }
    let l = std::sync::Arc::new(Live { key, hits: Default::default(), stop: false.into(), done: false.into(), start: std::time::Instant::now() });
    if let Some(old) = all.insert(win.into(), l.clone()) {
        old.stop.store(true, SeqCst);
    }
    let me = l.clone();
    std::thread::spawn(move || {
        let found = |h| {
            let mut v = me.hits.lock().unwrap();
            v.push(h);
            v.len() < 5000
        };
        glide_engine::index::look_through(&me.key.1, &me.key.0, found, &me.stop);
        me.done.store(true, SeqCst);
    });
    l
}
/// Nobody looks at the results any more.
#[tauri::command]
pub fn search_end(win: WebviewWindow) {
    if let Some(l) = LIVE.lock().unwrap().as_mut().and_then(|a| a.remove(win.label())) {
        l.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tauri::command(async)]
pub fn search(app: AppHandle, win: WebviewWindow, query: String, scope: Option<String>, limit: Option<usize>) -> Found {
    let limit = limit.unwrap_or(1000).min(100_000);
    let ix = &app.state::<App>().index;
    let t = std::time::Instant::now();
    let unknown = scope.as_deref().filter(|s| !ix.knows(s) && !query.trim().is_empty());
    let (hits, total, live) = if let Some(s) = unknown {
        let l = live(win.label(), &query, s);
        let done = || l.done.load(std::sync::atomic::Ordering::SeqCst);
        while !done() && t.elapsed() < Duration::from_millis(250) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let v = l.hits.lock().unwrap();
        (v.iter().take(limit).cloned().collect(), v.len(), Some(!done()))
    } else {
        let (hits, total) = ix.search(&query, scope.as_deref(), limit);
        (hits, total, None)
    };
    let micros = t.elapsed().as_micros() as u64;
    let mut f = Found { paths: vec![], sizes: vec![], times: vec![], flags: vec![], total, micros, indexing: live.unwrap_or_else(|| ix.scanning()), indexed: ix.len(), live: live.is_some() };
    for h in hits {
        f.paths.push(h.path);
        f.sizes.push(h.size);
        f.times.push(ms(h.mtime));
        f.flags.push(h.flags);
    }
    f
}

/// Sizes of folders, straight from the index.
#[tauri::command(async)]
pub fn folder_sizes(app: AppHandle, paths: Vec<String>) -> Vec<Option<(u64, u64)>> {
    app.state::<App>().index.folder_sizes(&paths)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Peek {
    text: Option<String>,
    size: u64,
    modified: i64,
    created: i64,
}

#[tauri::command(async)]
pub fn peek(path: PathBuf, max: Option<u64>) -> Res<Peek> {
    use std::io::Read;
    let m = std::fs::metadata(&path).map_err(err)?;
    let mut text = None;
    if m.is_file() {
        let mut b = Vec::new();
        std::fs::File::open(&path).map_err(err)?.take(max.unwrap_or(256 << 10).min(16 << 20)).read_to_end(&mut b).map_err(err)?;
        // Notepad and Excel still write UTF-16 at times.
        if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
            let w: Vec<u16> = r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            text = Some(String::from_utf16_lossy(&w));
        } else if !b.contains(&0) {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
            text = Some(String::from_utf8_lossy(b).into_owned());
        }
    }
    Ok(Peek { text, size: m.file_size(), modified: ms(m.last_write_time() as i64), created: ms(m.creation_time() as i64) })
}

/// The folders each window shows, with what watches them.
#[derive(Default)]
pub struct Watches(Mutex<HashMap<String, HashMap<PathBuf, Option<Eye>>>>);

fn eye_on(win: &WebviewWindow, p: &Path) -> Option<Eye> {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let eye = Eye::new(p, false, move |_| tx.send(()).is_ok())?;
    let (win, p) = (win.clone(), p.to_path_buf());
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            // Thousands of changes are one piece of news, but it never waits for them to end.
            std::thread::sleep(Duration::from_millis(60));
            while rx.try_recv().is_ok() {}
            let _ = win.emit_to(win.label(), "changed", &p);
        }
    });
    Some(eye)
}

/// Watches exactly these folders for one window.
#[tauri::command(async)]
pub fn watch(app: AppHandle, win: WebviewWindow, paths: Vec<PathBuf>) {
    let st = app.state::<App>();
    let want: HashSet<PathBuf> = paths.into_iter().collect();
    let (new, old) = {
        let mut all = st.watches.0.lock().unwrap();
        let e = all.entry(win.label().to_string()).or_default();
        let stale: Vec<_> = e.iter().filter(|(p, eye)| !want.contains(*p) || eye.as_ref().is_none_or(|w| w.gone())).map(|x| x.0.clone()).collect();
        let old: Vec<_> = stale.iter().filter_map(|p| e.remove(p)).collect();
        (want.into_iter().filter(|p| !e.contains_key(p)).collect::<Vec<_>>(), old)
    };
    // Outside the lock: a network folder can take its time to open.
    drop(old);
    for p in new {
        let eye = eye_on(&win, &p);
        st.watches.0.lock().unwrap().entry(win.label().to_string()).or_default().insert(p, eye);
    }
}
/// Closes the folders of a drive that is about to be taken out.
pub fn unwatch(app: &AppHandle, drive: char) {
    let st = app.state::<App>();
    let mut all = st.watches.0.lock().unwrap();
    let on = |p: &Path| p.to_string_lossy().chars().next().is_some_and(|c| c.eq_ignore_ascii_case(&drive));
    let old: Vec<_> = all.values_mut().flat_map(|w| w.extract_if(|p, _| on(p)).collect::<Vec<_>>()).collect();
    drop(all);
    drop(old);
}
/// A window that closed for good shows nothing any more.
pub fn unwatch_window(app: &AppHandle, label: &str) {
    let old = app.state::<App>().watches.0.lock().unwrap().remove(label);
    drop(old);
}
/// Drives came or went, so folders that could not be watched may be there again.
pub fn look_again(app: &AppHandle) {
    let all: Vec<(String, Vec<PathBuf>)> = app.state::<App>().watches.0.lock().unwrap().iter().map(|(l, w)| (l.clone(), w.keys().cloned().collect())).collect();
    for (l, paths) in all {
        if let Some(w) = app.get_webview_window(&l) {
            watch(app.clone(), w, paths);
        }
    }
}

/* Changing */

#[tauri::command(async)]
pub fn create(app: AppHandle, dir: PathBuf, name: String, folder: bool) -> Res<String> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) if !folder => (a.to_string(), format!(".{b}")),
        _ => (name.clone(), String::new()),
    };
    for n in 1.. {
        let name = if n == 1 { name.clone() } else { format!("{stem} ({n}){ext}") };
        let p = dir.join(&name);
        let r = if folder { std::fs::create_dir(&p) } else { std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map(|_| ()) };
        match r {
            Ok(()) => {
                remember(&app, Undo::Create(vec![p]));
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(err(e)),
        }
    }
    unreachable!()
}

/// Renames several items as one step, so undo reverts them together. Gives back its number.
#[tauri::command(async)]
pub fn rename(app: AppHandle, pairs: Vec<(PathBuf, String)>) -> Res<u64> {
    let mut done = Vec::new();
    let mut bad = None;
    for (from, name) in pairs {
        let to = from.with_file_name(&name);
        if name.is_empty() || name.contains(['\\', '/']) {
            bad = Some("That name has characters Windows does not allow".to_string());
            break;
        }
        if from == to {
            continue;
        }
        // Changing only upper and lower case is allowed.
        let same = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
        if !same && to.symlink_metadata().is_ok() {
            bad = Some(format!("{name} already exists"));
            break;
        }
        match std::fs::rename(&from, &to) {
            Ok(()) => done.push((from, to)),
            Err(e) => {
                bad = Some(err(e));
                break;
            }
        }
    }
    let step = if done.is_empty() { 0 } else { remember(&app, Undo::Rename(done)) };
    bad.map_or(Ok(step), Err)
}

#[tauri::command(async)]
pub fn delete(app: AppHandle, paths: Vec<PathBuf>, permanent: bool) -> u32 {
    crate::remove(&app, paths, permanent).0
}

/// Takes back the last step, or with `redo`, repeats the last one taken back. With `step`
/// only that one is meant: a button never takes back something else that came after it.
#[tauri::command(async)]
pub fn undo(app: AppHandle, redo: bool, step: Option<u64>) -> Res<String> {
    let st = app.state::<App>();
    let (from, to) = if redo { (&st.redo, &st.undo) } else { (&st.undo, &st.redo) };
    if let Some(n) = step {
        // A job writes its step down a moment after it is done.
        let there = || from.lock().unwrap().iter().any(|u| u.0 == n);
        if !(0..60).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
            there()
        }) {
            return Err("This can no longer be undone".into());
        }
        if from.lock().unwrap().last().is_none_or(|u| u.0 != n) {
            return Err("Something else was done since. Press Ctrl+Z to take that back first".into());
        }
    }
    let Some((n, u)) = from.lock().unwrap().pop() else { return Err(if redo { "Nothing to redo" } else { "Nothing to undo" }.into()) };
    let word = if redo { "redone" } else { "undone" };
    match revert(&app, u, word) {
        Ok((text, back)) => {
            to.lock().unwrap().push((n, back));
            Ok(text)
        }
        Err(Stuck { why, left, done }) => {
            // What could not be taken back stays, so it can be tried again.
            from.lock().unwrap().push((n, left));
            if let Some(d) = done {
                to.lock().unwrap().push((crate::next_step(), d));
            }
            Err(why)
        }
    }
}

/// A step that could not be taken back, or only in part.
struct Stuck {
    why: String,
    left: Undo,
    done: Option<Undo>,
}

fn revert(app: &AppHandle, u: Undo, word: &str) -> Result<(String, Undo), Stuck> {
    let count = |n: usize| if n == 1 { "1 item".to_string() } else { format!("{n} items") };
    let swap = |v: Vec<(PathBuf, PathBuf)>| v.into_iter().map(|(a, b)| (b, a)).collect::<Vec<_>>();
    // Each step's opposite is again a step of the same four kinds.
    Ok(match u {
        Undo::Rename(v) => {
            for i in (0..v.len()).rev() {
                let (from, to) = &v[i];
                let taken = from.symlink_metadata().is_ok() && from.to_string_lossy().to_lowercase() != to.to_string_lossy().to_lowercase();
                let r = if taken { Err("The old name is taken now".to_string()) } else { std::fs::rename(to, from).map_err(err) };
                if let Err(why) = r {
                    // All of them or none.
                    for (from, to) in &v[i + 1..] {
                        let _ = std::fs::rename(from, to);
                    }
                    return Err(Stuck { why, left: Undo::Rename(v), done: None });
                }
            }
            (format!("Rename {word}"), Undo::Rename(swap(v)))
        }
        Undo::Create(v) => {
            let v: Vec<_> = v.into_iter().filter(|p| p.symlink_metadata().is_ok()).collect();
            let text = format!("{} moved to the Recycle Bin", count(v.len()));
            let out = ops::Binned::default();
            if !v.is_empty() {
                // To the Recycle Bin, never for good.
                let job = ops::recycle(v.clone(), out.clone());
                track(app, job.clone(), "Undo".into(), PathBuf::new());
                job.wait();
                let left: Vec<_> = v.into_iter().filter(|p| p.symlink_metadata().is_ok()).collect();
                if !left.is_empty() {
                    let why = format!("{} could not be moved to the Recycle Bin", count(left.len()));
                    let some = !out.lock().unwrap().is_empty();
                    let done = some.then(|| Undo::Recycle(out));
                    return Err(Stuck { why, left: Undo::Create(left), done });
                }
            }
            (text, Undo::Recycle(out))
        }
        Undo::Recycle(v) => {
            let v = v.lock().unwrap().clone();
            let bad: HashSet<PathBuf> = ops::restore(&v).into_iter().collect();
            if !bad.is_empty() {
                let (left, done): (Vec<_>, Vec<_>) = v.into_iter().partition(|x| bad.contains(&x.0));
                let done = (!done.is_empty()).then(|| Undo::Create(done.into_iter().map(|x| x.0).collect()));
                let why = format!("{} could not be restored. Something with that name is there now, or the drive is missing", count(left.len()));
                return Err(Stuck { why, left: Undo::Recycle(std::sync::Arc::new(Mutex::new(left))), done });
            }
            (format!("{} restored", count(v.len())), Undo::Create(v.into_iter().map(|x| x.0).collect()))
        }
        Undo::Move(v) => {
            let mut by: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
            for (from, to) in &v {
                by.entry(from.parent().unwrap_or(Path::new("")).into()).or_default().push(to.clone());
            }
            let mut why = None;
            for (dest, src) in by {
                match begin(app, src, dest, Op::Move, false) {
                    Ok(j) => j.wait(),
                    Err(e) => why = Some(e),
                }
            }
            // A file that got another name on the way is renamed back.
            for (from, to) in &v {
                if let (Some(a), Some(d)) = (to.file_name(), from.parent()) {
                    if from.file_name() != Some(a) && from.symlink_metadata().is_err() {
                        let _ = std::fs::rename(d.join(a), from);
                    }
                }
            }
            let (left, done): (Vec<_>, Vec<_>) = v.into_iter().partition(|(_, to)| to.symlink_metadata().is_ok());
            if !left.is_empty() {
                let why = why.unwrap_or_else(|| format!("{} could not be moved back", count(left.len())));
                return Err(Stuck { why, left: Undo::Move(left), done: (!done.is_empty()).then(|| Undo::Move(swap(done))) });
            }
            (format!("Move {word}"), Undo::Move(swap(done)))
        }
        Undo::Many(mut v) => {
            let mut back = Vec::new();
            while let Some(u) = v.pop() {
                match revert(app, u, word) {
                    Ok(b) => back.push(b.1),
                    Err(s) => {
                        v.push(s.left);
                        back.extend(s.done);
                        return Err(Stuck { why: s.why, left: Undo::Many(v), done: (!back.is_empty()).then_some(Undo::Many(back)) });
                    }
                }
            }
            (format!("Sync {word}"), Undo::Many(back))
        }
    })
}

#[tauri::command(async)]
pub fn bin_list() -> Vec<ops::BinItem> {
    ops::bin_list()
}
#[tauri::command(async)]
pub fn bin_restore(items: Vec<(PathBuf, PathBuf)>) -> Res<()> {
    let bad = ops::restore(&items);
    if bad.is_empty() { Ok(()) } else { Err(format!("{} could not be restored, because something with that name exists or the drive is missing", bad.len())) }
}
#[tauri::command(async)]
pub fn bin_empty() {
    ops::bin_empty()
}
/// Deletes items in the bin for good, together with their records.
#[tauri::command(async)]
pub fn bin_delete(app: AppHandle, bins: Vec<PathBuf>) {
    let all = bins.iter().flat_map(|b| {
        let n = b.file_name().unwrap_or_default().to_string_lossy().replacen("$R", "$I", 1);
        [b.clone(), b.with_file_name(n)]
    });
    let job = Job::delete(&all.collect::<Vec<_>>());
    let n = bins.len();
    track(&app, job, if n == 1 { "1 item".into() } else { format!("{n} items") }, PathBuf::new());
}

/* Shell */

#[tauri::command(async)]
pub fn open_path(path: PathBuf, verb: Option<String>) -> Res<Option<String>> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) && verb.is_none() {
        if let Some(t) = ops::shortcut(&path).filter(|t| t.is_dir()) {
            return Ok(Some(t.display().to_string()));
        }
    }
    if verb.as_deref() == Some("explore") {
        crate::catch::quiet();
    }
    ops::execute(&path, verb.as_deref().unwrap_or(""), "", path.parent()).map(|_| None)
}

#[tauri::command(async)]
pub fn terminal(dir: PathBuf) -> Res<()> {
    let arg = format!("-d \"{}\"", dir.display().to_string().trim_end_matches('\\').to_string() + if dir.parent().is_none() { "\\." } else { "" });
    ops::execute(Path::new("wt.exe"), "", &arg, None).or_else(|_| ops::execute(Path::new("powershell.exe"), "", "", Some(&dir)))
}

#[tauri::command]
pub fn properties(paths: Vec<PathBuf>) {
    ops::properties(paths)
}

#[tauri::command(async)]
pub fn menu_open(paths: Vec<PathBuf>, folder: Option<PathBuf>) -> Vec<menu::Entry> {
    menu::open(paths, folder)
}
#[tauri::command(async)]
pub fn menu_sub(handle: i64) -> Vec<menu::Entry> {
    menu::sub(handle)
}
#[tauri::command(async)]
pub fn menu_run(id: u32) {
    menu::run(id)
}
#[tauri::command(async)]
pub fn menu_close() {
    menu::close()
}

#[tauri::command(async)]
pub fn make_shortcut(paths: Vec<PathBuf>, dest: PathBuf) -> Res<()> {
    for p in paths {
        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Drive".into());
        let at = (1..).map(|i| dest.join(if i == 1 { format!("{n} - Shortcut.lnk") } else { format!("{n} - Shortcut ({i}).lnk") })).find(|p| !p.exists()).unwrap();
        ops::make_shortcut(&p, &at)?;
    }
    Ok(())
}

#[tauri::command(async)]
pub fn elevated(win: WebviewWindow, kind: String, paths: Vec<PathBuf>, dest: PathBuf, name: String) -> Res<()> {
    let h = win.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    ops::elevated(&kind, paths, dest, name, h)
}

/// Starts a system drag; drops on our own windows come back as drop events. With the
/// right button the drop asks what to do.
#[tauri::command]
pub fn drag_out(app: AppHandle, win: WebviewWindow, paths: Vec<PathBuf>, right: Option<bool>) {
    let _ = app.run_on_main_thread(move || {
        ops::drag(&paths, right == Some(true));
        let _ = win.emit_to(win.label(), "dragend", ());
    });
}

/// Ctrl, Shift, Alt and the right button at this moment, for deciding between copy, move and link.
#[tauri::command]
pub fn modifiers() -> (bool, bool, bool, bool) {
    shell::modifiers()
}
/// What letting go here would do, so the pointer says so: move, copy, link or none.
#[tauri::command]
pub fn drag_says(what: String) {
    ops::SAYS.store(match what.as_str() { "none" => 1, "move" => 2, "copy" => 3, "link" => 4, _ => 0 }, std::sync::atomic::Ordering::SeqCst);
}

#[tauri::command]
pub fn same_drive(a: PathBuf, b: PathBuf) -> bool {
    a.components().next().map(|c| c.as_os_str().to_ascii_lowercase()) == b.components().next().map(|c| c.as_os_str().to_ascii_lowercase())
}

/* Archives, using the tar that ships with Windows */

#[tauri::command(async)]
pub fn archive(app: AppHandle, paths: Vec<PathBuf>, extract: bool) -> Res<()> {
    use std::os::windows::process::CommandExt;
    let mut paths = paths;
    if extract {
        // Protected ones and RAR are read by Glide itself. All passwords are asked for before anything starts.
        let (own, rest): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| crate::lock::has_ext(p, "rar") || crate::pack::locked(p));
        if let Some(p) = own.iter().find(|p| crate::lock::key(p).is_none() && crate::pack::locked(p)) {
            return Err(crate::lock::ask(p));
        }
        for p in own {
            let to = p.parent().ok_or("Nothing to do here")?.to_path_buf();
            crate::pack::pack_extract(app.clone(), p, vec![], to)?;
        }
        if rest.is_empty() {
            return Ok(());
        }
        paths = rest;
    }
    let first = paths.first().ok_or("Nothing selected")?.clone();
    let dir = first.parent().ok_or("Nothing to do here")?.to_path_buf();
    let stem = first.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let free = |ext: &str| (1..).map(|i| dir.join(if i == 1 { format!("{stem}{ext}") } else { format!("{stem} ({i}){ext}") })).find(|p| !p.exists()).unwrap();
    let tar = PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32\\tar.exe");
    let title = first.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let runs: Vec<(std::process::Command, PathBuf)> = if extract {
        paths
            .iter()
            .map(|p| {
                let s = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let out = (1..).map(|i| dir.join(if i == 1 { s.clone() } else { format!("{s} ({i})") })).find(|p| !p.exists()).unwrap();
                std::fs::create_dir(&out).map_err(err)?;
                let mut c = std::process::Command::new(&tar);
                c.arg("-xf").arg(p).arg("-C").arg(&out);
                Ok((c, out))
            })
            .collect::<Res<_>>()?
    } else {
        let out = free(".zip");
        let mut c = std::process::Command::new(&tar);
        c.arg("-a").arg("-cf").arg(&out).arg("-C").arg(&dir).arg("--");
        c.args(paths.iter().filter_map(|p| p.file_name()));
        vec![(c, out)]
    };
    let dest = dir.clone();
    let made = runs.iter().map(|r| r.1.clone()).collect();
    let job = Job::custom(Op::Archive, runs.len() as u64, move |job| {
        for (mut c, out) in runs {
            let name = out.file_name().unwrap_or_default().to_string_lossy().into_owned();
            job.step(0, &name);
            const NO_WINDOW: u32 = 0x0800_0000;
            let child = c.creation_flags(NO_WINDOW).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            let Ok(mut child) = child else { return job.report(&out, "Windows' archive tool could not start") };
            let ok = loop {
                if job.stopping() {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Only what this job was writing.
                    let _ = if out.is_dir() { std::fs::remove_dir_all(&out) } else { std::fs::remove_file(&out) };
                    return;
                }
                match child.try_wait() {
                    Ok(Some(s)) => break s.success(),
                    Ok(None) => std::thread::sleep(Duration::from_millis(40)),
                    Err(_) => break false,
                }
            };
            if !ok {
                job.report(&out, "The archive could not be completed. It may be damaged or protected by a password");
            }
            job.step(1, &name);
        }
    });
    track(&app, job, title, dest);
    remember(&app, Undo::Create(made));
    Ok(())
}
