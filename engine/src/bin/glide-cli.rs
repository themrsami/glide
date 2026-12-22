//! glide-cli SRC DEST_DIR [--threads N] [--move]
//! glide-cli --delete PATH
//! glide-cli --search WORDS...
use glide_engine::*;
use std::path::{Path, PathBuf};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().is_some_and(|x| x == "--search") {
        let ix = index::Index::new();
        let t = std::time::Instant::now();
        ix.sync_drives();
        while ix.scanning() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        println!("indexed {} items in {:.2?}", ix.len(), t.elapsed());
        for q in &a[1..] {
            let t = std::time::Instant::now();
            let (hits, total) = ix.search(q, None, 200);
            println!("{q:?}: {total} matches in {:.2?}", t.elapsed());
            for h in hits.iter().take(3) {
                println!("    {}", h.path);
            }
        }
        return;
    }
    if a.len() == 2 && a[0] == "--delete" {
        return finish(Job::delete(&[PathBuf::from(&a[1])]));
    }
    if a.len() < 2 {
        eprintln!("usage: glide-cli SRC DEST_DIR [--threads N] [--move]");
        std::process::exit(2);
    }
    let has = |f: &str| a.iter().any(|x| x == f);
    let num = |f: &str| a.iter().position(|x| x == f).and_then(|i| a.get(i + 1)?.parse::<u64>().ok());
    let o = Options {
        op: if has("--move") { Op::Move } else { Op::Copy },
        policy: Policy::Skip,
        threads: num("--threads").map(|n| n as usize),
        ..Default::default()
    };
    match Job::start(&[PathBuf::from(&a[0])], Path::new(&a[1]), o) {
        Ok(j) => finish(j),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

fn finish(j: std::sync::Arc<Job>) {
    j.wait();
    let s = j.snapshot();
    println!(
        "{:.3}s files={}/{} bytes={}/{} failed={} skipped={}",
        s.elapsed.as_secs_f64(), s.done_files, s.total_files, s.done_bytes, s.total_bytes, s.failed, s.skipped
    );
    for (p, m, _) in j.failures(10) {
        eprintln!("{p}: {m}");
    }
}
