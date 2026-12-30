#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod ai;
mod catch;
mod ai_tools;
mod clip;
mod code;
mod details;
mod device;
mod drives;
mod edit;
mod erase;
mod heal;
mod files;
mod git;
mod grow;
mod history;
mod find;
mod lock;
mod media;
mod pack;
mod page;
mod photos;
mod sync;
mod tidy;
mod menu;
mod ops;
mod select;
mod share;
mod shell;
mod thumbs;
mod ssh;
mod term;
mod tools;
mod tray;
mod unfinished;

use glide_engine::{index::Index, Job, Op, Options, Policy, State};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    is_default: bool,
    /// Folders and Win+E open in Glide instead of File Explorer.
    open_folders: bool,
    /// The File Explorer button on the taskbar opens Glide. Follows `open_folders` until chosen.
    taskbar: Option<bool>,
    /// system, light or dark.
    theme: String,
    accent: String,
    /// Photos, videos, PDFs and Markdown open in Glide's own viewer.
    viewer: bool,
    policy: String,
    /// Every copy is read back and compared.
    verify: bool,
    auto_close: bool,
    /// Remember what is copied.
    clipboard: bool,
    /// Win+V opens it.
    win_v: bool,
    /// Read the words in photos, so search finds them.
    photo_words: bool,
    /// Keep earlier versions of files, in these folders or else in Documents and Desktop.
    history: bool,
    history_in: Option<Vec<PathBuf>>,
    /// The most room they may take, in MB.
    history_room: u64,
    /// A bar of Glide's folders beside the Open and Save windows of other programs.
    dock: bool,
    /// Space shows the selected file, also in File Explorer and on the desktop.
    space: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { is_default: false, open_folders: false, taskbar: None, theme: "system".into(), accent: "petrol".into(), viewer: true, policy: "ask".into(), verify: false, auto_close: true, clipboard: true, win_v: false, photo_words: true, history: true, history_in: None, history_room: 2048, dock: true, space: true }
    }
}

impl Settings {
    fn resident(&self) -> bool {
        self.is_default || self.open_folders || self.clipboard
    }
    fn on_taskbar(&self) -> bool {
        self.taskbar.unwrap_or(self.open_folders)
    }
}

struct Entry {
    id: u32,
    job: Arc<Job>,
    title: String,
    dest: PathBuf,
    /// The undo step this job will leave behind, if it is known before.
    step: Option<u64>,
    /// The newest step there was when the job began.
    since: u64,
}

/// One step that Ctrl+Z takes back.
#[derive(Clone)]
enum Undo {
    Rename(Vec<(PathBuf, PathBuf)>),
    /// New items, whether created or copied.
    Create(Vec<PathBuf>),
    Recycle(ops::Binned),
    Move(Vec<(PathBuf, PathBuf)>),
    /// Several steps that belong together, oldest first.
    Many(Vec<Undo>),
}

#[derive(Default)]
struct App {
    index: Arc<Index>,
    /// Each with its number, so a button can take back exactly what it says.
    undo: Mutex<Vec<(u64, Undo)>>,
    redo: Mutex<Vec<(u64, Undo)>>,
    /// Folders waiting for a file manager window to open them.
    open: Mutex<Vec<String>>,
    /// Files to select once their folder shows.
    reveal: Mutex<Vec<PathBuf>>,
    /// Files on their way to the viewer window.
    viewing: Mutex<Option<serde_json::Value>>,
    watches: files::Watches,
    jobs: Mutex<Vec<Entry>>,
    wake: Condvar,
    next: AtomicU32,
    settings: Mutex<Settings>,
    /// The window opened by itself for a paste, so it may close by itself too.
    auto_shown: AtomicBool,
    /// Files from Send to, held until the interface asks for them.
    sent: Mutex<Vec<String>>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct View {
    id: u32,
    title: String,
    dest: String,
    op: &'static str,
    retryable: bool,
    state: &'static str,
    scanning: bool,
    total_files: u64,
    total_bytes: u64,
    done_files: u64,
    done_bytes: u64,
    skipped: u64,
    failed: u64,
    conflicts: u64,
    conflict_names: Vec<String>,
    current: String,
    seconds: f64,
    fatal: Option<String>,
    verify: bool,
    checked_bytes: u64,
    /// What takes this job back, or 0 when nothing does.
    step: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Update {
    jobs: Vec<View>,
    auto_shown: bool,
}

fn view(e: &Entry, last: Option<u64>) -> View {
    let s = e.job.snapshot();
    let step = match (e.step, e.job.op()) {
        _ if s.state != State::Done => 0,
        (Some(n), Op::Copy | Op::Move) if e.job.made_any() => n,
        (Some(n), Op::Recycle) if s.done_files > 0 => n,
        (None, Op::Archive) => last.filter(|&n| n > e.since).unwrap_or(0),
        _ => 0,
    };
    View {
        id: e.id,
        title: e.title.clone(),
        dest: e.dest.display().to_string(),
        op: match e.job.op() {
            Op::Copy => "copy",
            Op::Move => "move",
            Op::Delete => "delete",
            Op::Recycle => "recycle",
            Op::Archive => "archive",
        },
        retryable: s.retryable,
        state: match s.state {
            State::Running if s.paused => "paused",
            State::Running => "running",
            State::Waiting => "waiting",
            State::Done => "done",
            State::Cancelled => "cancelled",
        },
        scanning: s.scanning,
        total_files: s.total_files,
        total_bytes: s.total_bytes,
        done_files: s.done_files,
        done_bytes: s.done_bytes,
        skipped: s.skipped,
        failed: s.failed,
        conflicts: s.conflicts,
        conflict_names: if s.state == State::Waiting { e.job.conflict_names(3) } else { vec![] },
        current: s.current,
        seconds: s.elapsed.as_secs_f64(),
        fatal: s.fatal,
        verify: s.verify,
        checked_bytes: s.checked_bytes,
        step,
    }
}

impl App {
    fn update(&self) -> Update {
        let last = self.undo.lock().unwrap().last().map(|u| u.0);
        Update { jobs: self.jobs.lock().unwrap().iter().map(|e| view(e, last)).collect(), auto_shown: self.auto_shown.load(SeqCst) }
    }
}

fn busy(j: &Job) -> bool {
    matches!(j.state(), State::Running | State::Waiting)
}

fn policy(s: &str) -> Policy {
    match s {
        "replace" => Policy::Replace,
        "skip" => Policy::Skip,
        "both" => Policy::KeepBoth,
        "newer" => Policy::Newer,
        _ => Policy::Ask,
    }
}

static STEPS: AtomicU64 = AtomicU64::new(0);
/// A number for a step that is still to come.
fn next_step() -> u64 {
    STEPS.fetch_add(1, SeqCst) + 1
}
/// Records a step for Ctrl+Z. Anything new ends the chain of redos.
fn remember(app: &AppHandle, u: Undo) -> u64 {
    let n = next_step();
    remember_as(app, n, u);
    n
}
fn remember_as(app: &AppHandle, n: u64, u: Undo) {
    let st = app.state::<App>();
    st.redo.lock().unwrap().clear();
    let mut v = st.undo.lock().unwrap();
    v.push((n, u));
    if v.len() > 100 {
        v.remove(0);
    }
}

fn name_of(paths: &[PathBuf]) -> String {
    match paths {
        [one] => one.file_name().unwrap_or(one.as_os_str()).to_string_lossy().into_owned(),
        many => format!("{} items", many.len()),
    }
}

fn begin(app: &AppHandle, sources: Vec<PathBuf>, dest: PathBuf, op: Op, undoable: bool) -> Result<Arc<Job>, String> {
    let s = app.state::<App>().settings.lock().unwrap().clone();
    begin_with(app, sources, dest, Options { op, policy: policy(&s.policy), verify: s.verify, ..Default::default() }, undoable)
}

fn begin_with(app: &AppHandle, sources: Vec<PathBuf>, dest: PathBuf, o: Options, undoable: bool) -> Result<Arc<Job>, String> {
    let op = o.op;
    let job = Job::start(&sources, &dest, o)?;
    let step = undoable.then(next_step);
    track_as(app, job.clone(), name_of(&sources), dest.clone(), step);
    unfinished::follow(app, &job, sources, dest);
    if let Some(n) = step {
        let (app, job) = (app.clone(), job.clone());
        std::thread::spawn(move || {
            job.wait();
            let made = job.made();
            if !made.is_empty() {
                let u = if op == Op::Move { Undo::Move(made) } else { Undo::Create(made.into_iter().map(|m| m.1).collect()) };
                remember_as(&app, n, u);
            }
        });
    }
    Ok(job)
}

/// Recycles, or deletes for good.
fn remove(app: &AppHandle, paths: Vec<PathBuf>, permanent: bool) -> (u32, Arc<Job>) {
    let title = name_of(&paths);
    let dest = paths.first().and_then(|p| p.parent()).unwrap_or(Path::new("")).to_path_buf();
    if permanent {
        let job = Job::delete(&paths);
        return (track(app, job.clone(), title, dest), job);
    }
    let out = ops::Binned::default();
    let job = ops::recycle(paths, out.clone());
    let (a, j, n) = (app.clone(), job.clone(), next_step());
    std::thread::spawn(move || {
        j.wait();
        if !out.lock().unwrap().is_empty() {
            remember_as(&a, n, Undo::Recycle(out));
        }
    });
    (track_as(app, job.clone(), title, dest, Some(n)), job)
}

/// Adds a job to the list every window shows.
fn track(app: &AppHandle, job: Arc<Job>, title: String, dest: PathBuf) -> u32 {
    track_as(app, job, title, dest, None)
}
fn track_as(app: &AppHandle, job: Arc<Job>, title: String, dest: PathBuf, step: Option<u64>) -> u32 {
    let st = app.state::<App>();
    let mut jobs = st.jobs.lock().unwrap();
    // Keep a short history; never drop a job that is still working.
    while jobs.len() >= 20 {
        match jobs.iter().position(|e| !busy(&e.job)) {
            Some(i) => jobs.remove(i),
            None => break,
        };
    }
    let id = st.next.fetch_add(1, SeqCst) + 1;
    jobs.push(Entry { id, job, title, dest, step, since: STEPS.load(SeqCst) });
    st.wake.notify_all();
    id
}

/// A paste from Explorer. Quick jobs finish without ever showing a window.
fn paste(app: &AppHandle, clip: shell::Clip, dest: PathBuf) {
    let op = if clip.cut { Op::Move } else { Op::Copy };
    let job = match begin(app, clip.files, dest, op, true) {
        Ok(j) => j,
        Err(e) => {
            show(app, false);
            let _ = app.emit("notice", e);
            return;
        }
    };
    let cut = clip.cut.then_some(clip.seq);
    surface(app, job, cut);
}

/// Delete pressed in Explorer.
fn explorer_delete(app: &AppHandle, paths: Vec<PathBuf>, permanent: bool) {
    if permanent {
        show(app, false);
        let _ = app.emit_to("main", "confirm", paths);
    } else {
        let job = remove(app, paths, false).1;
        surface(app, job, None);
    }
}

/// Shows the small window only if a job takes a moment or needs attention.
fn surface(app: &AppHandle, job: Arc<Job>, cut: Option<u32>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let t = Instant::now();
        while job.state() == State::Running && t.elapsed() < Duration::from_millis(450) {
            std::thread::sleep(Duration::from_millis(15));
        }
        if job.state() != State::Done || job.snapshot().failed > 0 {
            show(&app, true);
        }
        if let Some(seq) = cut {
            clear_after_cut(&job, seq);
        }
        job.wait();
        if job.snapshot().failed > 0 {
            show(&app, true);
        }
    });
}

fn show(app: &AppHandle, auto: bool) {
    let st = app.state::<App>();
    if let Some(w) = app.get_webview_window("main") {
        if !w.is_visible().unwrap_or(false) {
            st.auto_shown.store(auto, SeqCst);
            let _ = app.emit("jobs", st.update());
        } else if !auto {
            st.auto_shown.store(false, SeqCst);
        }
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn quit(app: &AppHandle) {
    let st = app.state::<App>();
    let jobs: Vec<_> = st.jobs.lock().unwrap().iter().map(|e| e.job.clone()).collect();
    // Cancelling lets the engine remove a half-written file. Copies go on at the next start.
    unfinished::CLOSING.store(true, SeqCst);
    jobs.iter().filter(|j| busy(j)).for_each(|j| j.cancel());
    let t = Instant::now();
    while jobs.iter().any(|j| busy(j)) && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    catch::release();
    lock::forget();
    share::quit();
    clip::write();
    app.exit(0);
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

fn clear_after_cut(job: &Job, seq: u32) {
    job.wait();
    if job.state() == State::Done {
        shell::clear_clipboard(seq);
    }
}

/// Handles command-line arguments. False when there was nothing to do.
fn handle_args(app: &AppHandle, args: &[String]) -> bool {
    if let Some(i) = args.iter().position(|a| a == "--paste") {
        // Explorer passes drive roots as "E:\", whose closing quote gets escaped.
        let mut d = args.get(i + 1).cloned().unwrap_or_default().trim_end_matches('"').to_string();
        if d.ends_with(':') {
            d.push('\\');
        }
        match shell::clipboard() {
            Some(c) if Path::new(&d).is_dir() => paste(app, c, d.into()),
            _ => {
                show(app, false);
                let _ = app.emit("notice", "There are no files on the clipboard to paste");
            }
        }
        return true;
    }
    if let Some(i) = args.iter().position(|a| a == "--open") {
        let mut d = args.get(i + 1).cloned().unwrap_or_default().trim_end_matches('"').to_string();
        if d.ends_with(':') {
            d.push('\\');
        }
        let p = shell::long(Path::new(&d));
        d = p.to_string_lossy().into_owned();
        if let (true, Some(dir)) = (p.is_file(), p.parent()) {
            files::show_in(app, dir, vec![p.clone()]);
            return true;
        }
        // A program that shows a file opens its folder first and then says which file.
        if p.is_dir() {
            let hwnd = app.get_webview_window("files").or_else(|| app.get_webview_window("main")).and_then(|w| w.hwnd().ok()).map_or(0, |h| h.0 as isize);
            let a = app.clone();
            select::listen(&p, hwnd, move |f| files::point_at(&a, vec![f]));
        }
        files::open_window(app, Some(d));
        return true;
    }
    if let Some(i) = args.iter().position(|a| a == "--send") {
        app.state::<App>().sent.lock().unwrap().extend(args[i + 1..].iter().cloned());
        show(app, false);
        let _ = app.emit("sent", ());
        return true;
    }
    if args.iter().any(|a| a == "--quit") {
        // An installer is waiting. Files being copied are finished first.
        let app = app.clone();
        std::thread::spawn(move || {
            while app.state::<App>().jobs.lock().unwrap().iter().any(|e| busy(&e.job)) {
                std::thread::sleep(Duration::from_millis(150));
            }
            quit(&app);
        });
        return true;
    }
    args.iter().any(|a| a == "--hidden")
}

#[tauri::command]
fn take_sent(app: AppHandle) -> Vec<String> {
    std::mem::take(&mut *app.state::<App>().sent.lock().unwrap())
}

/// Files on the clipboard, whether they were cut, and the clipboard's serial number.
/// Changes each time anything is copied, in any program.
#[tauri::command]
fn clip_seq() -> u32 {
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}
#[tauri::command(async)]
fn clip_plain() -> Option<String> {
    shell::clip_content().filter(|c| c.0 == "txt").map(|c| String::from_utf8_lossy(&c.1).trim_start_matches('\u{feff}').to_string())
}
#[tauri::command(async)]
fn clip_read() -> Option<(Vec<PathBuf>, bool, u32)> {
    shell::clipboard().map(|c| (c.files, c.cut, c.seq))
}

#[tauri::command(async)]
fn clip_write(files: Vec<PathBuf>, cut: bool) -> Result<(), String> {
    shell::set_clipboard(&files, cut).then_some(()).ok_or_else(|| "Another program is using the clipboard".into())
}

#[tauri::command]
fn load(app: AppHandle) -> (Update, Settings) {
    let st = app.state::<App>();
    let s = st.settings.lock().unwrap().clone();
    (st.update(), s)
}

/// Bytes needed and bytes free, when a drive has too little room for these.
fn no_room(app: &AppHandle, sources: &[PathBuf], dest: &Path, moving: bool) -> Option<(u64, u64)> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    let at = dest.ancestors().find(|p| p.is_dir())?;
    unsafe { GetDiskFreeSpaceExW(windows::core::PCWSTR(ops::z(at).as_ptr()), Some(&mut free), None, None) }.ok()?;
    let ix = app.state::<App>().index.clone();
    let end = Instant::now() + Duration::from_millis(700);
    let mut need = 0;
    for s in sources {
        // Moving on one drive takes no room.
        if moving && files::same_drive(s.clone(), dest.to_path_buf()) {
            continue;
        }
        let Ok(m) = s.symlink_metadata() else { continue };
        if !m.is_dir() {
            need += m.len();
        } else if let Some((n, _)) = ix.folder_size(&s.to_string_lossy()) {
            need += n;
        } else {
            let mut open = vec![s.clone()];
            while let Some(d) = open.pop() {
                for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                    // Counting must not hold up the copying.
                    if Instant::now() > end {
                        return (need > free).then_some((need, free));
                    }
                    let Ok(m) = e.metadata() else { continue };
                    if m.is_dir() { open.push(e.path()) } else { need += m.len() }
                }
            }
        }
    }
    (need > free).then_some((need, free))
}

#[tauri::command(async)]
fn start(app: AppHandle, sources: Vec<PathBuf>, dest: PathBuf, moving: bool, seq: Option<u32>, sure: Option<bool>) -> Result<(), String> {
    if !shell::writable(&dest) && dest.is_dir() {
        // The caller offers to continue with administrator rights.
        return Err("needs-admin".into());
    }
    if sure != Some(true) {
        if let Some((need, free)) = no_room(&app, &sources, &dest, moving) {
            return Err(format!("no-room|{need}|{free}"));
        }
    }
    let job = begin(&app, sources, dest, if moving { Op::Move } else { Op::Copy }, true)?;
    if let (true, Some(seq)) = (moving, seq) {
        std::thread::spawn(move || clear_after_cut(&job, seq));
    }
    Ok(())
}

fn job_of(app: &AppHandle, id: u32) -> Option<Arc<Job>> {
    app.state::<App>().jobs.lock().unwrap().iter().find(|e| e.id == id).map(|e| e.job.clone())
}

/// Two files that want one name, with what is known of both.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Twin {
    from: String,
    to: String,
    from_size: u64,
    to_size: u64,
    from_time: i64,
    to_time: i64,
}
#[tauri::command(async)]
fn clashes(app: AppHandle, id: u32) -> Vec<Twin> {
    let l = job_of(&app, id).map(|j| j.clashes(3000)).unwrap_or_default();
    l.into_iter().map(|c| Twin { from: c.from, to: c.to, from_size: c.from_size, to_size: c.to_size, from_time: files::ms(c.from_time), to_time: files::ms(c.to_time) }).collect()
}
/// An answer for each of these files, and one for all others.
#[tauri::command(async)]
fn act_each(app: AppHandle, id: u32, each: Vec<(String, String)>, rest: String) {
    let Some(job) = job_of(&app, id) else { return };
    job.decide_each(each.into_iter().map(|(p, a)| (p, policy(&a))).collect(), policy(&rest));
    let st = app.state::<App>();
    let _ = app.emit("jobs", st.update());
    st.wake.notify_all();
}

#[tauri::command(async)]
fn act(app: AppHandle, id: u32, action: String) {
    let st = app.state::<App>();
    let Some(job) = job_of(&app, id) else { return };
    match action.as_str() {
        "pause" => job.pause(true),
        "resume" => job.pause(false),
        "cancel" => job.cancel(),
        "retry" => {
            job.retry();
        }
        p => job.decide(policy(p)),
    }
    let _ = app.emit("jobs", st.update());
    st.wake.notify_all();
}

#[tauri::command]
fn failures(app: AppHandle, id: u32) -> Vec<(String, String, bool)> {
    let st = app.state::<App>();
    let jobs = st.jobs.lock().unwrap();
    jobs.iter().find(|e| e.id == id).map(|e| e.job.failures(200)).unwrap_or_default()
}

#[tauri::command]
fn clear(app: AppHandle) {
    let st = app.state::<App>();
    st.jobs.lock().unwrap().retain(|e| busy(&e.job));
    let _ = app.emit("jobs", st.update());
}

/// Shows what a job made, in the folder it went to.
#[tauri::command(async)]
fn reveal(app: AppHandle, id: u32) -> Result<(), String> {
    let st = app.state::<App>();
    let of = st.jobs.lock().unwrap().iter().find(|e| e.id == id).map(|e| (e.dest.clone(), e.job.clone()));
    let Some((dest, job)) = of else { return Ok(()) };
    if !dest.is_dir() {
        return Err("This folder no longer exists".into());
    }
    let made = job.made().into_iter().map(|m| m.1).filter(|p| p.parent() == Some(&dest) && p.symlink_metadata().is_ok()).collect();
    files::show_in(&app, &dest, made);
    Ok(())
}

#[tauri::command(async)]
fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let st = app.state::<App>();
    let was = st.settings.lock().unwrap().clone();
    if was.is_default != settings.is_default || was.open_folders != settings.open_folders {
        shell::register(settings.is_default, settings.open_folders || (settings.clipboard && settings.win_v)).map_err(|e| e.to_string())?;
        shell::register_folders(settings.open_folders).map_err(|e| e.to_string())?;
    }
    if was.clipboard != settings.clipboard || was.win_v != settings.win_v {
        shell::register(settings.is_default, settings.open_folders || (settings.clipboard && settings.win_v)).map_err(|e| e.to_string())?;
    }
    shell::set_hook(settings.is_default, settings.open_folders, settings.clipboard && settings.win_v, settings.space);
    clip::set_on(settings.clipboard);
    catch::set(&app, settings.open_folders, settings.dock);
    if was.on_taskbar() != settings.on_taskbar() {
        shell::register_taskbar(settings.on_taskbar()).map_err(|e| e.to_string())?;
    }
    if let Some(p) = settings_path(&app) {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        std::fs::write(p, serde_json::to_vec_pretty(&settings).unwrap()).map_err(|e| e.to_string())?;
    }
    *st.settings.lock().unwrap() = settings.clone();
    if was.photo_words != settings.photo_words {
        photos::set_on(settings.photo_words);
    }
    if was.history_room != settings.history_room {
        history::set_room(settings.history_room);
    }
    if was.history != settings.history || was.history_in != settings.history_in {
        history::watch(history::folders(&app));
    }
    let _ = app.emit("settings", settings);
    Ok(())
}

#[tauri::command]
fn hide(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

fn main() {
    if ssh::helper() {
        return;
    }
    tauri::Builder::default()
        // Otherwise the key hook goes deaf while a window of Glide has the keyboard.
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !handle_args(app, &args) {
                files::open_window(app, None);
            }
        }))
        .register_asynchronous_uri_scheme_protocol("live", |_, req, res| {
            let uri = req.uri().to_string();
            std::thread::spawn(move || res.respond(code::live(&uri)));
        })
        .register_asynchronous_uri_scheme_protocol("thumb", |_, req, res| {
            // Only Glide's own pages may read the pixels, not a page being previewed.
            let home = if cfg!(debug_assertions) { "http://localhost:1427" } else { "http://tauri.localhost" };
            let mut q = std::collections::HashMap::new();
            for (k, v) in tauri::Url::parse(&req.uri().to_string()).iter().flat_map(|u| u.query_pairs().into_owned().collect::<Vec<_>>()) {
                q.insert(k, v);
            }
            let size = q.get("s").and_then(|s| s.parse().ok()).unwrap_or(32).clamp(16, 3840);
            let path = q.remove("p").unwrap_or_default();
            thumbs::request(path, size, q.contains_key("i"), Box::new(move |png| {
                // The address carries the file's date, so it can be kept for long.
                let b = tauri::http::Response::builder().header("Cache-Control", "max-age=604800, immutable").header("Access-Control-Allow-Origin", home);
                let r = match png {
                    Some(p) => b.header("Content-Type", if p.starts_with(&[0xFF, 0xD8]) { "image/jpeg" } else { "image/png" }).body(p),
                    None => b.status(404).body(vec![]),
                };
                res.respond(r.unwrap());
            }));
        })
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![grow::growth, clip_seq, clip_plain, ssh::ssh_answer, ssh::ssh_hosts, ssh::ssh_list, ssh::ssh_make, ssh::ssh_rename, ssh::ssh_clash, ssh::ssh_get, ssh::ssh_take, ssh::ssh_edited, ssh::ssh_save, ssh::ssh_put, ssh::ssh_delete, git::git_state, git::stat, git::git_diff, git::build_folders, term::term_shells, term::term_open, term::term_write, term::term_size, term::term_close, photos::similar, photos::photo_words, photos::photo_state, history::versions, history::version_look, history::version_back, history::lost, history::history_state, unfinished::unfinished, unfinished::unfinished_end, load, start, act, clashes, act_each, details::columns, details::folder_face, details::libraries, device::devices, device::device_list, device::device_copy, device::device_delete, device::device_take, device::share_windows, failures, clear, reveal, save_settings, hide, take_sent, clip::clips, clip::clip_text, clip::clip_picture, clip::clip_pin, clip::clip_edit, clip::clip_forget, clip::clip_pause, clip::clip_show, catch::bar_go, ai::ai_state, ai::ai_refresh, ai::ai_connect, ai::ai_forget, ai::ai_choose, ai::ai_send, ai::ai_answer, ai::ai_stop, ai::ai_end, history::version_drop, history::version_text, history::history_clear, history::history_files, ai::ai_undo, ai::ai_keep, ai::ai_chats, ai::ai_open, ai::ai_drop, clip::clip_use, clip::clip_target, tray::tray_pick, clip_read, clip_write,
            files::files_ready, files::window_new, files::view_open, files::view_take, files::take_open, files::take_reveal, share::share_start, share::share_open, share::share_state, share::share_stop, files::show_copier, files::list, files::places, files::search, files::search_end, files::folder_sizes, files::peek,
            files::watch, files::create, files::rename, files::delete, files::undo, files::bin_list, files::bin_restore, files::bin_empty,
            files::bin_delete, files::open_path, files::terminal, files::properties, files::menu_open, files::menu_sub, files::menu_run, files::menu_close, files::make_shortcut, files::elevated,
            files::is_film, files::made, files::clip_save, files::what_is, drives::eject, drives::drive_unlock, drives::drive_rename, files::drag_out, files::modifiers, files::drag_says, files::same_drive, files::archive,
            tools::sheet, tools::archive_list, tools::warm, tools::largest, tools::recent, tools::duplicates, tools::checksums, tools::lockers,
            tools::convert, tools::into_folder, tools::network, tools::map_drive,
            find::grep, code::text_open, code::text_save, code::live_put, code::live_drop, edit::hold, edit::file_time, edit::save_file, lock::key_of, lock::key_keep, pack::pack_unlocked, pack::pack_locked, lock::unlock, lock::readable, lock::without_password, lock::is_locked, lock::pdf_protect, lock::zip_locked, pack::pack_list, pack::pack_take, pack::pack_extract, sync::compare, sync::sync_run,
            media::read_text, media::video_make, media::pdf_pages, media::pdf_merge, media::pdf_split, media::pdf_arrange, media::read_picture, media::picture_words, erase::photo_erase, erase::photo_heal, erase::photo_spot, erase::photo_open, page::page_done, page::page_parts, page::page_show, page::page_same, page::page_marks, page::page_cut, page::page_picture, page::page_words, page::page_stamp, page::page_pictures,
            tidy::empty_folders, tidy::temp_files, tidy::disk_map, tidy::tags, tidy::tag, tidy::tagged, tidy::present,
            tidy::rules_get, tidy::rules_try, tidy::rules_set, tidy::rules_run])
        .on_window_event(|w, e| {
            if matches!(e, WindowEvent::Destroyed) {
                term::leave(w.label());
                files::unwatch_window(w.app_handle(), w.label());
            }
            if w.label().starts_with("files") && matches!(e, WindowEvent::Moved(_) | WindowEvent::Resized(_)) {
                files::moved(w);
            }
            if matches!(e, WindowEvent::Focused(false)) && w.label() == "tray" {
                let _ = w.hide();
            }
            if let WindowEvent::CloseRequested { api, .. } = e {
                let app = w.app_handle();
                let st = app.state::<App>();
                if w.label() == "viewer" && edit::HELD.load(SeqCst) {
                    api.prevent_close();
                    let _ = app.emit_to("viewer", "leave", ());
                    return;
                }
                if matches!(w.label(), "clips" | "tray") {
                    api.prevent_close();
                    let _ = w.hide();
                    return;
                }
                let resident = st.settings.lock().unwrap().resident();
                let stay = resident || st.jobs.lock().unwrap().iter().any(|e| busy(&e.job));
                let others = app.webview_windows().values().any(|o| o.label() != w.label() && o.is_visible().unwrap_or(false));
                if !others {
                    lock::forget();
                    // Nothing stays open to the network without a window that says so.
                    let a = app.clone();
                    std::thread::spawn(move || share::share_stop(a));
                }
                if stay || others {
                    // The fixed windows are kept, so they reopen instantly.
                    if matches!(w.label(), "main" | "files" | "viewer") {
                        api.prevent_close();
                        if w.label() == "viewer" {
                            // Focus goes back first: a hidden window can't hand it over.
                            let from = st.viewing.lock().unwrap().as_ref().and_then(|v| v["from"].as_str().map(String::from));
                            if let Some(f) = from.and_then(|l| app.get_webview_window(&l)).filter(|f| f.is_visible().unwrap_or(false)) {
                                let _ = f.set_focus();
                            }
                        }
                        let _ = w.hide();
                        let _ = app.emit_to(w.label(), "closed", ());
                    }
                } else {
                    app.exit(0);
                }
            }
        })
        .setup(|app| {
            let h = app.handle().clone();
            let st = app.state::<App>();
            let saved = settings_path(&h).and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice::<Settings>(&b).ok());
            let settings = saved.unwrap_or_default();
            *st.settings.lock().unwrap() = settings.clone();

            if let Ok(d) = app.path().app_local_data_dir() {
                st.index.keep_in(d.join("index"));
                thumbs::init(d.join("thumbs"));
                ai::start(d.join("ai"));
                photos::start(&h, d.join("photo words.json"), settings.photo_words);
                grow::start(&h, d.join("sizes"));
                history::set_room(settings.history_room);
                history::start(&h, d.join("history"), history::folders(&h));
            }
            if let Ok(d) = app.path().home_dir() {
                menu::warm(d);
            }
            let a = h.clone();
            shell::serve(move |ask| match ask {
                shell::Ask::Paste(clip, dest) => paste(&a, clip, dest),
                shell::Ask::Delete(paths, permanent) => explorer_delete(&a, paths, permanent),
                shell::Ask::Window => files::open_window(&a, None),
                shell::Ask::Look(paths) => files::look(&a, paths),
                shell::Ask::Clips => clip::show(&a),
            });
            if settings.on_taskbar() {
                let _ = shell::register_taskbar(true);
            }
            if let Ok(d) = app.path().app_local_data_dir() {
                clip::start(&h, d.join("clips"), settings.clipboard);
            }
            let keys = settings.clipboard && settings.win_v;
            if settings.is_default || settings.open_folders || keys {
                // Also refreshes the registered path if the app has moved.
                let _ = shell::register(settings.is_default, settings.open_folders || keys);
                let _ = settings.open_folders.then(|| shell::register_folders(true));
            }
            shell::set_hook(settings.is_default, settings.open_folders, keys, settings.space);
            drives::start(&h);
            files::warm(&h);
            // GLIDE_CATCH lets a test copy do it without taking over the folders of Windows.
            catch::set(&h, settings.open_folders || std::env::var_os("GLIDE_CATCH").is_some(), settings.dock);
            unfinished::look(&h);
            tidy::watch(&h);
            std::thread::spawn(|| {
                pack::tidy();
                device::tidy();
            });
            let ix = st.index.clone();
            std::thread::spawn(move || ix.sync_drives());

            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Glide")
                .on_tray_icon_event(|t, e| match e {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => files::open_window(t.app_handle(), None),
                    TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Up, .. } => tray::show(t.app_handle()),
                    _ => {}
                })
                .build(app)?;

            // Sends progress while something is running and sleeps otherwise.
            let a = h.clone();
            std::thread::spawn(move || {
                let st = a.state::<App>();
                loop {
                    {
                        let mut jobs = st.jobs.lock().unwrap();
                        while !jobs.iter().any(|e| busy(&e.job)) {
                            jobs = st.wake.wait(jobs).unwrap();
                        }
                    }
                    while st.jobs.lock().unwrap().iter().any(|e| busy(&e.job)) {
                        let _ = a.emit("jobs", st.update());
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    let _ = a.emit("jobs", st.update());
                }
            });

            let args: Vec<String> = std::env::args().collect();
            if !handle_args(&h, &args) {
                files::open_window(&h, None);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Glide could not start");
}
