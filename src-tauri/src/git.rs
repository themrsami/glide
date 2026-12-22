//! Git: what changed in a folder, and by how much. Also folders that a project
//! can make again, such as node_modules. Glide only reads; it never commits.
use crate::{tools, App};
use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;
const NO_WINDOW: u32 = 0x0800_0000;
const MOST: usize = 5000;

#[derive(Serialize, Default, Debug)]
pub struct State {
    root: PathBuf,
    branch: String,
    ahead: u32,
    behind: u32,
    /// Full path and M, N, D, R or ! for a conflict. New folders end in a backslash.
    files: Vec<(String, char)>,
    /// Why there are no files, if Git could not be asked.
    note: &'static str,
}

fn top(p: &Path) -> Option<&Path> {
    p.ancestors().find(|a| a.join(".git").exists())
}

/// The folder with Git's own files. For worktrees and submodules, .git is a file that names it.
fn inner(root: &Path) -> PathBuf {
    let g = root.join(".git");
    match std::fs::read_to_string(&g) {
        Ok(s) => root.join(s.trim().trim_start_matches("gitdir:").trim()),
        Err(_) => g,
    }
}

/// A repository's own settings can name programs that Git runs while it looks at
/// files. A folder that was only downloaded must not be able to start anything.
fn runs_programs(root: &Path) -> bool {
    let g = inner(root);
    let common = std::fs::read_to_string(g.join("commondir")).map_or(g.clone(), |c| g.join(c.trim()));
    [g.join("config.worktree"), g.join("config"), common.join("config"), common.join("config.worktree")].iter().any(|f| {
        let Ok(b) = std::fs::read(f) else { return false };
        let t = String::from_utf8_lossy(&b).to_lowercase();
        t.lines().any(|l| l.split('[').skip(1).any(|s| ["filter", "include"].iter().any(|x| s.trim_start().starts_with(x))))
    })
}

fn git(root: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.quotepath=false", "-c", "core.hooksPath=NUL"])
        .args(args)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .creation_flags(NO_WINDOW)
        .output()
}

fn head(root: &Path) -> String {
    let h = std::fs::read_to_string(inner(root).join("HEAD")).unwrap_or_default();
    h.trim().strip_prefix("ref: refs/heads/").map_or_else(|| h.chars().take(7).collect(), str::to_string)
}

/// Reads `git status --porcelain=v2 --branch -z`.
fn read(root: &Path, out: &str) -> State {
    let mut s = State { root: root.to_path_buf(), ..Default::default() };
    let mut parts = out.split('\0');
    while let Some(l) = parts.next() {
        let mut add = |rel: &str, c: char| s.files.push((root.join(rel.replace('/', "\\")).display().to_string(), c));
        let after = |n: usize| l.splitn(n + 1, ' ').nth(n).unwrap_or_default();
        match l.as_bytes().first() {
            Some(b'#') => {
                if let Some(b) = l.strip_prefix("# branch.head ") {
                    s.branch = b.to_string();
                } else if let Some((a, b)) = l.strip_prefix("# branch.ab +").and_then(|x| x.split_once(" -")) {
                    (s.ahead, s.behind) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
                }
            }
            Some(b'1') => {
                let xy = &l[2..4];
                add(after(8), if xy.contains('D') { 'D' } else if xy.contains('A') { 'N' } else { 'M' });
            }
            Some(b'2') => {
                add(after(9), 'R');
                parts.next();
            }
            Some(b'u') => add(after(10), '!'),
            Some(b'?') => add(&l[2..], 'N'),
            _ => {}
        }
    }
    s.files.truncate(MOST);
    s
}

/// `None` outside a repository.
#[tauri::command(async)]
pub fn git_state(path: PathBuf) -> Option<State> {
    let root = top(&path)?;
    let bare = |note| Some(State { root: root.to_path_buf(), branch: head(root), note, ..Default::default() });
    if runs_programs(root) {
        return bare("This repository's settings start other programs, so Glide doesn't look for changes in it");
    }
    match git(root, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal", "--ignore-submodules=dirty"]) {
        Ok(o) if o.status.success() => {
            let mut s = read(root, &String::from_utf8_lossy(&o.stdout));
            if s.branch.starts_with('(') {
                s.branch = head(root);
            }
            Some(s)
        }
        Ok(_) => bare("Git can't read this repository. It may belong to another user of this PC"),
        Err(_) => bare("Git isn't installed, so changes can't be shown"),
    }
}

/// Size and date of files, zeros for those that are gone.
#[tauri::command(async)]
pub fn stat(paths: Vec<PathBuf>) -> Vec<(u64, i64)> {
    use std::os::windows::fs::MetadataExt;
    paths.iter().map(|p| p.symlink_metadata().map_or((0, 0), |m| (m.file_size(), crate::files::ms(m.last_write_time() as i64)))).collect()
}

/// What changed in one file since the last commit, as Git writes it.
#[tauri::command(async)]
pub fn git_diff(path: PathBuf) -> Res<String> {
    let root = top(&path).ok_or("This file isn't in a Git repository")?;
    if runs_programs(root) {
        return Err("This repository's settings start other programs, so Glide doesn't read changes in it".into());
    }
    let rel = path.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
    // Taken as a name, even if it holds * or starts with a colon.
    let name = format!(":(literal,top){rel}");
    let show = ["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--find-renames"];
    let ask = |more: &[&str]| git(root, &[&show[..], more].concat()).map_err(|_| "Git isn't installed".to_string());
    let mut o = ask(&["HEAD", "--", &name])?;
    if !o.status.success() {
        // Before the first commit there is nothing to compare with but the staged files.
        o = ask(&["--cached", "--", &name])?;
    }
    if o.stdout.is_empty() && path.is_file() {
        // Git does not know this file yet. Exit code 1 only says that they differ.
        o = ask(&["--no-index", "--", "/dev/null", &path.to_string_lossy()])?;
    }
    let cut = o.stdout.len().min(3 << 20);
    Ok(String::from_utf8_lossy(&o.stdout[..cut]).into_owned())
}

/* Folders that can be made again */

const LOCKS: [&str; 6] = [".git", "pnpm-lock.yaml", "package-lock.json", "yarn.lock", "bun.lock", "bun.lockb"];

/// Whether `d` is the output of a project rather than something a person made.
fn made(d: &Path) -> bool {
    let Some(up) = d.parent() else { return false };
    let low = d.to_string_lossy().to_lowercase();
    // Installed programs carry such folders too, and need them.
    if low.split('\\').rev().skip(1).any(|p| p.starts_with('.') || matches!(p, "appdata" | "program files" | "program files (x86)" | "programdata" | "windows" | "resources" | "extensions" | "$recycle.bin")) {
        return false;
    }
    let has = |f: &str| up.join(f).exists();
    let source = || up.ancestors().take(5).any(|a| LOCKS.iter().any(|l| a.join(l).exists()));
    let left_out = || top(up).is_some_and(|r| !runs_programs(r) && git(r, &["check-ignore", "-q", "--", &d.to_string_lossy()]).is_ok_and(|o| o.status.success()));
    match low.rsplit('\\').next().unwrap_or_default() {
        "node_modules" => has("package.json") && source(),
        "target" => d.join("CACHEDIR.TAG").exists() && has("Cargo.toml") || has("pom.xml"),
        ".next" | ".nuxt" | ".turbo" | ".svelte-kit" | ".parcel-cache" => has("package.json"),
        ".venv" | "venv" => d.join("pyvenv.cfg").exists() && ["requirements.txt", "pyproject.toml", "Pipfile"].iter().any(|f| has(f)),
        // These names are also used for things people wrote, so Git must be leaving them out.
        "dist" | "build" | "out" => ["package.json", "build.gradle", "build.gradle.kts", "CMakeLists.txt", "pyproject.toml"].iter().any(|f| has(f)) && left_out(),
        "bin" | "obj" => std::fs::read_dir(up).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "csproj")) && left_out(),
        _ => false,
    }
}

/// When somebody last worked on the project: the newest file near its top.
fn used(project: &Path, depth: u8) -> SystemTime {
    let mut t = SystemTime::UNIX_EPOCH;
    for e in std::fs::read_dir(project).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let Ok(m) = e.metadata() else { continue };
        if m.is_file() {
            t = t.max(m.modified().unwrap_or(t));
        } else if depth > 0 && m.is_dir() && !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target" | "dist" | "build" | "out" | "venv" | "bin" | "obj") {
            t = t.max(used(&e.path(), depth - 1));
        }
    }
    t
}

#[tauri::command(async)]
pub fn build_folders(app: AppHandle, scope: String) -> Res<tools::Rows> {
    const NAMES: &str = "node_modules target .next .nuxt .turbo .svelte-kit .parcel-cache .venv venv dist build out bin obj";
    let ix = &app.state::<App>().index;
    let all = ix.dirs_named(&scope, |n| NAMES.split(' ').any(|x| x.as_bytes() == n)).ok_or("This drive isn't indexed, so it can't be searched for these folders")?;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(p) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) {
                    let d = PathBuf::from(p);
                    if d.is_dir() && made(&d) {
                        let size = ix.folder_size(p).map_or(0, |x| x.0);
                        if size > 1 << 20 {
                            found.lock().unwrap().push((size, used(d.parent().unwrap(), 3), d));
                        }
                    }
                }
            });
        }
    });
    let mut v = found.into_inner().unwrap();
    let inside: std::collections::HashSet<PathBuf> = v.iter().map(|x| x.2.clone()).collect();
    v.retain(|x| !x.2.ancestors().skip(1).any(|a| inside.contains(a)));
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    Ok(tools::Rows {
        paths: v.iter().map(|x| x.2.display().to_string()).collect(),
        sizes: v.iter().map(|x| x.0).collect(),
        times: v.iter().map(|x| x.1.duration_since(SystemTime::UNIX_EPOCH).unwrap_or(Duration::ZERO).as_millis() as i64).collect(),
        flags: vec![1; v.len()],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_state() {
        let out = "# branch.oid 1234\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 aaaa bbbb src/with space.rs\0\
            1 A. N... 000000 100644 100644 aaaa bbbb new.txt\0\
            1 .D N... 100644 100644 000000 aaaa bbbb gone.txt\0\
            2 R. N... 100644 100644 100644 aaaa bbbb R100 to.txt\0from.txt\0\
            u UU N... 100644 100644 100644 100644 aaaa bbbb cccc both.txt\0? fresh/\0";
        let s = read(Path::new("C:\\p"), out);
        assert_eq!((s.branch.as_str(), s.ahead, s.behind), ("main", 2, 1));
        let f: Vec<(&str, char)> = s.files.iter().map(|f| (f.0.as_str(), f.1)).collect();
        assert_eq!(f, [("C:\\p\\src\\with space.rs", 'M'), ("C:\\p\\new.txt", 'N'), ("C:\\p\\gone.txt", 'D'), ("C:\\p\\to.txt", 'R'), ("C:\\p\\both.txt", '!'), ("C:\\p\\fresh\\", 'N')]);
    }

    #[test]
    fn looks_at_a_real_one() {
        let d = std::env::temp_dir().join(format!("glide-git-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let run = |a: &[&str]| assert!(git(&d, &[&["-c", "user.name=t", "-c", "user.email=t@t"], a].concat()).unwrap().status.success(), "{a:?}");
        run(&["init", "-q", "-b", "trunk"]);
        std::fs::write(d.join("sub\\a [1].txt"), "one\ntwo\n").unwrap();
        assert_eq!(git_state(d.join("sub")).unwrap().branch, "trunk");
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "x"]);
        std::fs::write(d.join("sub\\a [1].txt"), "one\nthree\n").unwrap();
        std::fs::write(d.join("new.txt"), "hello\n").unwrap();
        let s = git_state(d.join("sub")).unwrap();
        assert_eq!(s.files.len(), 2, "{s:?}");
        let t = git_diff(d.join("sub\\a [1].txt")).unwrap();
        assert!(t.contains("-two") && t.contains("+three") && !t.contains(" one\n+one"), "{t}");
        assert!(git_diff(d.join("new.txt")).unwrap().contains("+hello"));

        // Settings that would start a program: only the branch is read.
        let mark = d.join("ran");
        run(&["config", "filter.x.clean", &format!("touch '{}'", mark.to_string_lossy().replace('\\', "/"))]);
        std::fs::write(d.join(".gitattributes"), "* filter=x\n").unwrap();
        std::fs::write(d.join("new.txt"), "hello again\n").unwrap();
        let s = git_state(d.clone()).unwrap();
        assert!(s.files.is_empty() && !s.note.is_empty() && s.branch == "trunk" && !mark.exists());
        assert!(git_diff(d.join("new.txt")).is_err());

        // Made by the project, or written by a person.
        let p = d.join("app");
        for f in ["node_modules", "dist", "resources\\app\\node_modules"] {
            std::fs::create_dir_all(p.join(f)).unwrap();
        }
        std::fs::write(p.join("package.json"), "{}").unwrap();
        std::fs::write(p.join("resources\\app\\package.json"), "{}").unwrap();
        assert!(!made(&p.join("dist")));
        let tmp = d.to_string_lossy().to_lowercase().contains("appdata");
        assert_eq!(made(&p.join("node_modules")), !tmp);
        assert!(!made(&p.join("resources\\app\\node_modules")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
