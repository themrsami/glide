//! Notes about copies that are still running. Whatever is left of them at the
//! next start was cut off by a crash, a power cut or a restart, and can go on.
use crate::{begin_with, busy, name_of, policy, App};
use glide_engine::{Job, Op, Options, Policy, Resume};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// Glide is closing: notes of running jobs stay.
pub static CLOSING: AtomicBool = AtomicBool::new(false);
/// Found at the start, not yet answered.
static FOUND: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Note {
    sources: Vec<PathBuf>,
    dest: PathBuf,
    moving: bool,
    policy: String,
    until: i64,
    open: Vec<PathBuf>,
    names: Vec<(PathBuf, PathBuf)>,
    done: u64,
    total: u64,
}

#[derive(Serialize)]
pub struct Found {
    id: String,
    title: String,
    dest: PathBuf,
    moving: bool,
    done: u64,
    total: u64,
}

fn folder(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|d| d.join("unfinished"))
}

fn word(p: Policy) -> &'static str {
    match p {
        Policy::Ask => "ask",
        Policy::Replace => "replace",
        Policy::Skip => "skip",
        Policy::KeepBoth => "both",
        Policy::Newer => "newer",
    }
}

/// Keeps a note while the job runs. Quick jobs never write one.
pub fn follow(app: &AppHandle, job: &Arc<Job>, sources: Vec<PathBuf>, dest: PathBuf) {
    let Some(dir) = folder(app) else { return };
    let job = job.clone();
    std::thread::spawn(move || {
        let t = Instant::now();
        let mut due = Duration::from_millis(1200);
        let file = dir.join(format!("{}.json", glide_engine::now()));
        let mut n = Note { sources, dest, moving: job.op() == Op::Move, names: job.created().to_vec(), ..Default::default() };
        while busy(&job) {
            std::thread::sleep(Duration::from_millis(100));
            if t.elapsed() < due {
                continue;
            }
            due = t.elapsed() + Duration::from_secs(2);
            let s = job.snapshot();
            n.policy = word(job.policy()).into();
            n.open = job.open();
            n.until = glide_engine::now();
            (n.done, n.total) = (s.done_files, s.total_files);
            let _ = std::fs::create_dir_all(&dir);
            let tmp = file.with_extension("tmp");
            // Swapped in whole, so a power cut can't leave half a note.
            if std::fs::write(&tmp, serde_json::to_vec(&n).unwrap()).is_ok() {
                let _ = std::fs::rename(&tmp, &file);
            }
        }
        if !CLOSING.load(SeqCst) {
            let _ = std::fs::remove_file(&file);
        }
    });
}

/// At the start, before any job runs.
pub fn look(app: &AppHandle) {
    let Some(dir) = folder(app) else { return };
    let mut v = Vec::new();
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = f.path();
        let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > Duration::from_secs(14 * 86_400));
        if old || p.extension().is_none_or(|e| e != "json") {
            let _ = std::fs::remove_file(p);
        } else {
            v.push(p);
        }
    }
    *FOUND.lock().unwrap() = v;
}

fn read(p: &Path) -> Option<Note> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

#[tauri::command(async)]
pub fn unfinished() -> Vec<Found> {
    let l = FOUND.lock().unwrap().clone();
    l.iter()
        .filter_map(|p| {
            let n = read(p)?;
            Some(Found { id: p.file_stem()?.to_string_lossy().into_owned(), title: name_of(&n.sources), dest: n.dest, moving: n.moving, done: n.done, total: n.total })
        })
        .collect()
}

/// Goes on with one, or forgets it. What has been copied stays either way.
#[tauri::command(async)]
pub fn unfinished_end(app: AppHandle, id: String, go: bool) -> Result<(), String> {
    let is = |p: &PathBuf| p.file_stem().is_some_and(|s| s.to_string_lossy() == id);
    let Some(p) = FOUND.lock().unwrap().iter().find(|p| is(p)).cloned() else { return Ok(()) };
    if go {
        let n = read(&p).ok_or("This copy can no longer be continued")?;
        // A drive that is not plugged in must not look like lost files.
        let root = |p: &Path| p.ancestors().last().map(Path::to_path_buf).unwrap_or_default();
        for q in std::iter::once(&n.dest).chain(n.sources.first()) {
            if !root(q).exists() {
                return Err(format!("{} is not connected", root(q).display()));
            }
        }
        let verify = app.state::<App>().settings.lock().unwrap().verify;
        let resume = Some(Resume { until: n.until, open: n.open, names: n.names });
        let o = Options { op: if n.moving { Op::Move } else { Op::Copy }, policy: policy(&n.policy), verify, resume, threads: None };
        begin_with(&app, n.sources, n.dest, o, true)?;
    }
    FOUND.lock().unwrap().retain(|p| !is(p));
    let _ = std::fs::remove_file(p);
    Ok(())
}
