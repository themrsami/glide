//! Comparing two folders and bringing them in line.
use crate::{ops, remember, track, Undo};
use glide_engine::{Job, Op, State};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;
use tauri::AppHandle;

type Res<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    OnlyA,
    OnlyB,
    NewerA,
    NewerB,
    /// Same date but not the same contents, or a file against a folder.
    Differs,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    rel: String,
    kind: Kind,
    dir: bool,
    /// Size and Windows file time on each side. The time is text, as it is too long for a page's numbers.
    a: Option<(u64, String)>,
    b: Option<(u64, String)>,
    /// Milliseconds since 1970, for showing.
    time: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compared {
    diffs: Vec<Diff>,
    same: usize,
    /// Folders that couldn't be read, and links. Nothing in them is touched.
    left_out: Vec<String>,
    /// Whether replaced files can go to the Recycle Bin on each side.
    bin_a: bool,
    bin_b: bool,
}

struct Ent {
    rel: String,
    size: u64,
    time: u64,
    dir: bool,
}
#[derive(Default)]
struct Tree {
    all: BTreeMap<String, Ent>,
    blocked: Vec<String>,
}

fn walk(root: &Path) -> Res<Tree> {
    std::fs::read_dir(root).map_err(|e| format!("{} can't be opened: {e}", root.display()))?;
    let mut t = Tree::default();
    let mut dirs = vec![String::new()];
    while let Some(d) = dirs.pop() {
        let Ok(list) = std::fs::read_dir(root.join(&d)) else {
            t.blocked.push(d);
            continue;
        };
        for e in list {
            let Ok(e) = e else {
                // A listing that breaks off must not look like missing files.
                t.blocked.push(d.clone());
                break;
            };
            let name = e.file_name().to_string_lossy().into_owned();
            if d.is_empty() && matches!(name.to_lowercase().as_str(), "$recycle.bin" | "system volume information") {
                continue;
            }
            let rel = if d.is_empty() { name.clone() } else { format!("{d}\\{name}") };
            let Ok(m) = e.metadata() else {
                t.blocked.push(rel);
                continue;
            };
            if m.file_type().is_symlink() || name.contains('\u{FFFD}') {
                t.blocked.push(rel);
                continue;
            }
            if m.is_dir() {
                dirs.push(rel.clone());
            }
            t.all.insert(rel.to_lowercase(), Ent { rel, size: if m.is_dir() { 0 } else { m.file_size() }, time: m.last_write_time(), dir: m.is_dir() });
        }
    }
    Ok(t)
}
fn inside(rel: &str, tops: &HashSet<String>) -> bool {
    tops.contains("") || tops.contains(rel) || rel.match_indices('\\').any(|(i, _)| tops.contains(&rel[..i]))
}
fn same_contents(a: &Path, b: &Path) -> bool {
    let h = |p: &Path| -> std::io::Result<blake3::Hash> {
        let mut h = blake3::Hasher::new();
        h.update_reader(std::fs::File::open(p)?)?;
        Ok(h.finalize())
    };
    matches!((h(a), h(b)), (Ok(x), Ok(y)) if x == y)
}
/// Memory sticks and network drives have no Recycle Bin.
fn has_bin(p: &Path) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    let s = p.to_string_lossy();
    let Some(root) = s.get(..3).filter(|r| r.ends_with(":\\")) else { return false };
    let z = ops::z(Path::new(root));
    unsafe { GetDriveTypeW(PCWSTR(z.as_ptr())) == 3 }
}

fn diff(a: &Path, b: &Path) -> Res<Compared> {
    let key = |p: &Path| format!("{}\\", p.display().to_string().trim_end_matches('\\').to_lowercase());
    let (ka, kb) = (key(a), key(b));
    if ka.starts_with(&kb) || kb.starts_with(&ka) {
        return Err("Choose two separate folders. These are the same, or one is inside the other".into());
    }
    let (ta, tb) = std::thread::scope(|s| {
        let x = s.spawn(|| walk(a));
        let y = walk(b);
        (x.join().unwrap_or_else(|_| Err("The folder could not be read".into())), y)
    });
    let (ta, tb) = (ta?, tb?);
    let mut left_out: Vec<String> = ta.blocked.into_iter().chain(tb.blocked).collect();
    left_out.sort();
    left_out.dedup();
    let blocked: HashSet<String> = left_out.iter().map(|r| r.to_lowercase()).collect();

    let mut out: Vec<Diff> = Vec::new();
    let mut same = 0;
    // Folders that exist on one side only are listed once, not file by file.
    let mut tops: HashSet<String> = HashSet::new();
    let mut unsure = Vec::new();
    let keys: BTreeSet<&String> = ta.all.keys().chain(tb.all.keys()).collect();
    for k in keys {
        if inside(k, &blocked) || inside(k, &tops) {
            continue;
        }
        let (x, y) = (ta.all.get(k), tb.all.get(k));
        let pack = |e: &Ent, t: &BTreeMap<String, Ent>| {
            let pre = format!("{k}\\");
            let size = if e.dir { t.range(pre.clone()..).take_while(|(x, _)| x.starts_with(&pre)).map(|(_, e)| e.size).sum() } else { e.size };
            (size, e.time.to_string())
        };
        let kind = match (x, y) {
            (Some(p), Some(q)) if p.dir && q.dir => continue,
            (Some(p), Some(q)) if p.dir != q.dir => Kind::Differs,
            (Some(p), Some(q)) => {
                // Memory sticks round dates to two seconds.
                let close = p.time.abs_diff(q.time) <= 20_000_000;
                if close && p.size == q.size {
                    same += 1;
                    continue;
                }
                if p.size == q.size {
                    unsure.push(out.len());
                }
                if close { Kind::Differs } else if p.time > q.time { Kind::NewerA } else { Kind::NewerB }
            }
            (Some(_), None) => Kind::OnlyA,
            _ => Kind::OnlyB,
        };
        if x.is_some_and(|e| e.dir) || y.is_some_and(|e| e.dir) {
            tops.insert(k.clone());
        }
        let shown = if kind == Kind::NewerB { y } else { x }.or(y).unwrap();
        out.push(Diff {
            rel: shown.rel.clone(),
            kind,
            dir: shown.dir,
            a: x.map(|e| pack(e, &ta.all)),
            b: y.map(|e| pack(e, &tb.all)),
            time: crate::files::ms(shown.time as i64),
        });
    }
    // Same size but another date: only the contents can tell.
    let next = AtomicUsize::new(0);
    let equal = Mutex::new(HashSet::new());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let Some(&i) = unsure.get(next.fetch_add(1, SeqCst)) {
                    if same_contents(&a.join(&out[i].rel), &b.join(&out[i].rel)) {
                        equal.lock().unwrap().insert(i);
                    }
                }
            });
        }
    });
    let equal = equal.into_inner().unwrap();
    same += equal.len();
    let diffs = out.into_iter().enumerate().filter(|(i, _)| !equal.contains(i)).map(|x| x.1).collect();
    Ok(Compared { diffs, same, left_out, bin_a: has_bin(a), bin_b: has_bin(b) })
}

#[tauri::command(async)]
pub fn compare(a: PathBuf, b: PathBuf) -> Res<Compared> {
    diff(&a, &b)
}

type Was = Option<(u64, String)>;
/// Same as when the comparison was made.
fn unchanged(p: &Path, was: &Was) -> bool {
    match (std::fs::symlink_metadata(p), was) {
        (Err(e), None) => e.kind() == std::io::ErrorKind::NotFound,
        (Ok(m), Some(w)) => m.is_dir() || (m.file_size() == w.0 && m.last_write_time().to_string() == w.1),
        _ => false,
    }
}

struct Copy {
    from: PathBuf,
    to: PathBuf,
    /// What the target looked like before, to notice changes made meanwhile.
    was: Was,
}

/// Writes under another name first, so a file is never left half written.
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut part = to.as_os_str().to_owned();
    part.push(".glide-part");
    let part = PathBuf::from(part);
    let r = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

/// What has to be copied, and what has to go, for `mode`: update, mirror or both.
fn plan(a: &Path, b: &Path, mode: &str, diffs: Vec<Diff>) -> (Vec<Copy>, Vec<(PathBuf, Was)>) {
    let (mut copies, mut removed) = (Vec::new(), Vec::new());
    for d in diffs {
        let (pa, pb) = (a.join(&d.rel), b.join(&d.rel));
        let to_b = match (mode, d.kind) {
            ("update" | "both", Kind::OnlyA | Kind::NewerA) => true,
            ("both", Kind::OnlyB | Kind::NewerB) => false,
            ("mirror", Kind::OnlyB) => {
                removed.push((pb, d.b));
                continue;
            }
            ("mirror", _) => true,
            _ => continue,
        };
        copies.push(if to_b { Copy { from: pa, to: pb, was: d.b } } else { Copy { from: pb, to: pa, was: d.a } });
    }
    (copies, removed)
}

/// Does the work and returns the steps that undo it.
fn carry_out(job: &Job, mut copies: Vec<Copy>, mut removed: Vec<(PathBuf, Was)>) -> Vec<Undo> {
    let mut steps = Vec::new();
    let check = |p: &Path, was: &Was| {
        let ok = unchanged(p, was);
        if !ok {
            job.report(p, "Changed since the comparison, so it was left alone");
        }
        ok
    };
    copies.retain(|c| check(&c.to, &c.was));
    removed.retain(|(p, was)| check(p, was));

    // Whatever is replaced or removed goes to the Recycle Bin, where there is one.
    let old: Vec<PathBuf> = copies.iter().filter(|c| c.was.is_some()).map(|c| c.to.clone()).chain(removed.iter().map(|r| r.0.clone())).collect();
    let (binned, plain): (Vec<_>, Vec<_>) = old.into_iter().partition(|p| has_bin(p));
    if !binned.is_empty() {
        let out = ops::Binned::default();
        let bin = ops::recycle(binned, out.clone());
        while !matches!(bin.state(), State::Done | State::Cancelled) {
            job.step(0, &bin.snapshot().current);
            if job.stopping() {
                bin.cancel();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for (p, why, _) in bin.failures(1000) {
            job.report(Path::new(&p), &why);
        }
        if !out.lock().unwrap().is_empty() {
            steps.push(Undo::Recycle(out));
        }
        // Anything the bin refused stays as it is.
        copies.retain(|c| c.was.is_none() || !has_bin(&c.to) || c.to.symlink_metadata().is_err());
    }
    let plain: HashSet<PathBuf> = plain.into_iter().collect();
    for (p, _) in &removed {
        if job.stopping() {
            break;
        }
        if plain.contains(p) {
            let r = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            if let Err(e) = r {
                job.report(p, &e.to_string());
            }
        }
        job.step(1, &p.file_name().unwrap_or_default().to_string_lossy());
    }

    // New folders around copied files count as made too, so undo takes them away.
    let mut made: Vec<PathBuf> = Vec::new();
    for c in &copies {
        let mut top = c.to.as_path();
        while let Some(p) = top.parent().filter(|p| !p.exists()) {
            top = p;
        }
        made.push(top.to_path_buf());
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(c) = copies.get(next.fetch_add(1, SeqCst)) {
                    if job.stopping() {
                        return;
                    }
                    if c.to.exists() && c.to.is_dir() != c.from.is_dir() {
                        job.report(&c.to, "A folder and a file share this name, so it was left alone");
                        continue;
                    }
                    let mut stack = vec![(c.from.clone(), c.to.clone())];
                    while let Some((from, to)) = stack.pop() {
                        if job.stopping() {
                            break;
                        }
                        if !from.is_dir() {
                            if let Err(e) = put(&from, &to) {
                                job.report(&to, &e.to_string());
                            }
                            continue;
                        }
                        if let Err(e) = std::fs::create_dir_all(&to) {
                            job.report(&to, &e.to_string());
                            continue;
                        }
                        match std::fs::read_dir(&from) {
                            Ok(l) => stack.extend(l.flatten().filter(|e| !e.file_type().is_ok_and(|t| t.is_symlink())).map(|e| (e.path(), to.join(e.file_name())))),
                            Err(e) => job.report(&from, &e.to_string()),
                        }
                    }
                    job.step(1, &c.to.file_name().unwrap_or_default().to_string_lossy());
                }
            });
        }
    });
    made.sort();
    made.dedup();
    // Files replaced on drives without a bin can't be brought back, so they aren't taken away either.
    made.retain(|p| p.exists() && !plain.contains(p));
    if !made.is_empty() {
        steps.push(Undo::Create(made));
    }
    steps
}

/// Carries out what was shown.
#[tauri::command(async)]
pub fn sync_run(app: AppHandle, a: PathBuf, b: PathBuf, mode: String, diffs: Vec<Diff>) -> Res<()> {
    let (copies, removed) = plan(&a, &b, &mode, diffs);
    if copies.is_empty() && removed.is_empty() {
        return Err("Nothing needs to change".into());
    }
    let title = format!("sync of {} and {}", crate::name_of(std::slice::from_ref(&a)), crate::name_of(std::slice::from_ref(&b)));
    let h = app.clone();
    let job = Job::custom(Op::Archive, (copies.len() + removed.len()) as u64, move |job| {
        let steps = carry_out(job, copies, removed);
        if !steps.is_empty() {
            remember(&h, Undo::Many(steps));
        }
    });
    track(&app, job, title, b);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: PathBuf, t: &str, age: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, t).unwrap();
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(at).unwrap();
    }
    fn sample(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("glide-{name}-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        write(a.join("same.txt"), "x", 50);
        write(b.join("same.txt"), "x", 50);
        write(a.join("moved date.txt"), "equal", 10);
        write(b.join("Moved Date.txt"), "equal", 90);
        write(a.join("new a.txt"), "12", 10);
        write(b.join("new a.txt"), "1", 90);
        write(a.join("d\\new b.txt"), "ab", 90);
        write(b.join("d\\new b.txt"), "cd", 10);
        write(a.join("only\\x\\1.txt"), "123", 10);
        write(b.join("extra.txt"), "1", 10);
        (root, a, b)
    }
    fn kinds(a: &Path, b: &Path) -> Vec<(String, Kind)> {
        diff(a, b).unwrap().diffs.into_iter().map(|d| (d.rel, d.kind)).collect()
    }

    #[test]
    fn compares() {
        let (root, a, b) = sample("cmp");
        let c = diff(&a, &b).unwrap();
        let got: Vec<_> = c.diffs.iter().map(|d| (d.rel.as_str(), d.kind)).collect();
        assert_eq!(got, [("d\\new b.txt", Kind::NewerB), ("extra.txt", Kind::OnlyB), ("new a.txt", Kind::NewerA), ("only", Kind::OnlyA)]);
        assert_eq!(c.same, 2);
        assert_eq!(c.diffs[3].a.as_ref().unwrap().0, 3);
        assert!(diff(&a, &a.join("d")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plans_each_way() {
        let (root, a, b) = sample("plan");
        let all = || diff(&a, &b).unwrap().diffs;
        let (c, r) = plan(&a, &b, "update", all());
        assert_eq!((c.len(), r.len()), (2, 0));
        assert!(c.iter().all(|c| c.to.starts_with(&b)));
        let (c, r) = plan(&a, &b, "mirror", all());
        assert_eq!((c.len(), r.len()), (3, 1));
        let (c, r) = plan(&a, &b, "both", all());
        assert_eq!((c.len(), r.len()), (4, 0));
        // A target that changed after the comparison is never touched.
        let d = all();
        std::fs::write(b.join("new a.txt"), "edited since").unwrap();
        let job = Job::custom(Op::Archive, 1, |_| {});
        let (c, r) = plan(&a, &b, "update", d);
        carry_out(&job, c, r);
        assert_eq!(std::fs::read_to_string(b.join("new a.txt")).unwrap(), "edited since");
        assert_eq!(std::fs::read_to_string(b.join("only\\x\\1.txt")).unwrap(), "123");
        assert_eq!(kinds(&a, &b).len(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }
}
