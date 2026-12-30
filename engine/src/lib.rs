//! Glide copy engine.
//!
//! One pool of workers shares three queues: folders to list, batches of small
//! files, and large files. Copying starts while the scan is still running.
//!
//! Every file goes through `CopyFile2`. A hand-written read/write path was
//! measured about three times slower on small files, most likely because
//! Windows and Defender recognise system copies and treat them more cheaply.
//! It also preserves alternate streams and clones blocks where possible.
mod check;
pub mod index;
pub mod watch;
mod win;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering::*};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
pub use win::Media;
use win::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Power::*;

// Missing from windows-sys at this version; values from WinBase.h.
const COPY_FILE_FAIL_IF_EXISTS: u32 = 0x1;
const COPY_FILE_COPY_SYMLINK: u32 = 0x800;

const LARGE: u64 = 16 << 20;
const BATCH_FILES: usize = 24;
const BATCH_BYTES: u64 = 4 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Copy,
    Move,
    /// Permanent.
    Delete,
    /// Carried out by the caller through [`Job::custom`].
    Recycle,
    Archive,
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Policy {
    Ask = 0,
    Replace,
    Skip,
    KeepBoth,
    Newer,
}
impl Policy {
    fn from(v: u8) -> Self {
        [Policy::Ask, Policy::Replace, Policy::Skip, Policy::KeepBoth, Policy::Newer][v as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum State {
    Running = 0,
    Waiting,
    Done,
    Cancelled,
}

struct Dir {
    src: Vec<u16>,
    dst: Vec<u16>,
    /// The target folder was made by this job, so everything in it is new.
    fresh: bool,
}

#[derive(Clone)]
struct Item {
    dir: Arc<Dir>,
    name: Box<[u16]>,
    dst_name: Option<Box<[u16]>>,
    size: u64,
    attrs: u32,
    tag: u32,
    overwrite: bool,
}

#[derive(Clone)]
struct DirTask {
    src: Vec<u16>,
    dst: Vec<u16>,
    attrs: u32,
    tag: u32,
    /// The folder it goes into was made by this job.
    fresh: bool,
}

/// Two files that want the same name.
#[derive(Clone, Debug)]
pub struct Clash {
    pub from: String,
    pub to: String,
    pub from_size: u64,
    pub to_size: u64,
    pub from_time: i64,
    pub to_time: i64,
}

enum Task {
    Dir(DirTask),
    Files(Vec<Item>),
    Large(Item),
}

#[derive(Default)]
struct Queues {
    dirs: Vec<DirTask>,
    small: VecDeque<Vec<Item>>,
    large: VecDeque<Item>,
    active: usize,
    active_dirs: usize,
    active_large: usize,
}

struct Failure {
    path: String,
    message: String,
    /// `None` when there is nothing sensible to retry.
    task: Option<Task>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub state: State,
    pub paused: bool,
    pub scanning: bool,
    pub total_files: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub done_bytes: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Some failures can be tried again.
    pub retryable: bool,
    pub conflicts: u64,
    pub current: String,
    pub elapsed: Duration,
    pub fatal: Option<String>,
    pub verify: bool,
    /// Bytes read back and compared.
    pub checked_bytes: u64,
}

pub struct Job {
    op: Op,
    verify: bool,
    resume: Option<Resume>,
    checked_bytes: AtomicU64,
    /// Large files being written now.
    open: Mutex<Vec<PathBuf>>,
    cross: AtomicBool,
    threads: usize,
    max_large: usize,
    /// Shared by all jobs that write to the same USB stick; true while one writes.
    lane: Option<Arc<AtomicBool>>,
    q: Mutex<Queues>,
    cv: Condvar,
    policy: AtomicU8,
    state: AtomicU8,
    paused: AtomicBool,
    cancel: AtomicBool,
    gate: Mutex<()>,
    gate_cv: Condvar,
    total_files: AtomicU64,
    total_bytes: AtomicU64,
    done_files: AtomicU64,
    done_bytes: AtomicU64,
    skipped: AtomicU64,
    conflicts: Mutex<Vec<Item>>,
    failures: Mutex<Vec<Failure>>,
    src_dirs: Mutex<Vec<Vec<u16>>>,
    /// Top-level results that did not exist before, for undo: source and target.
    created: Vec<(PathBuf, PathBuf)>,
    /// New items in folders that existed before. `None` once there are too many to keep.
    merged: Mutex<Option<Vec<(PathBuf, PathBuf)>>>,
    /// Answers for single files, by lower-case source.
    choices: Mutex<HashMap<String, Policy>>,
    current: Mutex<String>,
    fatal: Mutex<Option<String>>,
    /// Active time only: pauses and waiting for an answer do not count.
    clock: Mutex<(Duration, Option<Instant>)>,
}

#[derive(Clone)]
pub struct Options {
    pub op: Op,
    pub policy: Policy,
    /// Overrides automatic tuning; used by the benchmark.
    pub threads: Option<usize>,
    /// Reads every copy back and compares it with the original.
    pub verify: bool,
    pub resume: Option<Resume>,
}

/// What is known about a job that was cut off by a crash or a power cut.
#[derive(Clone, Default, Debug)]
pub struct Resume {
    /// The last moment it was seen working, as Windows counts time.
    pub until: i64,
    /// Large files it was writing at that moment.
    pub open: Vec<PathBuf>,
    /// [`Job::created`] of the job.
    pub names: Vec<(PathBuf, PathBuf)>,
}
impl Resume {
    /// A file made or changed outside these seconds is not a leftover of the job.
    const SLACK: i64 = 15 * 10_000_000;
}

/// The present moment, as Windows counts time.
pub fn now() -> i64 {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    116_444_736_000_000_000 + (d.as_nanos() / 100) as i64
}
impl Default for Options {
    fn default() -> Self {
        Options { op: Op::Copy, policy: Policy::Ask, threads: None, verify: false, resume: None }
    }
}

fn fold(a: &[u16]) -> String {
    String::from_utf16_lossy(a).to_lowercase()
}

fn inside(child: &[u16], parent: &[u16]) -> bool {
    let (c, p) = (fold(child), fold(parent));
    c == p || c.starts_with(&format!("{}\\", p.trim_end_matches('\\')))
}

fn is_link(tag: u32) -> bool {
    tag == TAG_SYMLINK || tag == TAG_JUNCTION
}

/// The n-th other name in Explorer's style: "a - Copy.txt" or "a (2).txt".
fn other_name(name: &[u16], is_dir: bool, copy_suffix: bool, n: u32) -> Vec<u16> {
    let dot = if is_dir { None } else { name.iter().rposition(|&c| c == b'.' as u16).filter(|&i| i > 0) };
    let (stem, ext) = name.split_at(dot.unwrap_or(name.len()));
    let mid = match (copy_suffix, n) {
        (true, 1) => " - Copy".to_string(),
        (true, n) => format!(" - Copy ({n})"),
        (false, n) => format!(" ({n})"),
    };
    let mut c = stem.to_vec();
    c.extend(mid.encode_utf16());
    c.extend_from_slice(ext);
    c
}

/// The first of those names that is free.
fn free_name(dir: &[u16], name: &[u16], is_dir: bool, copy_suffix: bool) -> Box<[u16]> {
    let mut buf = Vec::new();
    let mut n = if copy_suffix { 1 } else { 2 };
    loop {
        let c = other_name(name, is_dir, copy_suffix, n);
        join_z(&mut buf, dir, &c);
        if attrs_z(&buf).is_none() {
            return c.into();
        }
        n += 1;
    }
}

struct Ctx {
    src: Vec<u16>,
    dst: Vec<u16>,
    tick: Instant,
}

impl Job {
    /// Starts copying or moving `sources` into the folder `dest`.
    pub fn start(sources: &[PathBuf], dest: &Path, opt: Options) -> Result<Arc<Job>, String> {
        std::fs::create_dir_all(dest).map_err(|e| message(e.raw_os_error().unwrap_or(0) as u32))?;
        let dest = verbatim(dest);
        let dst_w = wide(&dest);
        let mut tasks = Vec::new();
        let mut failures = Vec::new();
        let to = media(&dest);
        let mut slow = to;
        let (mut files, mut bytes) = (0, 0);
        let mut z = Vec::new();
        let mut created = Vec::new();

        for s in sources {
            let mut fail = |m: String| failures.push(Failure { path: s.display().to_string(), message: m, task: None });
            let (Some(parent), Some(name)) = (s.parent(), s.file_name()) else {
                fail("A whole drive cannot be copied as one item. Select its contents instead".into());
                continue;
            };
            // Resolve the parent only, so a link is treated as a link.
            let parent = verbatim(parent);
            let parent_w = wide(&parent);
            let name: Vec<u16> = wide(Path::new(name));
            let src = join(&parent_w, &name);
            match (media(&parent), slow) {
                (_, Media::Flash) => {}
                (Media::Hdd, _) => slow = Media::Hdd,
                (Media::Flash, Media::Ssd) => slow = Media::Flash,
                (Media::Network, Media::Ssd) => slow = Media::Network,
                _ => {}
            }
            join_z(&mut z, &parent_w, &name);
            let Some((attrs, size, _)) = attrs_z(&z) else {
                // Moved before the job was cut off.
                if opt.resume.is_none() || opt.op != Op::Move {
                    fail(message(last()));
                }
                continue;
            };
            let link = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0
                && std::fs::symlink_metadata(path_of(&src)).is_ok_and(|m| m.file_type().is_symlink());
            let tag = if link { TAG_SYMLINK } else { 0 };
            let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
            if is_dir && !link && inside(&dst_w, &src) {
                fail("The destination is inside this folder".into());
                continue;
            }
            let same = fold(&parent_w) == fold(&dst_w);
            if same && opt.op == Op::Move {
                continue; // already where it should be
            }
            let shown = PathBuf::from(display(&src));
            let before = opt.resume.as_ref().and_then(|r| r.names.iter().find(|n| n.0 == shown));
            let dst_name = same.then(|| match before.and_then(|b| b.1.file_name()) {
                Some(n) => wide(Path::new(n)).into(),
                None => free_name(&dst_w, &name, is_dir, true),
            });
            join_z(&mut z, &dst_w, dst_name.as_deref().unwrap_or(&name));
            if before.is_some() || attrs_z(&z).is_none() {
                z.pop();
                created.push((display(&src).into(), display(&z).into()));
            }
            if is_dir {
                let dst = join(&dst_w, dst_name.as_deref().unwrap_or(&name));
                tasks.push(Task::Dir(DirTask { src, dst, attrs, tag, fresh: false }));
            } else {
                files += 1;
                bytes += size;
                let dir = Arc::new(Dir { src: parent_w, dst: dst_w.clone(), fresh: false });
                tasks.push(task_for(Item { dir, name: name.into(), dst_name, size, attrs, tag, overwrite: false }));
            }
        }

        let cores = std::thread::available_parallelism().map_or(8, |n| n.get());
        let (auto, max_large) = match slow {
            Media::Ssd => (cores.clamp(8, 16), 3),
            Media::Network => (24, 3),
            Media::Hdd => (4, 1),
            Media::Flash if to == Media::Flash => (1, 1),
            Media::Flash => (4, 1),
        };
        let threads = opt.threads.unwrap_or(auto).max(1);
        let mut job = Job::new(opt.op, threads, max_large, opt.policy, files, bytes, failures, created);
        let j = Arc::get_mut(&mut job).unwrap();
        j.verify = opt.verify;
        j.lane = (to == Media::Flash).then(|| lane(&display(&dst_w)));
        j.resume = opt.resume;
        job.clone().spawn(tasks);
        Ok(job)
    }

    /// Permanently deletes files and folders. Links are removed, not followed.
    pub fn delete(sources: &[PathBuf]) -> Arc<Job> {
        let (mut tasks, mut failures) = (Vec::new(), Vec::new());
        let (mut files, mut bytes) = (0, 0);
        let mut z = Vec::new();
        for s in sources {
            let mut fail = |m: String| failures.push(Failure { path: s.display().to_string(), message: m, task: None });
            let (Some(parent), Some(name)) = (s.parent(), s.file_name()) else {
                fail("A whole drive cannot be deleted".into());
                continue;
            };
            let parent = wide(&verbatim(parent));
            let name = wide(Path::new(name));
            join_z(&mut z, &parent, &name);
            let Some((attrs, size, _)) = attrs_z(&z) else {
                fail(message(last()));
                continue;
            };
            let src = join(&parent, &name);
            let link = std::fs::symlink_metadata(path_of(&src)).is_ok_and(|m| m.file_type().is_symlink());
            let tag = if link { TAG_SYMLINK } else { 0 };
            if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                tasks.push(Task::Dir(DirTask { src, dst: vec![], attrs, tag, fresh: true }));
            } else {
                files += 1;
                bytes += size;
                let dir = Arc::new(Dir { src: parent, dst: vec![], fresh: true });
                tasks.push(Task::Files(vec![Item { dir, name: name.into(), dst_name: None, size, attrs, tag, overwrite: false }]));
            }
        }
        let job = Job::new(Op::Delete, 16, 1, Policy::Ask, files, bytes, failures, vec![]);
        job.clone().spawn(tasks);
        job
    }

    /// A job whose work is done by `f`, shown and controlled like any other.
    pub fn custom(op: Op, total: u64, f: impl FnOnce(&Job) + Send + 'static) -> Arc<Job> {
        let job = Job::new(op, 1, 1, Policy::Ask, total, 0, vec![], vec![]);
        let j = job.clone();
        std::thread::spawn(move || {
            f(&j);
            j.finish();
        });
        job
    }

    /// For custom jobs whose size is found out while they run.
    pub fn expect(&self, n: u64) {
        self.total_files.fetch_add(n, Relaxed);
    }

    /// For custom jobs: counts finished items. False means stop.
    pub fn step(&self, n: u64, name: &str) -> bool {
        self.done_files.fetch_add(n, Relaxed);
        *self.current.lock().unwrap() = name.into();
        self.proceed()
    }

    /// For custom jobs: records something that did not work.
    pub fn report(&self, path: &Path, message: &str) {
        self.note(&wide(path), message.into(), None);
    }

    pub fn stopping(&self) -> bool {
        !self.proceed()
    }

    pub fn policy(&self) -> Policy {
        Policy::from(self.policy.load(SeqCst))
    }

    /// Large files being written at this moment.
    pub fn open(&self) -> Vec<PathBuf> {
        self.open.lock().unwrap().clone()
    }

    pub fn created(&self) -> &[(PathBuf, PathBuf)] {
        &self.created
    }

    /// Everything that is new because of this job, topmost items only: source and target.
    pub fn made(&self) -> Vec<(PathBuf, PathBuf)> {
        let g = self.merged.lock().unwrap();
        let Some(more) = &*g else { return vec![] };
        let mut seen = HashSet::new();
        self.created.iter().chain(more).filter(|m| seen.insert(m.1.clone())).cloned().collect()
    }
    /// The same question, without collecting them.
    pub fn made_any(&self) -> bool {
        self.merged.lock().unwrap().as_ref().is_some_and(|m| !m.is_empty() || !self.created.is_empty())
    }
    /// Notes a new item in a folder that was there before.
    fn new_item(&self, src: &[u16], dst: &[u16]) {
        if matches!(self.op, Op::Copy | Op::Move) {
            let mut g = self.merged.lock().unwrap();
            match &mut *g {
                Some(v) if v.len() >= 50_000 => *g = None,
                Some(v) => v.push((display(src).into(), display(dst).into())),
                None => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        op: Op,
        threads: usize,
        max_large: usize,
        policy: Policy,
        files: u64,
        bytes: u64,
        failures: Vec<Failure>,
        created: Vec<(PathBuf, PathBuf)>,
    ) -> Arc<Job> {
        Arc::new(Job {
            op,
            verify: false,
            resume: None,
            checked_bytes: Default::default(),
            open: Default::default(),
            cross: AtomicBool::new(false),
            threads,
            max_large,
            lane: None,
            created,
            merged: Mutex::new(Some(vec![])),
            choices: Default::default(),
            q: Default::default(),
            cv: Condvar::new(),
            policy: AtomicU8::new(policy as u8),
            state: AtomicU8::new(State::Running as u8),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            gate: Mutex::new(()),
            gate_cv: Condvar::new(),
            total_files: AtomicU64::new(files),
            total_bytes: AtomicU64::new(bytes),
            done_files: Default::default(),
            done_bytes: Default::default(),
            skipped: Default::default(),
            conflicts: Default::default(),
            failures: Mutex::new(failures),
            src_dirs: Default::default(),
            current: Default::default(),
            fatal: Default::default(),
            clock: Mutex::new((Duration::ZERO, Some(Instant::now()))),
        })
    }

    fn spawn(self: Arc<Self>, tasks: Vec<Task>) {
        std::thread::spawn(move || {
            // Keep the PC awake while files are moving.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
            self.run(tasks);
        });
    }

    fn run(&self, mut tasks: Vec<Task>) {
        loop {
            {
                let mut q = self.q.lock().unwrap();
                for t in tasks.drain(..) {
                    match t {
                        Task::Dir(d) => q.dirs.push(d),
                        Task::Files(b) => q.small.push_back(b),
                        Task::Large(i) => q.large.push_back(i),
                    }
                }
            }
            std::thread::scope(|s| {
                for _ in 0..self.threads {
                    s.spawn(|| self.worker());
                }
            });
            if self.cancel.load(SeqCst) || self.conflicts.lock().unwrap().is_empty() {
                break;
            }
            // Everything without a clash is finished; now ask about the rest.
            self.clock_stop();
            let mut g = self.gate.lock().unwrap();
            self.state.store(State::Waiting as u8, SeqCst);
            while self.policy.load(SeqCst) == Policy::Ask as u8 && !self.cancel.load(SeqCst) {
                g = self.gate_cv.wait(g).unwrap();
            }
            drop(g);
            self.state.store(State::Running as u8, SeqCst);
            self.clock_start();
            if self.cancel.load(SeqCst) {
                break;
            }
            let items = std::mem::take(&mut *self.conflicts.lock().unwrap());
            tasks = items.into_iter().filter_map(|i| self.resolve(i)).map(task_for).collect();
        }
        if matches!(self.op, Op::Move | Op::Delete) {
            // Deepest first. Folders that still hold anything stay put.
            let mut d = std::mem::take(&mut *self.src_dirs.lock().unwrap());
            d.sort_by_key(|p| std::cmp::Reverse(p.len()));
            for mut p in d {
                p.push(0);
                unsafe {
                    if RemoveDirectoryW(p.as_ptr()) == 0 && last() == ERROR_ACCESS_DENIED {
                        SetFileAttributesW(p.as_ptr(), FILE_ATTRIBUTE_NORMAL);
                        if RemoveDirectoryW(p.as_ptr()) == 0 && self.op == Op::Delete {
                            self.note(&p[..p.len() - 1], message(last()), None);
                        }
                    }
                }
            }
        }
        self.finish();
    }

    fn finish(&self) {
        self.clock_stop();
        let end = if self.cancel.load(SeqCst) { State::Cancelled } else { State::Done };
        self.state.store(end as u8, SeqCst);
    }

    fn clock_stop(&self) {
        let mut c = self.clock.lock().unwrap();
        if let Some(t) = c.1.take() {
            c.0 += t.elapsed();
        }
    }
    fn clock_start(&self) {
        let mut c = self.clock.lock().unwrap();
        if c.1.is_none() {
            c.1 = Some(Instant::now());
        }
    }

    pub fn op(&self) -> Op {
        self.op
    }

    pub fn pause(&self, on: bool) {
        if self.state() != State::Running {
            return;
        }
        let _g = self.gate.lock().unwrap();
        self.paused.store(on, SeqCst);
        if on {
            self.clock_stop()
        } else {
            self.clock_start()
        }
        self.gate_cv.notify_all();
    }

    pub fn cancel(&self) {
        let _g = self.gate.lock().unwrap();
        self.cancel.store(true, SeqCst);
        self.paused.store(false, SeqCst);
        self.gate_cv.notify_all();
    }

    /// Answers the clash question for this job.
    pub fn decide(&self, p: Policy) {
        let _g = self.gate.lock().unwrap();
        self.policy.store(p as u8, SeqCst);
        self.gate_cv.notify_all();
    }

    /// Answers for some files on their own, and `rest` for all others.
    pub fn decide_each(&self, each: Vec<(String, Policy)>, rest: Policy) {
        self.choices.lock().unwrap().extend(each.into_iter().map(|(p, c)| (p.to_lowercase(), c)));
        self.decide(rest);
    }

    /// The files in question, with what both sides look like.
    pub fn clashes(&self, limit: usize) -> Vec<Clash> {
        let l: Vec<Item> = self.conflicts.lock().unwrap().iter().take(limit).cloned().collect();
        let mut z = Vec::new();
        l.into_iter()
            .map(|i| {
                join_z(&mut z, &i.dir.src, &i.name);
                let (from, a) = (display(&z[..z.len() - 1]), attrs_z(&z));
                join_z(&mut z, &i.dir.dst, &i.name);
                let (to, b) = (display(&z[..z.len() - 1]), attrs_z(&z));
                Clash { from, to, from_size: a.map_or(i.size, |a| a.1), to_size: b.map_or(0, |b| b.1), from_time: a.map_or(0, |a| a.2), to_time: b.map_or(0, |b| b.2) }
            })
            .collect()
    }

    /// Runs the failed items again. Only valid once the job is done.
    pub fn retry(self: &Arc<Self>) -> bool {
        if self.state.compare_exchange(State::Done as u8, State::Running as u8, SeqCst, SeqCst).is_err() {
            return false;
        }
        let mut f = self.failures.lock().unwrap();
        let (again, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut *f).into_iter().partition(|x| x.task.is_some());
        *f = keep;
        drop(f);
        self.clock_start();
        self.clone().spawn(again.into_iter().filter_map(|x| x.task).collect());
        true
    }

    pub fn state(&self) -> State {
        [State::Running, State::Waiting, State::Done, State::Cancelled][self.state.load(SeqCst) as usize]
    }

    /// Path, message, and whether a retry makes sense.
    pub fn failures(&self, limit: usize) -> Vec<(String, String, bool)> {
        let f = self.failures.lock().unwrap();
        f.iter().take(limit).map(|f| (f.path.clone(), f.message.clone(), f.task.is_some())).collect()
    }

    /// A few names of clashing files, for the question in the UI.
    pub fn conflict_names(&self, limit: usize) -> Vec<String> {
        self.conflicts.lock().unwrap().iter().take(limit).map(|i| String::from_utf16_lossy(&i.name)).collect()
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.state();
        let scanning = {
            let q = self.q.lock().unwrap();
            state == State::Running && (q.active_dirs > 0 || !q.dirs.is_empty())
        };
        let c = *self.clock.lock().unwrap();
        let (failed, retryable) = {
            let f = self.failures.lock().unwrap();
            (f.len() as u64, f.iter().any(|f| f.task.is_some()))
        };
        Snapshot {
            state,
            paused: self.paused.load(Relaxed),
            scanning,
            total_files: self.total_files.load(Relaxed),
            total_bytes: self.total_bytes.load(Relaxed),
            done_files: self.done_files.load(Relaxed),
            done_bytes: self.done_bytes.load(Relaxed),
            skipped: self.skipped.load(Relaxed),
            failed,
            retryable: state == State::Done && retryable,
            conflicts: self.conflicts.lock().unwrap().len() as u64,
            current: self.current.lock().unwrap().clone(),
            elapsed: c.0 + c.1.map_or(Duration::ZERO, |t| t.elapsed()),
            fatal: self.fatal.lock().unwrap().clone(),
            verify: self.verify,
            checked_bytes: self.checked_bytes.load(Relaxed),
        }
    }

    pub fn wait(&self) {
        while matches!(self.state(), State::Running | State::Waiting) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until no other job writes to this USB stick. False means stop.
    fn enter(&self) -> bool {
        let Some(l) = &self.lane else { return true };
        let mut told = false;
        while l.swap(true, SeqCst) {
            if !told {
                told = true;
                *self.current.lock().unwrap() = "Waiting for another copy to this drive".into();
            }
            std::thread::sleep(Duration::from_millis(25));
            if !self.proceed() {
                return false;
            }
        }
        true
    }

    fn leave(&self) {
        if let Some(l) = &self.lane {
            l.store(false, SeqCst);
        }
    }

    /// Blocks while paused. False means stop.
    fn proceed(&self) -> bool {
        if self.paused.load(Relaxed) {
            let mut g = self.gate.lock().unwrap();
            while self.paused.load(SeqCst) && !self.cancel.load(SeqCst) {
                g = self.gate_cv.wait(g).unwrap();
            }
        }
        !self.cancel.load(Relaxed)
    }

    fn worker(&self) {
        let mut cx = Ctx { src: Vec::with_capacity(300), dst: Vec::with_capacity(300), tick: Instant::now() };
        loop {
            let task = {
                let mut q = self.q.lock().unwrap();
                loop {
                    if self.cancel.load(Relaxed) {
                        q.dirs.clear();
                        q.small.clear();
                        q.large.clear();
                        self.cv.notify_all();
                        return;
                    }
                    // Folders first: totals settle quickly, so the estimate is honest.
                    if let Some(d) = q.dirs.pop() {
                        q.active_dirs += 1;
                        q.active += 1;
                        break Task::Dir(d);
                    }
                    if q.active_large < self.max_large {
                        if let Some(i) = q.large.pop_front() {
                            q.active_large += 1;
                            q.active += 1;
                            break Task::Large(i);
                        }
                    }
                    if let Some(b) = q.small.pop_front() {
                        q.active += 1;
                        break Task::Files(b);
                    }
                    if q.active == 0 {
                        self.cv.notify_all();
                        return;
                    }
                    q = self.cv.wait(q).unwrap();
                }
            };
            let (mut d, mut l) = (0, 0);
            match task {
                Task::Dir(t) => {
                    d = 1;
                    self.do_dir(t)
                }
                Task::Large(i) => {
                    l = 1;
                    self.do_file(i, &mut cx)
                }
                Task::Files(b) => {
                    for i in b {
                        self.do_file(i, &mut cx);
                    }
                }
            }
            let mut q = self.q.lock().unwrap();
            q.active -= 1;
            q.active_dirs -= d;
            q.active_large -= l;
            if q.active == 0 || l == 1 {
                self.cv.notify_all();
            }
        }
    }

    fn fail(&self, path: &[u16], code: u32, task: Task) {
        if matches!(code, ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL) {
            *self.fatal.lock().unwrap() = Some(message(code));
            self.cancel();
        }
        self.note(path, message(code), Some(task));
    }

    fn note(&self, path: &[u16], message: String, task: Option<Task>) {
        self.failures.lock().unwrap().push(Failure { path: display(path), message, task });
    }

    fn do_dir(&self, t: DirTask) {
        if !self.proceed() {
            return;
        }
        let mut sz = t.src.clone();
        sz.push(0);
        let mut dz = t.dst.clone();
        dz.push(0);
        let moving = self.op == Op::Move;
        let deleting = self.op == Op::Delete;
        if deleting && is_link(t.tag) {
            self.total_files.fetch_add(1, Relaxed);
            if unsafe { RemoveDirectoryW(sz.as_ptr()) } == 0 {
                return self.note(&t.src, message(last()), None);
            }
            self.done_files.fetch_add(1, Relaxed);
            return;
        }

        if moving && !self.cross.load(Relaxed) {
            if unsafe { MoveFileExW(sz.as_ptr(), dz.as_ptr(), 0) } != 0 {
                self.total_files.fetch_add(1, Relaxed);
                self.done_files.fetch_add(1, Relaxed);
                if !t.fresh {
                    self.new_item(&t.src, &t.dst);
                }
                return;
            }
            match last() {
                ERROR_NOT_SAME_DEVICE => self.cross.store(true, Relaxed),
                // Something inside is open, or the folder exists: go file by file.
                ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS | ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION => {}
                e => return self.fail(&t.src.clone(), e, Task::Dir(t)),
            }
        }

        if is_link(t.tag) {
            self.total_files.fetch_add(1, Relaxed);
            match clone_dir_link(&sz, &dz) {
                Ok(()) => {
                    self.done_files.fetch_add(1, Relaxed);
                    if !t.fresh {
                        self.new_item(&t.src, &t.dst);
                    }
                    if moving {
                        unsafe { RemoveDirectoryW(sz.as_ptr()) };
                    }
                }
                Err(ERROR_ALREADY_EXISTS) => {
                    self.skipped.fetch_add(1, Relaxed);
                }
                Err(e) => self.note(&t.src, message(e), None),
            }
            return;
        }

        let mut fresh = true;
        unsafe {
            if deleting {
            } else if CreateDirectoryW(dz.as_ptr(), null()) == 0 {
                fresh = t.fresh;
                let e = last();
                if !attrs_z(&dz).is_some_and(|a| a.0 & FILE_ATTRIBUTE_DIRECTORY != 0) {
                    return self.fail(&t.src.clone(), e, Task::Dir(t));
                }
            } else {
                if !t.fresh {
                    self.new_item(&t.src, &t.dst);
                }
                let keep = t.attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_READONLY);
                if keep != 0 {
                    SetFileAttributesW(dz.as_ptr(), keep);
                }
            }
        }

        let dir = Arc::new(Dir { src: t.src.clone(), dst: t.dst.clone(), fresh });
        let (mut dirs, mut batches, mut large) = (Vec::new(), Vec::new(), Vec::new());
        let mut batch = Vec::new();
        let (mut batch_bytes, mut files, mut bytes) = (0u64, 0u64, 0u64);
        let r = list(&t.src, |e| {
            if e.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                dirs.push(DirTask { src: join(&dir.src, &e.name), dst: join(&dir.dst, &e.name), attrs: e.attrs, tag: e.tag, fresh });
                return;
            }
            files += 1;
            bytes += e.size;
            let size = e.size;
            let it = Item { dir: dir.clone(), name: e.name, dst_name: None, size, attrs: e.attrs, tag: e.tag, overwrite: false };
            if size >= LARGE && !deleting {
                large.push(it);
                return;
            }
            batch.push(it);
            batch_bytes += size;
            if batch.len() >= BATCH_FILES || batch_bytes >= BATCH_BYTES {
                batches.push(std::mem::take(&mut batch));
                batch_bytes = 0;
            }
        });
        if !batch.is_empty() {
            batches.push(batch);
        }
        self.total_files.fetch_add(files, Relaxed);
        self.total_bytes.fetch_add(bytes, Relaxed);
        let found = files > 0 || !dirs.is_empty();
        if found {
            let mut q = self.q.lock().unwrap();
            q.dirs.extend(dirs);
            q.small.extend(batches);
            q.large.extend(large);
            drop(q);
            self.cv.notify_all();
        }
        match r {
            // A partial listing is not retried as a whole: that would count files twice.
            Err(e) if found => self.note(&t.src, message(e), None),
            Err(e) => self.fail(&t.src.clone(), e, Task::Dir(t)),
            Ok(()) if moving || deleting => self.src_dirs.lock().unwrap().push(t.src),
            Ok(()) => {}
        }
    }

    /// Applies the clash policy. `None` means the file was skipped or parked.
    fn resolve(&self, mut it: Item) -> Option<Item> {
        let own = {
            let mut c = self.choices.lock().unwrap();
            if c.is_empty() { None } else { c.remove(&display(&join(&it.dir.src, &it.name)).to_lowercase()) }
        };
        match own.unwrap_or(Policy::from(self.policy.load(SeqCst))) {
            Policy::Ask => {
                self.conflicts.lock().unwrap().push(it);
                return None;
            }
            Policy::Replace => it.overwrite = true,
            Policy::KeepBoth => it.dst_name = Some(free_name(&it.dir.dst, &it.name, false, false)),
            p => {
                let mut b = Vec::new();
                join_z(&mut b, &it.dir.src, &it.name);
                let s = attrs_z(&b).map_or(0, |a| a.2);
                join_z(&mut b, &it.dir.dst, &it.name);
                let d = attrs_z(&b).map_or(0, |a| a.2);
                if p == Policy::Newer && s > d {
                    it.overwrite = true;
                } else {
                    self.skipped.fetch_add(1, Relaxed);
                    self.total_bytes.fetch_sub(it.size, Relaxed);
                    return None;
                }
            }
        }
        Some(it)
    }

    fn do_file(&self, mut it: Item, cx: &mut Ctx) {
        let mut tries = 0;
        loop {
            if !self.proceed() {
                return;
            }
            join_z(&mut cx.src, &it.dir.src, &it.name);
            join_z(&mut cx.dst, &it.dir.dst, it.dst_name.as_deref().unwrap_or(&it.name));
            if cx.tick.elapsed() > Duration::from_millis(60) || it.size >= LARGE {
                cx.tick = Instant::now();
                if let Ok(mut c) = self.current.try_lock() {
                    *c = String::from_utf16_lossy(&it.name);
                }
            }
            match self.transfer(&it, cx) {
                Ok(()) => {
                    self.done_files.fetch_add(1, Relaxed);
                    if !it.dir.fresh && !it.overwrite {
                        self.new_item(&cx.src[..cx.src.len() - 1], &cx.dst[..cx.dst.len() - 1]);
                    }
                    return;
                }
                Err(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS) if !it.overwrite => {
                    match self.leftover(&mut it, cx) {
                        Some(Ok(())) => {
                            self.done_files.fetch_add(1, Relaxed);
                            return;
                        }
                        Some(Err(ERROR_REQUEST_ABORTED)) => return,
                        Some(Err(e)) => {
                            let p = join(&it.dir.src, &it.name);
                            return self.fail(&p, e, task_for(it));
                        }
                        None if it.overwrite => continue,
                        None => {}
                    }
                    match self.resolve(it) {
                        Some(n) => it = n,
                        None => return,
                    }
                }
                // Once more, and then it is reported.
                Err(BAD_COPY) if tries < 2 => {
                    tries = 2;
                    it.overwrite = true;
                }
                Err(BAD_COPY) => {
                    unsafe { DeleteFileW(cx.dst.as_ptr()) };
                    it.overwrite = false;
                    let p = join(&it.dir.src, &it.name);
                    return self.fail(&p, BAD_COPY, task_for(it));
                }
                Err(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) if tries < 2 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(60));
                }
                Err(ERROR_REQUEST_ABORTED) if self.cancel.load(Relaxed) => return,
                Err(e) => {
                    let p = join(&it.dir.src, &it.name);
                    return self.fail(&p, e, task_for(it));
                }
            }
        }
    }

    fn transfer(&self, it: &Item, cx: &mut Ctx) -> Result<(), u32> {
        let moving = self.op == Op::Move;
        if self.op == Op::Delete {
            unsafe {
                if it.attrs & FILE_ATTRIBUTE_READONLY != 0 {
                    SetFileAttributesW(cx.src.as_ptr(), FILE_ATTRIBUTE_NORMAL);
                }
                if DeleteFileW(cx.src.as_ptr()) == 0 && last() != ERROR_FILE_NOT_FOUND {
                    return Err(last());
                }
            }
            self.done_bytes.fetch_add(it.size, Relaxed);
            return Ok(());
        }
        if it.overwrite {
            // Read-only, hidden or system targets refuse to be replaced otherwise.
            if let Some((a, ..)) = attrs_z(&cx.dst) {
                if a & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
                    unsafe { SetFileAttributesW(cx.dst.as_ptr(), FILE_ATTRIBUTE_NORMAL) };
                }
            }
        }
        if moving && !self.cross.load(Relaxed) {
            let f = if it.overwrite { MOVEFILE_REPLACE_EXISTING } else { 0 };
            if unsafe { MoveFileExW(cx.src.as_ptr(), cx.dst.as_ptr(), f) } != 0 {
                self.done_bytes.fetch_add(it.size, Relaxed);
                return Ok(());
            }
            match last() {
                ERROR_NOT_SAME_DEVICE => self.cross.store(true, Relaxed),
                e => return Err(e),
            }
        }
        let big = it.size >= LARGE;
        let dst = path_of(&cx.dst[..cx.dst.len() - 1]);
        if big {
            self.open.lock().unwrap().push(display(&cx.dst[..cx.dst.len() - 1]).into());
        }
        let r = self.copy_system(it, cx);
        if big {
            let shown = PathBuf::from(display(&cx.dst[..cx.dst.len() - 1]));
            self.open.lock().unwrap().retain(|p| *p != shown);
        }
        r?;
        if self.verify && it.tag != TAG_SYMLINK {
            self.check(it, cx, &dst).inspect_err(|_| {
                self.done_bytes.fetch_sub(it.size, Relaxed);
            })?;
        }
        if moving {
            self.remove_source(it, cx);
        }
        Ok(())
    }

    /// After a copy, when moving.
    fn remove_source(&self, it: &Item, cx: &Ctx) {
        unsafe {
            if it.attrs & FILE_ATTRIBUTE_READONLY != 0 {
                SetFileAttributesW(cx.src.as_ptr(), FILE_ATTRIBUTE_NORMAL);
            }
            if DeleteFileW(cx.src.as_ptr()) == 0 {
                let m = format!("Copied, but the original could not be removed: {}", message(last()));
                self.note(&cx.src[..cx.src.len() - 1], m, None);
            }
        }
    }

    /// Reads a copy back. Nothing is deleted before this has passed.
    fn check(&self, it: &Item, cx: &Ctx, dst: &Path) -> Result<(), u32> {
        if it.size >= LARGE {
            *self.current.lock().unwrap() = format!("Checking {}", String::from_utf16_lossy(&it.name));
        }
        let mut was = 0;
        let r = check::same(&path_of(&cx.src[..cx.src.len() - 1]), dst, |n| {
            self.checked_bytes.fetch_add(n - was, Relaxed);
            was = n;
            self.proceed()
        });
        if !matches!(r, Ok(true)) {
            self.checked_bytes.fetch_sub(was, Relaxed);
        }
        match r {
            Ok(true) => Ok(()),
            Ok(false) => Err(BAD_COPY),
            Err(e) => Err(code_of(e)),
        }
    }

    /// Going on after a crash: what to do with a file that is already there.
    /// `None` leaves it to the usual rules, or to a fresh copy if `overwrite` was set.
    fn leftover(&self, it: &mut Item, cx: &mut Ctx) -> Option<Result<(), u32>> {
        let r = self.resume.as_ref()?;
        let (_, size, time) = attrs_z(&cx.src)?;
        for n in 1.. {
            if n > 1 {
                // "Keep both" may have given it another name.
                if self.policy() != Policy::KeepBoth || it.dst_name.is_some() && n == 2 {
                    return None;
                }
                let name = other_name(&it.name, false, false, n);
                join_z(&mut cx.dst, &it.dir.dst, &name);
                attrs_z(&cx.dst)?;
                it.dst_name = Some(name.into());
            }
            let found = attrs_z(&cx.dst).filter(|a| a.0 & FILE_ATTRIBUTE_DIRECTORY == 0);
            let dst = path_of(&cx.dst[..cx.dst.len() - 1]);
            if let Some((_, s, t)) = found {
                let near = |t: i64| (t - r.until).abs() <= Resume::SLACK;
                let shown = PathBuf::from(display(&cx.dst[..cx.dst.len() - 1]));
                let cut = (t <= r.until + Resume::SLACK && r.open.contains(&shown)) || (near(t) && near(born_z(&cx.dst)));
                // FAT counts in steps of two seconds. A file made just before it was
                // copied could look whole by chance, so `cut` counts for more.
                let whole = !cut && s == size && (t - time).abs() <= 20_000_000;
                if cut || whole {
                    return self.finish_leftover(it, cx, &dst, whole);
                }
            }
            if n > 1 {
                it.dst_name = None;
            }
        }
        None
    }

    fn finish_leftover(&self, it: &mut Item, cx: &Ctx, dst: &Path, whole: bool) -> Option<Result<(), u32>> {
        if !whole && it.size < LARGE {
            it.overwrite = true;
            return None;
        }
        // An original is never deleted on the strength of its date alone.
        let look = self.verify || self.op == Op::Move;
        if !whole || look {
            let src = path_of(&cx.src[..cx.src.len() - 1]);
            let mut was = 0;
            if let Err(e) = check::mend(&src, dst, |n| {
                self.done_bytes.fetch_add(n - was, Relaxed);
                was = n;
                self.proceed()
            }) {
                self.done_bytes.fetch_sub(was, Relaxed);
                return Some(Err(code_of(e)));
            }
            if look {
                if let Err(e) = self.check(it, cx, dst) {
                    self.done_bytes.fetch_sub(was, Relaxed);
                    return Some(Err(e));
                }
            }
        } else {
            self.done_bytes.fetch_add(it.size, Relaxed);
        }
        if self.op == Op::Move {
            self.remove_source(it, cx);
        }
        Some(Ok(()))
    }

    fn copy_system(&self, it: &Item, cx: &mut Ctx) -> Result<(), u32> {
        struct Cb<'a> {
            job: &'a Job,
            seen: AtomicI64,
            size: i64,
            stop: AtomicBool,
            /// This job holds the lane.
            held: AtomicBool,
        }
        unsafe extern "system" fn cb(m: *const COPYFILE2_MESSAGE, c: *const c_void) -> COPYFILE2_MESSAGE_ACTION {
            let c = &*(c as *const Cb);
            if (*m).Type == COPYFILE2_CALLBACK_CHUNK_FINISHED {
                // Includes alternate streams, which the totals do not count.
                let now = ((*m).Info.ChunkFinished.uliTotalBytesTransferred as i64).min(c.size);
                let was = c.seen.fetch_max(now, Relaxed);
                if now > was {
                    c.job.done_bytes.fetch_add((now - was) as u64, Relaxed);
                }
                // A paused job lets others use the drive.
                if c.job.paused.load(Relaxed) && c.held.swap(false, Relaxed) {
                    c.job.leave();
                }
                let mut go = c.job.proceed();
                if go && !c.held.load(Relaxed) {
                    go = c.job.enter();
                    c.held.store(go, Relaxed);
                }
                if !go {
                    c.stop.store(true, Relaxed);
                    return COPYFILE2_PROGRESS_CANCEL;
                }
            }
            COPYFILE2_PROGRESS_CONTINUE
        }
        let c = Cb { job: self, seen: AtomicI64::new(0), size: it.size as i64, stop: AtomicBool::new(false), held: AtomicBool::new(true) };
        if !self.enter() {
            return Err(ERROR_REQUEST_ABORTED);
        }
        unsafe {
            let mut p: COPYFILE2_EXTENDED_PARAMETERS = std::mem::zeroed();
            p.dwSize = std::mem::size_of_val(&p) as u32;
            if !it.overwrite {
                p.dwCopyFlags |= COPY_FILE_FAIL_IF_EXISTS;
            }
            if it.tag == TAG_SYMLINK {
                p.dwCopyFlags |= COPY_FILE_COPY_SYMLINK;
            }
            p.pProgressRoutine = Some(cb);
            p.pvCallbackContext = &c as *const _ as *mut c_void;
            let hr = CopyFile2(cx.src.as_ptr(), cx.dst.as_ptr(), &p);
            if c.held.load(Relaxed) {
                self.leave();
            }
            let seen = c.seen.load(Relaxed) as u64;
            if hr < 0 {
                self.done_bytes.fetch_sub(seen, Relaxed);
                return Err(if c.stop.load(Relaxed) { ERROR_REQUEST_ABORTED } else { hr as u32 & 0xFFFF });
            }
            // Cloned files may report no chunks at all.
            self.done_bytes.fetch_add(it.size.saturating_sub(seen), Relaxed);
            Ok(())
        }
    }
}

/// One flag per drive letter, for as long as the program runs.
fn lane(path: &str) -> Arc<AtomicBool> {
    static LANES: Mutex<Vec<(char, Arc<AtomicBool>)>> = Mutex::new(Vec::new());
    let c = path.chars().next().unwrap_or('?').to_ascii_uppercase();
    let mut v = LANES.lock().unwrap();
    if let Some(l) = v.iter().find(|l| l.0 == c) {
        return l.1.clone();
    }
    v.push((c, Default::default()));
    v[v.len() - 1].1.clone()
}

fn code_of(e: std::io::Error) -> u32 {
    if e.kind() == std::io::ErrorKind::Interrupted { ERROR_REQUEST_ABORTED } else { e.raw_os_error().map_or(ERROR_READ_FAULT, |c| c as u32) }
}

fn task_for(i: Item) -> Task {
    if i.size >= LARGE {
        Task::Large(i)
    } else {
        Task::Files(vec![i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A job for one file that writes to a "USB stick" shared through `l`.
    fn job(src: &Path, to: &Path, l: &Arc<AtomicBool>) -> Arc<Job> {
        let size = src.metadata().unwrap().len();
        let dir = Arc::new(Dir { src: wide(&verbatim(src.parent().unwrap())), dst: wide(&verbatim(to)), fresh: false });
        let name: Box<[u16]> = wide(Path::new(src.file_name().unwrap())).into();
        let it = Item { dir, name, dst_name: None, size, attrs: FILE_ATTRIBUTE_NORMAL, tag: 0, overwrite: false };
        let mut j = Job::new(Op::Copy, 1, 1, Policy::Ask, 1, size, vec![], vec![]);
        Arc::get_mut(&mut j).unwrap().lane = Some(l.clone());
        j.clone().spawn(vec![task_for(it)]);
        j
    }

    #[test]
    fn jobs_take_turns_on_a_usb_stick() {
        let root = std::env::temp_dir().join(format!("glide-lane-{}", std::process::id()));
        for d in ["a", "b", "c"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let src = root.join("v.bin");
        std::fs::File::create(&src).unwrap().set_len(400 << 20).unwrap();
        let l = Arc::new(AtomicBool::new(true));

        // Someone else is writing: nothing starts, and cancelling still works.
        let a = job(&src, &root.join("a"), &l);
        until("says that it waits", || a.snapshot().current.starts_with("Waiting"));
        assert!(!root.join("a/v.bin").exists());
        a.cancel();
        until("cancels", || a.state() == State::Cancelled);
        assert!(l.load(SeqCst), "the lane still belongs to the other job");
        l.store(false, SeqCst);

        // A paused job steps aside, and goes on afterwards.
        let b = job(&src, &root.join("b"), &l);
        until("starts", || b.snapshot().done_bytes > 0);
        b.pause(true);
        until("steps aside", || !l.load(SeqCst));
        assert_eq!(b.state(), State::Running, "paused in the middle of the file");
        let c = job(&src, &root.join("c"), &l);
        c.wait();
        b.pause(false);
        b.wait();
        for (j, d) in [(&b, "b"), (&c, "c")] {
            assert_eq!((j.state(), j.snapshot().done_files), (State::Done, 1));
            assert_eq!(root.join(d).join("v.bin").metadata().unwrap().len(), 400 << 20);
        }
        assert!(!l.load(SeqCst));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
