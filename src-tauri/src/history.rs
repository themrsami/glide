//! Earlier versions of files. Chosen folders are watched, and a file is copied
//! aside each time it has changed, whichever program wrote it. The same
//! contents are stored once, and old versions are thinned out.
use crate::{edit, files::err, files::ms, ops, photos, remember, App, Undo};
use notify::event::{EventKind, ModifyKind, RenameMode};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;

const LARGEST: u64 = 25 << 20;
const ROOM: u64 = 2 << 30;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// Kinds that are large, or that nobody goes back to an hour later.
const LEFT_OUT: &str = "jpg jpeg jfif png webp gif bmp tif tiff heic avif cr2 nef arw dng mp4 mkv avi mov wmv webm m4v mp3 wav flac m4a aac ogg zip rar 7z tar gz xz iso img vhd vhdx exe msi dll sys pdb obj lib rlib rmeta o class pyc tmp temp part crdownload download lnk ldb lock log bak";

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Version {
    /// When it was set aside.
    at: i64,
    /// The date of the file itself.
    time: i64,
    size: u64,
    sum: String,
}
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
struct Past {
    path: PathBuf,
    /// Oldest first. The last one is what the file holds now.
    list: Vec<Version>,
}
/// By lower-case path.
type Book = HashMap<String, Past>;

static BOOK: OnceLock<Mutex<Book>> = OnceLock::new();
static ROOT: OnceLock<PathBuf> = OnceLock::new();
static WATCH: Mutex<Option<notify::RecommendedWatcher>> = Mutex::new(None);
/// Held while contents are written or cleared away, so nothing new is taken for a leftover.
static STORE: Mutex<()> = Mutex::new(());
/// Raised when the watched folders change, which ends older threads.
static ROUND: AtomicU64 = AtomicU64::new(0);

fn book() -> std::sync::MutexGuard<'static, Book> {
    BOOK.get_or_init(Default::default).lock().unwrap()
}
fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}
fn now() -> i64 {
    ms(glide_engine::now())
}
fn blob(root: &Path, sum: &str) -> PathBuf {
    root.join(&sum[..2]).join(sum)
}

fn wanted(p: &Path, root: &Path) -> bool {
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let ext = name.rsplit_once('.').map_or("", |x| x.1);
    if name.starts_with("~$") || name.starts_with('.') || name.starts_with("~wrl") || LEFT_OUT.split(' ').any(|x| x == ext) {
        return false;
    }
    let below = p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
    !below.split('\\').any(|d| matches!(d.to_ascii_lowercase().as_str(), "node_modules" | "target" | "appdata" | "$recycle.bin" | ".git" | ".next" | ".venv" | "pods" | "library")) && !crate::find::made_by_programs(&below)
}

/// Sets a file's contents aside, unless the newest version is the same. True when something was added.
fn take(root: &Path, p: &Path) -> bool {
    let Ok(m) = p.metadata() else { return false };
    if !m.is_file() || m.len() == 0 || m.len() > LARGEST || photos::away(p) {
        return false;
    }
    let time = ms(m.last_write_time() as i64);
    if book().get(&key(p)).and_then(|b| b.list.last()).is_some_and(|v| v.time == time && v.size == m.len()) {
        return false;
    }
    let Ok(data) = std::fs::read(p) else { return false };
    let _one = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let sum = blake3::hash(&data).to_hex()[..40].to_string();
    let to = blob(root, &sum);
    if !to.exists() {
        let _ = std::fs::create_dir_all(to.parent().unwrap());
        let tmp = to.with_extension("tmp");
        if std::fs::write(&tmp, &data).and_then(|_| std::fs::rename(&tmp, &to)).is_err() {
            return false;
        }
    }
    let mut b = book();
    let e = b.entry(key(p)).or_insert_with(|| Past { path: p.to_path_buf(), list: vec![] });
    if let Some(l) = e.list.last_mut().filter(|l| l.sum == sum) {
        // Saved again without a change.
        l.time = time;
        return true;
    }
    e.path = p.to_path_buf();
    e.list.push(Version { at: now(), time, size: data.len() as u64, sum });
    true
}

/// Everything from the last day, then one an hour for a week, one a day for two
/// months and one a week after that. The newest always stays.
fn thin(list: &mut Vec<Version>, now: i64) {
    let Some(last) = list.pop() else { return };
    let mut seen = HashSet::new();
    // A version was the current one until the next was made, so the last of each stretch counts.
    let mut keep: Vec<Version> = Vec::new();
    for v in list.drain(..).rev() {
        let age = now - v.at;
        let step = if age < DAY { 1 } else if age < 7 * DAY { HOUR } else if age < 60 * DAY { DAY } else { 7 * DAY };
        if step == 1 || seen.insert((step, v.at / step)) {
            keep.push(v);
        }
    }
    keep.reverse();
    keep.push(last);
    *list = keep;
}

/// Thins out, makes room, and removes contents nothing refers to.
fn tidy(root: &Path, room: u64) {
    let _one = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let now = now();
    let mut b = book();
    b.values_mut().for_each(|p| thin(&mut p.list, now));
    // Files that are gone for half a year, on a drive that is there.
    b.retain(|_, p| !p.list.is_empty() && (now - p.list.last().unwrap().at < 180 * DAY || p.path.exists() || !p.path.ancestors().last().is_some_and(Path::exists)));
    let mut sizes: HashMap<String, (u64, u32)> = HashMap::new();
    for v in b.values().flat_map(|p| &p.list) {
        sizes.entry(v.sum.clone()).or_insert((v.size, 0)).1 += 1;
    }
    let mut total: u64 = sizes.values().map(|s| s.0).sum();
    if total > room {
        let mut old: Vec<(bool, i64, String, String)> = b.iter().flat_map(|(k, p)| p.list.iter().enumerate().map(move |(i, v)| (i + 1 == p.list.len(), v.at, k.clone(), v.sum.clone()))).collect();
        old.sort();
        for (_, at, k, sum) in old {
            if total <= room * 9 / 10 {
                break;
            }
            let p = b.get_mut(&k).unwrap();
            p.list.retain(|v| !(v.at == at && v.sum == sum));
            let s = sizes.get_mut(&sum).unwrap();
            s.1 -= 1;
            if s.1 == 0 {
                total -= s.0;
            }
        }
        b.retain(|_, p| !p.list.is_empty());
    }
    let used: HashSet<String> = b.values().flat_map(|p| p.list.iter().map(|v| v.sum.clone())).collect();
    for d in std::fs::read_dir(root).into_iter().flatten().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if !used.contains(&*f.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

fn keep(root: &Path) {
    let v: Vec<Past> = book().values().cloned().collect();
    let (f, tmp) = (root.join("book.json"), root.join("book.tmp"));
    if std::fs::write(&tmp, serde_json::to_vec(&v).unwrap()).is_ok() {
        let _ = std::fs::rename(tmp, f);
    }
}

/// A file got another name: its past goes along.
fn renamed(from: &Path, to: &Path) {
    let mut b = book();
    let below = format!("{}\\", key(from));
    let moved: Vec<String> = b.keys().filter(|k| **k == key(from) || k.starts_with(&below)).cloned().collect();
    for k in moved {
        let old = b[&k].clone();
        let rest = old.path.to_string_lossy().get(from.to_string_lossy().len()..).unwrap_or_default().to_string();
        let path = PathBuf::from(format!("{}{rest}", to.display()));
        // Some programs save by swapping files, and the old name is back by now.
        if old.path.exists() || b.contains_key(&key(&path)) {
            continue;
        }
        b.remove(&k);
        b.insert(key(&path), Past { path, list: old.list });
    }
}

/// Where versions are kept by default.
pub fn usual(app: &AppHandle) -> Vec<PathBuf> {
    [app.path().document_dir(), app.path().desktop_dir()].into_iter().flatten().collect()
}

pub fn start(app: &AppHandle, root: PathBuf, folders: Vec<PathBuf>) {
    let _ = ROOT.set(root.clone());
    if let Some(v) = std::fs::read(root.join("book.json")).ok().and_then(|b| serde_json::from_slice::<Vec<Past>>(&b).ok()) {
        book().extend(v.into_iter().map(|p| (key(&p.path), p)));
    }
    let _ = app;
    watch(folders);
}

pub fn watch(folders: Vec<PathBuf>) {
    use notify::Watcher;
    let Some(root) = ROOT.get().cloned() else { return };
    let me = ROUND.fetch_add(1, SeqCst) + 1;
    let mut slot = WATCH.lock().unwrap();
    *slot = None;
    if folders.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(&root);
    let (tx, rx) = mpsc::channel::<notify::Event>();
    let Ok(mut w) = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        if let Ok(e) = r {
            let _ = tx.send(e);
        }
    }) else { return };
    for f in &folders {
        let _ = w.watch(f, notify::RecursiveMode::Recursive);
    }
    *slot = Some(w);
    drop(slot);
    let quick = std::env::var_os("GLIDE_LOOPBACK").is_some();
    let (f, r) = (folders.clone(), root.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(if quick { 1 } else { 45 }));
        // What the files hold now, so even the first change can be taken back.
        slow_down();
        if first(&r, &f, || ROUND.load(SeqCst) != me) {
            tidy(&r, room());
            keep(&r);
        }
    });
    std::thread::spawn(move || follow(&root, &folders, rx));
}

fn slow_down() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

fn first(root: &Path, folders: &[PathBuf], stop: impl Fn() -> bool) -> bool {
    let mut total: u64 = { let mut seen = HashSet::new(); book().values().flat_map(|p| &p.list).filter(|v| seen.insert(v.sum.clone())).map(|v| v.size).sum() };
    for f in folders {
        let mut dirs = vec![f.clone()];
        while let Some(d) = dirs.pop() {
            if stop() {
                return false;
            }
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let Ok(m) = e.metadata() else { continue };
                // "x" stands in for a file, so folders are judged by their own name.
                if m.is_dir() && !m.file_type().is_symlink() && wanted(&e.path().join("x"), f) {
                    dirs.push(e.path());
                } else if m.is_file() && wanted(&e.path(), f) && total < room() / 2 && take(root, &e.path()) {
                    total += m.len();
                }
            }
        }
    }
    true
}

fn follow(root: &Path, folders: &[PathBuf], rx: mpsc::Receiver<notify::Event>) {
    slow_down();
    let top = |p: &Path| folders.iter().find(|f| p.starts_with(f)).cloned();
    let mut waiting: HashMap<PathBuf, (u64, i64, Instant)> = HashMap::new();
    let mut names: Vec<(PathBuf, PathBuf, Instant)> = Vec::new();
    let mut half: Option<PathBuf> = None;
    let mut missed: Option<Instant> = None;
    let (mut new, mut kept, mut tidied) = (0, Instant::now(), Instant::now());
    loop {
        let quiet = waiting.is_empty() && names.is_empty() && missed.is_none();
        match rx.recv_timeout(if quiet { Duration::from_secs(60) } else { Duration::from_millis(400) }) {
            Ok(e) => {
                if e.need_rescan() {
                    // More happened at once than Windows could tell, as when a program is built.
                    missed = Some(Instant::now());
                }
                match (&e.kind, &e.paths[..]) {
                    (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [a, b]) => names.push((a.clone(), b.clone(), Instant::now())),
                    (EventKind::Modify(ModifyKind::Name(RenameMode::From)), [a]) => half = Some(a.clone()),
                    (EventKind::Modify(ModifyKind::Name(RenameMode::To)), [b]) => {
                        if let Some(a) = half.take() {
                            names.push((a, b.clone(), Instant::now()));
                        }
                    }
                    _ => {}
                }
                if !matches!(e.kind, EventKind::Remove(_) | EventKind::Access(_)) {
                    for p in e.paths {
                        if top(&p).is_some_and(|t| wanted(&p, &t)) {
                            waiting.entry(p).or_insert((u64::MAX, 0, Instant::now()));
                        }
                    }
                }
                // A burst of changes is taken in before anything is read.
                if waiting.len() < 5000 {
                    continue;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if new > 0 {
                    keep(root);
                }
                return;
            }
            Err(_) => {}
        }
        if missed.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) {
            missed = None;
            first(root, folders, || false);
            new += 1;
        }
        names.retain(|(a, b, t)| {
            let due = t.elapsed() > Duration::from_secs(1);
            if due {
                renamed(a, b);
                new += 1;
            }
            !due
        });
        let mut ready = Vec::new();
        waiting.retain(|p, (size, time, since)| {
            let Ok(m) = p.metadata() else { return false };
            let is = (m.len(), m.last_write_time() as i64);
            if is != (*size, *time) {
                (*size, *time, *since) = (is.0, is.1, Instant::now());
                return true;
            }
            if since.elapsed() < Duration::from_millis(1500) {
                return true;
            }
            ready.push(p.clone());
            false
        });
        new += ready.iter().filter(|p| take(root, p)).count();
        if new > 0 && kept.elapsed() > Duration::from_secs(5) {
            keep(root);
            (new, kept) = (0, Instant::now());
        }
        if tidied.elapsed() > Duration::from_secs(3 * 3600) {
            tidy(root, room());
            keep(root);
            tidied = Instant::now();
        }
    }
}

/* For the interface */

#[derive(Serialize)]
pub struct Shown {
    id: String,
    time: i64,
    size: u64,
    /// now, kept or bin.
    kind: &'static str,
}

/// Versions of one file, newest first, with those in the Recycle Bin.
#[tauri::command(async)]
pub fn versions(path: PathBuf) -> Vec<Shown> {
    if let Some(r) = ROOT.get() {
        // What is on the drive at this moment counts, even if it was saved a second ago.
        if book().contains_key(&key(&path)) {
            take(r, &path);
        }
    }
    let here = path.metadata().ok().map(|m| (ms(m.last_write_time() as i64), m.len()));
    let mut v: Vec<Shown> = book().get(&key(&path)).map(|p| p.list.clone()).unwrap_or_default().into_iter().map(|v| Shown { kind: if here == Some((v.time, v.size)) { "now" } else { "kept" }, id: v.sum, time: v.time, size: v.size }).collect();
    for b in ops::bin_list().into_iter().filter(|b| !b.dir && key(&b.original) == key(&path)) {
        let Ok(m) = b.bin.metadata() else { continue };
        let time = ms(m.last_write_time() as i64);
        if !v.iter().any(|x| x.time == time && x.size == b.size) {
            v.push(Shown { id: b.bin.to_string_lossy().into_owned(), time, size: b.size, kind: "bin" });
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(x.time));
    v
}

fn contents(path: &Path, id: &str) -> Res<Vec<u8>> {
    let gone = || "This version is no longer there".to_string();
    if id.contains('\\') {
        // Only a file that really came from here.
        let ok = ops::bin_list().into_iter().any(|b| b.bin == Path::new(id) && key(&b.original) == key(path));
        return if ok { std::fs::read(id).map_err(err) } else { Err(gone()) };
    }
    let known = book().get(&key(path)).is_some_and(|p| p.list.iter().any(|v| v.sum == id));
    let root = ROOT.get().filter(|_| known).ok_or_else(gone)?;
    std::fs::read(blob(root, id)).map_err(|_| gone())
}

/// A copy to look at, under the file's own name.
#[tauri::command(async)]
pub fn version_look(path: PathBuf, id: String) -> Res<PathBuf> {
    let data = contents(&path, &id)?;
    let d = std::env::temp_dir().join("Glide versions").join(&blake3::hash(id.as_bytes()).to_hex()[..12]);
    std::fs::create_dir_all(&d).map_err(err)?;
    let to = d.join(path.file_name().unwrap_or_default());
    std::fs::write(&to, data).map_err(err)?;
    Ok(to)
}

/// Puts a version back, or beside the file as a copy. Both can be undone.
#[tauri::command(async)]
pub fn version_back(app: AppHandle, path: PathBuf, id: String, beside: Option<String>) -> Res<String> {
    let data = contents(&path, &id)?;
    let dir = path.parent().ok_or("This file has no folder")?;
    let to = match beside {
        Some(day) => {
            let ext = path.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
            crate::tools::free(dir, &format!("{} {day}", path.file_stem().unwrap_or_default().to_string_lossy()), &ext)
        }
        None => path,
    };
    if to.exists() {
        edit::swap(&app, &to, &data)?;
    } else {
        std::fs::create_dir_all(to.parent().unwrap()).map_err(err)?;
        std::fs::write(&to, data).map_err(err)?;
        remember(&app, Undo::Create(vec![to.clone()]));
    }
    Ok(to.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/// Files below a folder that are gone, and can come back. Newest first.
#[tauri::command(async)]
pub fn lost(scope: PathBuf) -> Vec<(PathBuf, String, i64, u64)> {
    let below = format!("{}\\", key(&scope).trim_end_matches('\\'));
    let b: Vec<Past> = book().iter().filter(|(k, _)| k.starts_with(&below)).map(|x| x.1.clone()).collect();
    let mut v: Vec<_> = b.into_iter().filter(|p| !p.path.exists()).filter_map(|p| p.list.last().map(|l| (p.path.clone(), l.sum.clone(), l.time, l.size))).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.2));
    v.truncate(500);
    v
}

/// Forgets versions of one file: these, or all but what it holds now. A file that is gone loses all of them.
fn forget(b: &mut Book, path: &Path, ids: Option<&[String]>) {
    let k = key(path);
    let Some(p) = b.get_mut(&k) else { return };
    let last = p.list.len().saturating_sub(1);
    let here = p.path.exists();
    let mut n = 0;
    p.list.retain(|v| {
        let current = here && n == last;
        n += 1;
        current || ids.is_some_and(|l| !l.contains(&v.sum))
    });
    if p.list.is_empty() {
        b.remove(&k);
    }
}
#[tauri::command(async)]
pub fn version_drop(path: PathBuf, ids: Option<Vec<String>>) {
    let Some(root) = ROOT.get() else { return };
    forget(&mut book(), &path, ids.as_deref());
    tidy(root, room());
    keep(root);
}
/// Cleans everything old away. When nothing is watched any more, everything goes.
#[tauri::command(async)]
pub fn history_clear(app: AppHandle) {
    let Some(root) = ROOT.get() else { return };
    if folders(&app).is_empty() {
        book().clear();
    } else {
        let mut b = book();
        for p in b.values().map(|p| p.path.clone()).collect::<Vec<_>>() {
            forget(&mut b, &p, None);
        }
    }
    tidy(root, room());
    keep(root);
}
#[derive(Serialize)]
pub struct Held {
    path: PathBuf,
    /// Older versions, without what the file holds now.
    count: usize,
    size: u64,
    time: i64,
    gone: bool,
}
/// Files with older versions, those that take the most room first.
#[tauri::command(async)]
pub fn history_files() -> Vec<Held> {
    let b: Vec<Past> = book().values().cloned().collect();
    let mut l: Vec<Held> = b.into_iter().filter_map(|p| {
        let gone = !p.path.exists();
        let old = &p.list[..p.list.len().saturating_sub(!gone as usize)];
        let mut seen: HashSet<&str> = if gone { HashSet::new() } else { p.list.last().map(|v| v.sum.as_str()).into_iter().collect() };
        let size = old.iter().filter(|v| seen.insert(&v.sum)).map(|v| v.size).sum();
        old.last().map(|v| Held { path: p.path.clone(), count: old.len(), size, time: v.time, gone })
    }).collect();
    l.sort_by_key(|h| std::cmp::Reverse(h.size));
    l.truncate(1000);
    l
}
/// The words of a version, to compare it with the file. None when it is not text.
#[tauri::command(async)]
pub fn version_text(path: PathBuf, id: String) -> Res<Option<String>> {
    let data = if id.is_empty() { std::fs::read(&path).map_err(err)? } else { contents(&path, &id)? };
    if data.len() > 1 << 20 || data.contains(&0) {
        return Ok(None);
    }
    Ok(String::from_utf8(data).ok().map(|t| t.trim_start_matches('\u{feff}').replace("\r\n", "\n")))
}

/// The room versions may take, as chosen in the settings.
static SPACE: AtomicU64 = AtomicU64::new(ROOM);
fn room() -> u64 {
    SPACE.load(SeqCst)
}
pub fn set_room(mb: u64) {
    let new = mb.clamp(100, 100_000) << 20;
    let was = SPACE.swap(new, SeqCst);
    // Less room counts at once, not in three hours.
    if let Some(root) = ROOT.get().filter(|_| new < was) {
        std::thread::spawn(move || {
            tidy(root, new);
            keep(root);
        });
    }
}

/// Watched folders, files known, and room taken.
#[tauri::command(async)]
pub fn history_state(app: AppHandle) -> (Vec<PathBuf>, usize, u64) {
    let f = folders(&app);
    let b = book();
    let mut seen = HashSet::new();
    (f, b.len(), b.values().flat_map(|p| &p.list).filter(|v| seen.insert(&v.sum)).map(|v| v.size).sum())
}

pub fn folders(app: &AppHandle) -> Vec<PathBuf> {
    let s = app.state::<App>().settings.lock().unwrap().clone();
    if s.history { s.history_in.unwrap_or_else(|| usual(app)) } else { vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_thins_and_moves() {
        let d = std::env::temp_dir().join(format!("glide-history-{}", std::process::id()));
        let (root, docs) = (d.join("store"), d.join("docs"));
        std::fs::create_dir_all(&docs).unwrap();
        let p = docs.join("a.txt");
        let put = |s: &str| {
            std::fs::write(&p, s).unwrap();
            std::thread::sleep(Duration::from_millis(15));
            take(&root, &p)
        };
        assert!(put("one") && put("two") && !take(&root, &p));
        assert!(put("two") && put("one"));
        let l = book()[&key(&p)].list.clone();
        assert_eq!(l.iter().map(|v| v.size).collect::<Vec<_>>(), [3, 3, 3]);
        assert_eq!(l[0].sum, l[2].sum, "stored once");
        assert_eq!(contents(&p, &l[1].sum).unwrap_or(std::fs::read(blob(&root, &l[1].sum)).unwrap()), b"two");

        let q = docs.join("b.txt");
        std::fs::rename(&p, &q).unwrap();
        renamed(&p, &q);
        assert!(book().contains_key(&key(&q)) && !book().contains_key(&key(&p)));
        // Saving by swapping: the old name is back, so nothing moves.
        renamed(&q, &docs.join("c.tmp"));
        assert!(book().contains_key(&key(&q)));

        // Cleaning up keeps what the file holds now, and forgets a file that is gone.
        let mut copy = book().clone();
        forget(&mut copy, &q, None);
        assert_eq!(copy[&key(&q)].list.len(), 1);
        let mut copy = book().clone();
        forget(&mut copy, &q, Some(&[l[1].sum.clone()]));
        assert_eq!(copy[&key(&q)].list.iter().map(|v| v.sum.as_str()).collect::<Vec<_>>(), [&l[0].sum, &l[2].sum]);
        let mut copy = book().clone();
        copy.get_mut(&key(&q)).unwrap().path = docs.join("gone.txt");
        forget(&mut copy, &q, None);
        assert!(copy.is_empty());

        // No room at all: only what is left counts, and no contents stay behind.
        tidy(&root, 4);
        assert_eq!(book()[&key(&q)].list.len(), 1);
        assert!(!blob(&root, &l[1].sum).exists() && blob(&root, &l[0].sum).exists());

        let v = |h: i64| Version { at: 1000 * DAY - h * HOUR, time: 0, size: 1, sum: format!("{h}") };
        let mut many: Vec<Version> = (0..24 * 90).rev().map(v).collect();
        many.extend([v(0)]);
        thin(&mut many, 1000 * DAY);
        assert!((24 + 144 + 53..24 + 146 + 62).contains(&many.len()), "{}", many.len());
        assert!(many.is_sorted_by_key(|v| v.at));

        let w = |s: &str| wanted(&docs.join(s), &docs);
        assert!(w("report.docx") && w("app\\src\\main.rs") && !w("app\\node_modules\\x\\index.js") && !w("~$report.docx") && !w("film.mp4") && !w("app\\.git\\HEAD"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
