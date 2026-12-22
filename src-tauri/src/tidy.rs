//! Cleaning up, the disk map, colour tags and sorting rules.
use crate::{files::ms, ops, remember, tools, track, App, Undo};
use glide_engine::index::{kind, Part};
use glide_engine::{Job, Op, Options, Policy};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

type Res<T> = Result<T, String>;

/* Empty folders and temporary files */

/// Really nothing in it. Folders that can't be read count as used.
fn hollow(p: &Path) -> bool {
    std::fs::read_dir(p).is_ok_and(|mut l| l.all(|e| e.is_ok_and(|e| e.file_type().is_ok_and(|t| t.is_dir()) && hollow(&e.path()))))
}

#[tauri::command(async)]
pub fn empty_folders(app: AppHandle, scope: String) -> Res<tools::Rows> {
    let v = app.state::<App>().index.empty_dirs(&scope).ok_or("This drive isn't indexed, so it can't be searched for empty folders")?;
    Ok(tools::rows_of(v.into_iter().map(PathBuf::from).filter(|p| hollow(p)).take(5000).collect()))
}

/// Newest change and total size of everything below.
fn weigh(p: &Path, size: &mut u64, newest: &mut SystemTime) {
    let Ok(m) = p.symlink_metadata() else { return };
    *newest = (*newest).max(m.modified().unwrap_or(SystemTime::now()));
    if m.is_dir() && !m.file_type().is_symlink() {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            weigh(&e.path(), size, newest);
        }
    } else {
        *size += m.file_size();
    }
}
fn busy(p: &Path) -> bool {
    p.is_file() && std::fs::OpenOptions::new().read(true).share_mode(0).open(p).is_err()
}

/// Temporary files and crash reports nobody has touched for two days.
#[tauri::command(async)]
pub fn temp_files() -> tools::Rows {
    let mut dirs = vec![std::env::temp_dir()];
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(&l).join("CrashDumps"));
    }
    let all: Vec<PathBuf> = dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path())).collect();
    let work = Mutex::new(all.into_iter());
    let found = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| loop {
                let Some(p) = work.lock().unwrap().next() else { return };
                let (mut size, mut newest) = (0, SystemTime::UNIX_EPOCH);
                weigh(&p, &mut size, &mut newest);
                if newest.elapsed().is_ok_and(|a| a > Duration::from_secs(2 * 86_400)) && !busy(&p) {
                    found.lock().unwrap().push((size, p));
                }
            });
        }
    });
    let mut v = found.into_inner().unwrap();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    let sizes: Vec<u64> = v.iter().map(|x| x.0).collect();
    let mut r = tools::rows_of(v.into_iter().map(|x| x.1).collect());
    if r.sizes.len() == sizes.len() {
        r.sizes = sizes;
    }
    r
}

#[derive(Serialize)]
pub struct Block {
    name: String,
    size: u64,
    files: u64,
    dir: bool,
    parts: Vec<Block>,
}
impl From<Part> for Block {
    fn from(p: Part) -> Self {
        Block { name: p.name, size: p.size, files: p.files, dir: p.dir, parts: p.parts.into_iter().map(Block::from).collect() }
    }
}
#[tauri::command(async)]
pub fn disk_map(app: AppHandle, path: String) -> Res<Vec<Block>> {
    let v = app.state::<App>().index.parts(&path).ok_or("This place isn't indexed yet, so there is no map of it")?;
    Ok(v.into_iter().map(Block::from).collect())
}

/* Colour tags */

#[derive(Serialize, Deserialize, Clone)]
struct Tag {
    path: PathBuf,
    colour: String,
    /// Drive and file number, which survive renaming and moving.
    #[serde(default)]
    id: Option<(String, u64)>,
}
static TAGS: OnceLock<Mutex<Vec<Tag>>> = OnceLock::new();

fn file(app: &AppHandle, name: &str) -> PathBuf {
    app.path().app_config_dir().unwrap_or_default().join(name)
}
fn load<T: serde::de::DeserializeOwned + Default>(app: &AppHandle, name: &str) -> T {
    std::fs::read(file(app, name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn store(app: &AppHandle, name: &str, v: &impl Serialize) -> Res<()> {
    let at = file(app, name);
    let new = at.with_extension("new");
    std::fs::create_dir_all(at.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&new, serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(new, at).map_err(|e| e.to_string())
}

mod id {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::*;

    fn open(p: &Path) -> Option<HANDLE> {
        let z = ops::z(p);
        unsafe { CreateFileW(PCWSTR(z.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None).ok() }
    }
    pub fn of(p: &Path) -> Option<(String, u64)> {
        let drive = p.to_str()?.get(..3).filter(|d| d.ends_with(":\\"))?.to_string();
        let h = open(p)?;
        let mut i = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            let ok = GetFileInformationByHandle(h, &mut i).is_ok();
            let _ = CloseHandle(h);
            ok.then_some((drive, (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64))
        }
    }
    /// Where the file is now.
    pub fn find(id: &(String, u64)) -> Option<PathBuf> {
        let root = open(Path::new(&id.0))?;
        let d = FILE_ID_DESCRIPTOR { dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id.1 as i64 } };
        unsafe {
            let h = OpenFileById(root, &d, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, FILE_FLAG_BACKUP_SEMANTICS);
            let _ = CloseHandle(root);
            let h = h.ok()?;
            let mut b = vec![0u16; 2048];
            let n = GetFinalPathNameByHandleW(h, &mut b, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) as usize;
            let _ = CloseHandle(h);
            let s = String::from_utf16_lossy(b.get(..n)?);
            Some(PathBuf::from(s.strip_prefix(r"\\?\")?))
        }
    }
}

fn with_tags<T>(app: &AppHandle, f: impl FnOnce(&mut Vec<Tag>) -> T) -> T {
    let mut t = TAGS.get_or_init(|| Mutex::new(load(app, "tags.json"))).lock().unwrap();
    f(&mut t)
}

/// All tags. Files that were renamed or moved meanwhile are found again.
#[tauri::command(async)]
pub fn tags(app: AppHandle) -> Vec<(PathBuf, String)> {
    with_tags(&app, |t| {
        let mut changed = false;
        for x in t.iter_mut() {
            if x.path.symlink_metadata().is_ok() {
                // Programs that save by replacing the file give it a new number.
                let now = id::of(&x.path);
                if now.is_some() && now != x.id {
                    (x.id, changed) = (now, true);
                }
            } else if let Some(p) = x.id.as_ref().and_then(id::find) {
                // In the Recycle Bin the old place is kept, in case it is restored.
                if !p.to_string_lossy().to_lowercase().contains("\\$recycle.bin\\") {
                    (x.path, changed) = (p, true);
                }
            }
        }
        if changed {
            let _ = store(&app, "tags.json", t);
        }
        t.iter().map(|x| (x.path.clone(), x.colour.clone())).collect()
    })
}
#[tauri::command(async)]
pub fn tag(app: AppHandle, paths: Vec<PathBuf>, colour: Option<String>) -> Res<()> {
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    with_tags(&app, |t| {
        let these: HashSet<String> = paths.iter().map(|p| low(p)).collect();
        t.retain(|x| !these.contains(&low(&x.path)));
        if let Some(c) = colour {
            t.extend(paths.into_iter().map(|p| Tag { id: id::of(&p), path: p, colour: c.clone() }));
        }
        store(&app, "tags.json", t)
    })?;
    let _ = app.emit("tags", ());
    Ok(())
}
#[tauri::command(async)]
pub fn tagged(app: AppHandle, colour: String) -> tools::Rows {
    tools::rows_of(tags(app).into_iter().filter(|t| t.1 == colour).map(|t| t.0).collect())
}

/// Which of these still exist, for the shelf.
#[tauri::command(async)]
pub fn present(paths: Vec<PathBuf>) -> Vec<bool> {
    paths.iter().map(|p| p.symlink_metadata().is_ok()).collect()
}

/* Sorting rules */

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Rule {
    /// Any of these words in the name, separated by commas. Empty means any name.
    name: String,
    /// A kind from the search, or empty for any.
    kind: String,
    to: PathBuf,
}
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Sorted {
    path: PathBuf,
    auto: bool,
    rules: Vec<Rule>,
}

fn target<'a>(rules: &'a [Rule], name: &str) -> Option<&'a Rule> {
    let low = name.to_lowercase();
    let ext = low.rsplit_once('.').map_or("", |x| x.1);
    rules.iter().find(|r| {
        let words: Vec<String> = r.name.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect();
        let kinds = kind(&r.kind);
        // A rule without any condition would move everything.
        (!words.is_empty() || kinds.is_some())
            && r.to.is_absolute()
            && (words.is_empty() || words.iter().any(|w| low.contains(w.as_str())))
            && kinds.is_none_or(|k| k.split(' ').any(|e| e == ext))
    })
}
/// Files a browser or another program is still writing, and hidden ones.
fn unfinished(p: &Path) -> bool {
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let part = [".crdownload", ".part", ".partial", ".tmp", ".download", ".opdownload", ".glide-part"].iter().any(|e| name.ends_with(e));
    part || name.starts_with("~$") || p.symlink_metadata().map_or(true, |m| !m.is_file() || m.file_size() == 0 || m.file_attributes() & 6 != 0)
}

fn plan(path: &Path, rules: &[Rule], only: Option<&[PathBuf]>) -> Vec<(PathBuf, PathBuf)> {
    let all: Vec<PathBuf> = match only {
        Some(v) => v.to_vec(),
        None => std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect(),
    };
    let low = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    all.into_iter()
        .filter(|p| !unfinished(p))
        .filter_map(|p| target(rules, &p.file_name()?.to_string_lossy()).map(|r| (p.clone(), r.to.clone())))
        .filter(|(_, to)| low(to) != low(path))
        .collect()
}

/// Moves files where the rules say. Names that are taken get a number.
fn sort(app: &AppHandle, moves: Vec<(PathBuf, PathBuf)>) -> Res<usize> {
    let n = moves.len();
    let mut by: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for (p, to) in moves {
        by.entry(to).or_default().push(p);
    }
    let mut jobs = Vec::new();
    let mut bad = None;
    for (to, files) in by {
        let r = std::fs::create_dir_all(&to)
            .map_err(|e| format!("{} can't be made: {e}", to.display()))
            .and_then(|_| Job::start(&files, &to, Options { op: Op::Move, policy: Policy::KeepBoth, ..Default::default() }));
        match r {
            Ok(job) => {
                track(app, job.clone(), crate::name_of(&files), to);
                jobs.push(job);
            }
            Err(e) => bad = Some(e),
        }
    }
    let a = app.clone();
    std::thread::spawn(move || {
        let mut made = Vec::new();
        for j in jobs {
            j.wait();
            made.extend_from_slice(j.created());
        }
        if !made.is_empty() {
            remember(&a, Undo::Move(made));
        }
    });
    bad.map_or(Ok(n), Err)
}

#[tauri::command(async)]
pub fn rules_get(app: AppHandle) -> Vec<Sorted> {
    load(&app, "rules.json")
}
/// Files these rules would move now, and where to.
#[tauri::command(async)]
pub fn rules_try(path: PathBuf, rules: Vec<Rule>) -> Vec<(PathBuf, PathBuf)> {
    plan(&path, &rules, None)
}
#[tauri::command(async)]
pub fn rules_set(app: AppHandle, set: Sorted) -> Res<()> {
    let mut all: Vec<Sorted> = load(&app, "rules.json");
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    all.retain(|s| low(&s.path) != low(&set.path));
    if !set.rules.is_empty() {
        all.push(set);
    }
    store(&app, "rules.json", &all)?;
    watch(&app);
    Ok(())
}
#[tauri::command(async)]
pub fn rules_run(app: AppHandle, path: PathBuf, rules: Vec<Rule>) -> Res<usize> {
    sort(&app, plan(&path, &rules, None))
}

static WATCH: Mutex<Option<notify::RecommendedWatcher>> = Mutex::new(None);

/// Watches the folders whose new files are sorted by themselves.
pub fn watch(app: &AppHandle) {
    use notify::Watcher;
    let mut slot = WATCH.lock().unwrap();
    *slot = None;
    let auto: Vec<Sorted> = load::<Vec<Sorted>>(app, "rules.json").into_iter().filter(|s| s.auto).collect();
    if auto.is_empty() {
        return;
    }
    let (tx, rx) = mpsc::channel::<PathBuf>();
    let w = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        for p in r.into_iter().filter(|e| !matches!(e.kind, notify::EventKind::Remove(_))).flat_map(|e| e.paths) {
            let _ = tx.send(p);
        }
    });
    let Ok(mut w) = w else { return };
    for s in &auto {
        let _ = w.watch(&s.path, notify::RecursiveMode::NonRecursive);
    }
    *slot = Some(w);
    let app = app.clone();
    // Ends by itself once the watcher above is replaced.
    std::thread::spawn(move || {
        // Files waiting until nobody writes to them: size, and since when it is stable.
        let mut waiting: HashMap<PathBuf, (u64, Instant)> = HashMap::new();
        // A file is sorted once. Undoing must not start it over.
        let mut seen: HashSet<(PathBuf, u64, i64)> = HashSet::new();
        loop {
            let next = if waiting.is_empty() { rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected) } else { rx.recv_timeout(Duration::from_millis(500)) };
            match next {
                Ok(p) => {
                    if !waiting.contains_key(&p) && p.is_file() {
                        waiting.insert(p, (u64::MAX, Instant::now()));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(_) => {}
            }
            let mut ready = Vec::new();
            waiting.retain(|p, (size, since)| {
                let Ok(m) = p.metadata() else { return false };
                if m.file_size() != *size {
                    (*size, *since) = (m.file_size(), Instant::now());
                    return true;
                }
                if since.elapsed() < Duration::from_secs(2) || (busy(p) && since.elapsed() < Duration::from_secs(3600)) {
                    return true;
                }
                if seen.insert((p.clone(), m.file_size(), ms(m.last_write_time() as i64))) {
                    ready.push(p.clone());
                }
                false
            });
            for s in &auto {
                let here: Vec<PathBuf> = ready.iter().filter(|p| p.parent() == Some(s.path.as_path())).cloned().collect();
                let moves = plan(&s.path, &s.rules, Some(&here));
                if !moves.is_empty() {
                    let _ = sort(&app, moves);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_first_rule() {
        let r = |n: &str, k: &str, to: &str| Rule { name: n.into(), kind: k.into(), to: to.into() };
        let rules = [r("", "", "C:\\all"), r("invoice, bill", "document", "C:\\bills"), r("", "image", "C:\\pics"), r("x", "image", "rel")];
        let to = |n: &str| target(&rules, n).map(|r| r.to.display().to_string());
        assert_eq!(to("My INVOICE 3.pdf").as_deref(), Some("C:\\bills"));
        assert_eq!(to("bill.png").as_deref(), Some("C:\\pics"));
        assert_eq!(to("notes.txt"), None);
    }
}
