use glide_engine::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

struct Tmp(PathBuf);
impl Tmp {
    fn new(n: &str) -> Self {
        let p = std::env::temp_dir().join(format!("glide-test-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        // The engine uses full names; the temporary folder can be a short one, like RUNNER~1.
        let full = p.canonicalize().unwrap();
        Tmp(full.to_str().unwrap().trim_start_matches(r"\\?\").into())
    }
    fn p(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
    fn put(&self, s: &str, b: impl AsRef<[u8]>) -> PathBuf {
        let p = self.p(s);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b).unwrap();
        p
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn go(src: &[PathBuf], dst: &Path, op: Op, policy: Policy) -> Snapshot {
    let j = Job::start(src, dst, Options { op, policy, ..Default::default() }).unwrap();
    j.wait();
    j.snapshot()
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 251) as u8).collect()
}

#[test]
fn copies_tree_exactly() {
    let t = Tmp::new("tree");
    let sizes = [0, 1, 4095, 1 << 20, (1 << 20) + 1, 3 << 20, 17 << 20];
    for (i, s) in sizes.iter().enumerate() {
        t.put(&format!("a/d{i}/f.bin"), pattern(*s));
    }
    fs::create_dir_all(t.p("a/empty")).unwrap();
    t.put("a/ünï 文件.txt", "x");
    fs::write(t.p("a/tagged.txt:Zone.Identifier"), "zone").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options().write(true).open(t.p("a/d1/f.bin")).unwrap().set_modified(old).unwrap();

    let s = go(&[t.p("a")], &t.p("out"), Op::Copy, Policy::Ask);
    assert_eq!((s.failed, s.done_files, s.total_files), (0, 9, 9));
    assert_eq!(s.done_bytes, s.total_bytes);
    for (i, n) in sizes.iter().enumerate() {
        assert!(fs::read(t.p(&format!("out/a/d{i}/f.bin"))).unwrap() == pattern(*n), "size {n}");
    }
    assert!(t.p("out/a/empty").is_dir());
    assert!(t.p("out/a/ünï 文件.txt").exists());
    assert_eq!(fs::read(t.p("out/a/tagged.txt:Zone.Identifier")).unwrap(), b"zone");
    assert_eq!(fs::metadata(t.p("out/a/d1/f.bin")).unwrap().modified().unwrap(), old);
}

#[test]
fn clash_policies() {
    for (p, expect) in [(Policy::Skip, "old"), (Policy::Replace, "new"), (Policy::KeepBoth, "old")] {
        let t = Tmp::new(&format!("clash{p:?}"));
        t.put("a/f.txt", "new");
        t.put("a/fresh.txt", "fresh");
        t.put("out/a/f.txt", "old");
        let s = go(&[t.p("a")], &t.p("out"), Op::Copy, p);
        assert_eq!(s.failed, 0);
        assert_eq!(fs::read_to_string(t.p("out/a/f.txt")).unwrap(), expect);
        assert!(t.p("out/a/fresh.txt").exists());
        assert_eq!(t.p("out/a/f (2).txt").exists(), p == Policy::KeepBoth);
    }
}

#[test]
fn replaces_readonly_target() {
    let t = Tmp::new("ro");
    t.put("a/f.txt", "new");
    let d = t.put("out/a/f.txt", "old");
    let mut perm = fs::metadata(&d).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&d, perm).unwrap();
    assert_eq!(go(&[t.p("a")], &t.p("out"), Op::Copy, Policy::Replace).failed, 0);
    assert_eq!(fs::read_to_string(&d).unwrap(), "new");
}

#[test]
fn asks_then_continues() {
    let t = Tmp::new("ask");
    t.put("a/f.txt", "new");
    t.put("a/other.txt", "o");
    t.put("out/a/f.txt", "old");
    let j = Job::start(&[t.p("a")], &t.p("out"), Options::default()).unwrap();
    while j.state() != State::Waiting {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(t.p("out/a/other.txt").exists());
    assert_eq!(j.conflict_names(5), ["f.txt"]);
    j.decide(Policy::Replace);
    j.wait();
    assert_eq!(fs::read_to_string(t.p("out/a/f.txt")).unwrap(), "new");
}

#[test]
fn move_merges_and_keeps_skipped_originals() {
    let t = Tmp::new("move");
    t.put("a/x/1.txt", "1");
    t.put("a/same.txt", "new");
    t.put("out/a/same.txt", "old");
    let s = go(&[t.p("a")], &t.p("out"), Op::Move, Policy::Skip);
    assert_eq!((s.failed, s.skipped), (0, 1));
    assert!(t.p("out/a/x/1.txt").exists() && !t.p("a/x").exists());
    assert_eq!(fs::read_to_string(t.p("a/same.txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(t.p("out/a/same.txt")).unwrap(), "old");
}

#[test]
fn same_folder_makes_a_copy_and_self_nesting_is_refused() {
    let t = Tmp::new("same");
    let f = t.put("f.txt", "x");
    t.put("a/in/q.txt", "x");
    go(&[f.clone()], &t.0, Op::Copy, Policy::Ask);
    go(&[f.clone()], &t.0, Op::Copy, Policy::Ask);
    assert!(t.p("f - Copy.txt").exists() && t.p("f - Copy (2).txt").exists());
    go(&[f.clone()], &t.0, Op::Move, Policy::Replace);
    assert!(f.exists());
    for op in [Op::Copy, Op::Move] {
        let s = go(&[t.p("a")], &t.p("a/in"), op, Policy::Ask);
        assert_eq!(s.failed, 1);
        assert!(t.p("a/in/q.txt").exists() && !t.p("a/in/a").exists());
    }
}

#[test]
fn junctions_are_recreated_not_followed() {
    let t = Tmp::new("junction");
    t.put("target/secret.txt", "x");
    fs::create_dir_all(t.p("a")).unwrap();
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(t.p("a\\link")).arg(t.p("target")).output().unwrap();
    assert!(ok.status.success());
    let s = go(&[t.p("a")], &t.p("out"), Op::Copy, Policy::Ask);
    assert_eq!(s.failed, 0);
    assert!(fs::symlink_metadata(t.p("out/a/link")).unwrap().file_type().is_symlink());
    assert!(t.p("out/a/link/secret.txt").exists());
}

#[test]
fn deletes_without_following_links() {
    let t = Tmp::new("delete");
    let keep = t.put("target/keep.txt", "x");
    let ro = t.put("a/b/ro.txt", "x");
    t.put("a/b/c/d.txt", "x");
    let mut p = fs::metadata(&ro).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(&ro, p).unwrap();
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(t.p("a\\link")).arg(t.p("target")).output().unwrap();
    assert!(ok.status.success());
    let j = Job::delete(&[t.p("a")]);
    j.wait();
    assert_eq!(j.snapshot().failed, 0);
    assert!(!t.p("a").exists() && keep.exists());
    // A link given directly is removed on its own too.
    std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(t.p("l2")).arg(t.p("target")).output().unwrap();
    Job::delete(&[t.p("l2")]).wait();
    assert!(!t.p("l2").exists() && keep.exists());
}

#[test]
fn long_paths_and_cancel_and_failure_retry() {
    let t = Tmp::new("misc");
    let deep = (0..12).map(|_| "a-rather-long-folder-name-here").collect::<Vec<_>>().join("/");
    t.put(&format!("a/{deep}/f.txt"), "deep");
    assert_eq!(go(&[t.p("a")], &t.p("out"), Op::Copy, Policy::Ask).failed, 0);
    assert_eq!(fs::read_to_string(t.p(&format!("out/a/{deep}/f.txt"))).unwrap(), "deep");

    // A locked file is reported, and a retry succeeds once it is released.
    let f = t.put("b/locked.txt", "l");
    use std::os::windows::fs::OpenOptionsExt;
    let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
    let j = Job::start(&[t.p("b")], &t.p("out"), Options::default()).unwrap();
    j.wait();
    assert_eq!(j.snapshot().failed, 1);
    drop(lock);
    assert!(j.retry());
    j.wait();
    assert_eq!((j.snapshot().failed, j.snapshot().done_files), (0, 1));

    // Cancelling leaves no half-written file behind.
    t.put("c/big.bin", vec![7u8; 200 << 20]);
    let j = Job::start(&[t.p("c")], &t.p("out"), Options::default()).unwrap();
    while j.snapshot().done_bytes == 0 {
        std::hint::spin_loop();
    }
    j.cancel();
    j.wait();
    assert!(j.state() == State::Done || !t.p("out/c/big.bin").exists());
}

fn old() -> std::time::SystemTime {
    std::time::SystemTime::now() - Duration::from_secs(86_400)
}

#[test]
fn checks_every_copy() {
    let t = Tmp::new("verify");
    for (i, n) in [0, 1, 4096, 4097, (4 << 20) + 5, 17 << 20].iter().enumerate() {
        t.put(&format!("a/{i}.bin"), pattern(*n));
    }
    let o = Options { verify: true, ..Default::default() };
    let j = Job::start(&[t.p("a")], &t.p("out"), o).unwrap();
    j.wait();
    let s = j.snapshot();
    assert_eq!((s.failed, s.done_files), (0, 6), "{:?}", j.failures(9));
    assert_eq!((s.done_bytes, s.checked_bytes), (s.total_bytes, s.total_bytes));
}

#[test]
fn goes_on_after_a_crash() {
    for op in [Op::Copy, Op::Move] {
        let t = Tmp::new(&format!("resume{op:?}"));
        let big = pattern(20 << 20);
        let put = |p: &str, b: &[u8], time| {
            let f = t.put(p, b);
            fs::File::options().write(true).open(f).unwrap().set_modified(time).unwrap();
        };
        let (o, n) = (old(), std::time::SystemTime::now());
        put("a/done.txt", b"done", o);
        put("a/small.txt", b"small", o);
        put("a/big.bin", &big, o);
        put("a/wait.txt", b"wait", o);
        put("a/edited.txt", b"original", o);
        fs::write(t.p("a/big.bin:Zone.Identifier"), "zone").unwrap();
        let time = fs::metadata(t.p("a/big.bin")).unwrap().modified().unwrap();
        // Arrived, cut off, cut off, not begun, and changed by the person since.
        put("out/a/done.txt", b"done", o);
        put("out/a/small.txt", b"sm", n);
        let mut half = big.clone();
        half[9 << 20..].fill(0);
        put("out/a/big.bin", &half, n);
        put("out/a/edited.txt", b"my own words", n + Duration::from_secs(600));

        let r = Resume { until: now(), open: vec![t.p("out/a/big.bin")], names: vec![] };
        let j = Job::start(&[t.p("a")], &t.p("out"), Options { op, policy: Policy::Skip, resume: Some(r), ..Default::default() }).unwrap();
        j.wait();
        let s = j.snapshot();
        assert_eq!((s.failed, s.skipped, s.done_files), (0, 1, 4), "{:?}", j.failures(9));
        assert_eq!(s.done_bytes, s.total_bytes);
        assert!(fs::read(t.p("out/a/big.bin")).unwrap() == big);
        assert_eq!(fs::read(t.p("out/a/big.bin:Zone.Identifier")).unwrap(), b"zone");
        assert_eq!(fs::metadata(t.p("out/a/big.bin")).unwrap().modified().unwrap(), time);
        for (f, b) in [("done", "done"), ("small", "small"), ("wait", "wait"), ("edited", "my own words")] {
            assert_eq!(fs::read_to_string(t.p(&format!("out/a/{f}.txt"))).unwrap(), b);
        }
        assert!(t.p("a/edited.txt").exists());
        assert_eq!(t.p("a/big.bin").exists(), op == Op::Copy);
    }
}

#[test]
fn goes_on_with_other_names() {
    let t = Tmp::new("resume-names");
    let f = t.put("a/x.txt", "new");
    fs::File::options().write(true).open(&f).unwrap().set_modified(old()).unwrap();
    let time = fs::metadata(&f).unwrap().modified().unwrap();
    let r = || Some(Resume { until: now(), ..Default::default() });
    // Kept beside an older file: not a second time.
    t.put("out/x.txt", "other");
    fs::File::options().write(true).open(t.p("out/x.txt")).unwrap().set_modified(old() - Duration::from_secs(99)).unwrap();
    fs::copy(&f, t.p("out/x (2).txt")).unwrap();
    fs::File::options().write(true).open(t.p("out/x (2).txt")).unwrap().set_modified(time).unwrap();
    let j = Job::start(&[f.clone()], &t.p("out"), Options { policy: Policy::KeepBoth, resume: r(), ..Default::default() }).unwrap();
    j.wait();
    assert_eq!(fs::read_dir(t.p("out")).unwrap().count(), 2);
    assert_eq!(fs::read_to_string(t.p("out/x.txt")).unwrap(), "other");
    // A copy in the same folder keeps the name it had.
    let names = vec![(f.clone(), t.p("a/x - Copy.txt"))];
    fs::copy(&f, t.p("a/x - Copy.txt")).unwrap();
    let j = Job::start(&[f], &t.p("a"), Options { resume: Some(Resume { until: now(), open: vec![], names }), ..Default::default() }).unwrap();
    j.wait();
    assert_eq!(fs::read_dir(t.p("a")).unwrap().count(), 2);
    assert_eq!(j.snapshot().failed, 0);
}

/// A merge into a folder that exists tells which items are new, and files can be answered one by one.
#[test]
fn merge_knows_what_is_new_and_takes_single_answers() {
    let d = std::env::temp_dir().join(format!("glide-merge-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let w = |p: &str, t: &str| {
        let p = d.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    };
    for n in ["a", "b", "c"] {
        w(&format!("in/pack/{n}.txt"), "new one");
        w(&format!("out/pack/{n}.txt"), "old");
    }
    w("in/pack/fresh.txt", "x");
    w("in/pack/sub/deep/x.txt", "x");
    let job = glide_engine::Job::start(&[d.join("in/pack")], &d.join("out"), glide_engine::Options::default()).unwrap();
    while job.state() == glide_engine::State::Running {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(job.state(), glide_engine::State::Waiting);
    let c = job.clashes(10);
    assert_eq!(c.len(), 3);
    assert!(c.iter().all(|c| c.from_size == 7 && c.to_size == 3 && c.from_time > 0));
    let of = |n: &str| c.iter().find(|c| c.from.ends_with(n)).unwrap().from.clone();
    job.decide_each(vec![(of("a.txt"), glide_engine::Policy::Replace), (of("b.txt"), glide_engine::Policy::KeepBoth)], glide_engine::Policy::Skip);
    job.wait();
    let read = |p: &str| std::fs::read_to_string(d.join("out/pack").join(p)).unwrap();
    assert_eq!((read("a.txt").as_str(), read("b.txt").as_str(), read("b (2).txt").as_str(), read("c.txt").as_str()), ("new one", "old", "new one", "old"));
    let mut made: Vec<_> = job.made().into_iter().map(|m| m.1.file_name().unwrap().to_string_lossy().into_owned()).collect();
    made.sort();
    // Not the replaced file, and of the new folder only its top.
    assert_eq!(made, ["b (2).txt", "fresh.txt", "sub"]);
    std::fs::remove_dir_all(&d).unwrap();
}
