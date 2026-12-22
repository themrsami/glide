//! What Ask AI can do: look at files, change them, run commands. Everything
//! outside the open folder, every command and files that hold secrets need the
//! user's word first, and every change made here can be taken back.
use crate::ai::{config, Chat};
use crate::files::{err, Res};
use crate::{code, edit, find, media, ops};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub fn tools() -> Vec<(&'static str, &'static str, Value)> {
    let s = |d: &str| json!({ "type": "string", "description": d });
    let n = |d: &str| json!({ "type": "integer", "description": d });
    let o = |p: Value, r: &[&str]| json!({ "type": "object", "properties": p, "required": r, "additionalProperties": false });
    vec![
        ("list_folder", "Lists a folder with sizes and dates. With depth above 1 it goes into subfolders, leaving out folders such as node_modules and .git.", o(json!({ "path": s("Folder; '.' is the open one"), "depth": n("1 to 6, default 1") }), &["path"])),
        ("find_files", "Finds files and folders by name below a folder. The pattern may hold * and ?; without them it matches any part of the name.", o(json!({ "pattern": s("For example *.pdf or invoice"), "path": s("Folder to search, default the open one") }), &["pattern"])),
        ("search_text", "Finds text inside files below a folder, also in PDF and Office files, and gives path, line number and line.", o(json!({ "query": s("Text to find, upper and lower case are the same"), "path": s("Folder or file, default the open folder"), "regex": { "type": "boolean", "description": "The query is a regular expression" } }), &["query"])),
        ("read_file", "Reads a file: text and code with its exact contents, the words of PDF, Word, Excel and PowerPoint files, and the text seen in pictures. Long files come in parts.", o(json!({ "path": s("File"), "start_line": n("First line, default 1"), "lines": n("How many lines, default 800") }), &["path"])),
        ("write_file", "Creates a text file or replaces its whole contents. Missing folders are made.", o(json!({ "path": s("File"), "content": s("The complete new contents") }), &["path", "content"])),
        ("edit_file", "Replaces text in a text file. old_text must be in the file exactly once, unless all is true.", o(json!({ "path": s("File"), "old_text": s("Exact text to replace, with enough around it to be unique"), "new_text": s("What to put in its place"), "all": { "type": "boolean", "description": "Replace every occurrence" } }), &["path", "old_text", "new_text"])),
        ("make_folder", "Makes a folder, with the ones above it if needed.", o(json!({ "path": s("Folder") }), &["path"])),
        ("move_items", "Moves or renames files and folders. Never replaces anything that exists.", o(json!({ "items": { "type": "array", "items": o(json!({ "from": s("Path now"), "to": s("Full new path with the name") }), &["from", "to"]) } }), &["items"])),
        ("copy_item", "Copies a file or folder to a path that is still free.", o(json!({ "from": s("Source"), "to": s("Full new path with the name") }), &["from", "to"])),
        ("delete_items", "Moves files and folders to the Recycle Bin.", o(json!({ "paths": { "type": "array", "items": s("File or folder") } }), &["paths"])),
        ("run_command", "Runs a Windows PowerShell command in the open folder and gives its output. The user is asked first. No window and no input are available to it.", o(json!({ "command": s("The command"), "why": s("What it does, in one short sentence for the user, in the user's language"), "timeout_seconds": n("Default 120, at most 900") }), &["command", "why"])),
    ]
}

/// How a step is taken back.
pub enum Back {
    /// `made` holds the folders that had to be made for it.
    Write { path: PathBuf, before: Option<Vec<u8>>, after: [u8; 32], made: Vec<PathBuf> },
    Moved(Vec<(PathBuf, PathBuf)>, Vec<PathBuf>),
    Made(PathBuf),
    Bin(ops::Binned),
}
impl Back {
    /// In words, so the model learns what the user took back.
    pub fn about(&self) -> String {
        match self {
            Back::Write { path, .. } => format!("the change to {}", path.display()),
            Back::Moved(v, _) => format!("moving {} and {} more", v[0].0.display(), v.len() - 1),
            Back::Made(p) => format!("making {}", p.display()),
            Back::Bin(l) => format!("deleting {} items", l.lock().unwrap().len()),
        }
    }
    pub fn run(&self) -> Res<()> {
        match self {
            Back::Write { path, before, after, made } => {
                let now = std::fs::read(path).map_err(err)?;
                if blake3::hash(&now).as_bytes() != after {
                    return Err("The file was changed since, so it was left as it is".into());
                }
                match before {
                    Some(b) => edit::replace(path, b)?,
                    None => bin(path)?,
                }
                clear(made);
            }
            Back::Made(p) => bin(p)?,
            Back::Moved(v, made) => {
                let low = |p: &Path| p.to_string_lossy().to_lowercase();
                if let Some((from, _)) = v.iter().find(|(from, to)| to.symlink_metadata().is_err() || (from.symlink_metadata().is_ok() && low(from) != low(to))) {
                    return Err(format!("{} can't go back: it was moved again or its old place is taken", from.file_name().unwrap_or_default().to_string_lossy()));
                }
                for (from, to) in v.iter().rev() {
                    if let Some(d) = from.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    std::fs::rename(to, from).map_err(err)?;
                }
                clear(made);
            }
            Back::Bin(out) => {
                let l = out.lock().unwrap().clone();
                let bad = ops::restore(&l);
                if !bad.is_empty() {
                    return Err(format!("{} could not be brought back", bad.len()));
                }
            }
        }
        Ok(())
    }
}
/// Makes a folder and tells which ones were new, the deepest first.
fn make(d: &Path) -> std::io::Result<Vec<PathBuf>> {
    let new = d.ancestors().take_while(|x| !x.exists()).map(Path::to_path_buf).collect();
    std::fs::create_dir_all(d).map(|_| new)
}
/// Takes those folders away again, unless something is in them.
fn clear(made: &[PathBuf]) {
    for d in made {
        let _ = std::fs::remove_dir(d);
    }
}
fn bin(p: &Path) -> Res<()> {
    ops::recycle(vec![p.into()], ops::Binned::default()).wait();
    if p.exists() { Err("It could not be moved to the Recycle Bin".into()) } else { Ok(()) }
}

pub struct Work {
    pub app: AppHandle,
    pub label: String,
    pub id: String,
    pub chat: Arc<Chat>,
    pub turn: u32,
    /// The folder it may use. None on pages that aren't folders.
    pub root: Option<PathBuf>,
}
impl Work {
    pub fn alive(&self) -> bool {
        self.chat.turn.load(SeqCst) == self.turn
    }
    /// Nothing goes on behind a window that was closed.
    pub fn watched(&self) -> bool {
        self.app.get_webview_window(&self.label).is_some_and(|w| w.is_visible().unwrap_or(true))
    }
    pub fn tell(&self, mut v: Value) {
        if self.alive() {
            v["chat"] = json!(self.id);
            let _ = self.app.emit_to(&self.label, "ai", v);
        }
    }
    /// Waits for the user. "always" holds for the rest of the chat.
    fn ask(&self, kind: &str, title: &str, detail: &str) -> Res<()> {
        if self.chat.always.lock().unwrap().contains(kind) {
            return Ok(());
        }
        let (tx, rx) = channel();
        let n = self.chat.next.fetch_add(1, SeqCst) + 1;
        self.chat.asks.lock().unwrap().insert(n, tx);
        self.tell(json!({ "type": "ask", "ask": n, "kind": kind.split(' ').next(), "title": title, "detail": detail }));
        let a = loop {
            match rx.recv_timeout(Duration::from_millis(150)) {
                Ok(a) => break a,
                Err(RecvTimeoutError::Timeout) if self.alive() && self.watched() => continue,
                Err(_) => break "stop".into(),
            }
        };
        self.chat.asks.lock().unwrap().remove(&n);
        match a.as_str() {
            "always" => {
                self.chat.always.lock().unwrap().insert(kind.into());
                Ok(())
            }
            "yes" => Ok(()),
            "stop" => Err("Stopped by the user".into()),
            _ => Err("The user did not allow this. Don't try to do it another way; go on without it or ask.".into()),
        }
    }
    /// The real place a path means, asking first if it is outside the folder.
    fn place(&self, p: &str, change: bool) -> Res<PathBuf> {
        let (p, inside) = resolve(self.root.as_deref(), p)?;
        if !inside && !config().1.outside {
            self.ask(if change { "write" } else { "read" }, if change { "Change something outside this folder?" } else { "Look outside this folder?" }, &p.to_string_lossy())?;
        }
        Ok(p)
    }
    fn secret(&self, p: &Path) -> Res<()> {
        if is_secret(p) {
            self.ask(&format!("secret {}", p.display()), "Show this file to the AI? It may hold passwords or keys", &p.to_string_lossy())?;
        }
        Ok(())
    }
    fn changed(&self, back: Back, mut v: Value) {
        let n = self.chat.next.fetch_add(1, SeqCst) + 1;
        self.chat.changes.lock().unwrap().insert(n, back);
        v["type"] = json!("change");
        v["change"] = json!(n);
        self.tell(v);
    }
}

fn is_secret(p: &Path) -> bool {
    let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    (n.starts_with(".env") && !n.contains("example") && !n.contains("sample"))
        || [".pem", ".key", ".pfx", ".p12", ".kdbx", ".ppk", ".jks"].iter().any(|e| n.ends_with(e))
        || ["id_rsa", "id_ed25519", "id_ecdsa", ".npmrc", ".pypirc", ".netrc", ".git-credentials", "credentials", "credentials.json", "secrets.json", "login data"].contains(&n.as_str())
}
fn resolve(root: Option<&Path>, p: &str) -> Res<(PathBuf, bool)> {
    let p = p.trim().replace('/', "\\");
    if p.starts_with(r"\\?\") || p.starts_with(r"\\.\") || p.char_indices().any(|(i, c)| c == ':' && i != 1) {
        return Err("This path can't be used".into());
    }
    let full = match root {
        _ if Path::new(&p).is_absolute() => PathBuf::from(&p),
        _ if Path::new(&p).has_root() || p.get(1..2) == Some(":") => return Err("Use a full path or one relative to the folder".into()),
        Some(r) => r.join(&p),
        None => return Err("No folder is open. Use a full path".into()),
    };
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let Some(root) = root.filter(|r| low(&out).starts_with(low(r))) else { return Ok((out, false)) };
    // A link inside the folder may lead out of it.
    let there = out.ancestors().find(|a| a.symlink_metadata().is_ok()).unwrap_or(root);
    let inside = match (there.canonicalize(), root.canonicalize()) {
        (Ok(a), Ok(r)) => low(&a).starts_with(low(&r)),
        _ => false,
    };
    Ok((out, inside))
}
const SKIP: [&str; 10] = ["node_modules", ".git", "target", "dist", ".next", "__pycache__", ".venv", "venv", ".svn", "$recycle.bin"];
/// Everything below a folder, nearest first, until `each` says stop.
fn walk(dir: &Path, depth: usize, each: &mut dyn FnMut(&Path, &std::fs::Metadata) -> bool) {
    let mut wait = std::collections::VecDeque::from([(dir.to_path_buf(), 1)]);
    while let Some((d, n)) = wait.pop_front() {
        let mut l: Vec<_> = std::fs::read_dir(&d).into_iter().flatten().flatten().collect();
        l.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
        for e in l {
            // Links are listed but not followed, as they may lead out of the folder.
            let Ok(m) = e.metadata() else { continue };
            if !each(&e.path(), &m) {
                return;
            }
            if m.is_dir() && !m.is_symlink() && n < depth && !SKIP.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()) {
                wait.push_back((e.path(), n + 1));
            }
        }
    }
}
pub fn cut(t: String, most: usize) -> String {
    if t.len() <= most {
        return t;
    }
    let (mut a, mut b) = (most * 2 / 3, t.len() - most / 3);
    while !t.is_char_boundary(a) {
        a -= 1;
    }
    while !t.is_char_boundary(b) {
        b += 1;
    }
    format!("{}\n[... {} characters left out ...]\n{}", &t[..a], b - a, &t[b..])
}
const PICTURE: [&str; 7] = ["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff"];
const NOT_TEXT: [&str; 15] = ["pdf", "docx", "xlsx", "pptx", "doc", "xls", "ppt", "odt", "ods", "zip", "7z", "rar", "exe", "dll", "mp4"];
fn has(p: &Path, l: &[&str]) -> bool {
    p.extension().is_some_and(|e| l.iter().any(|x| e.eq_ignore_ascii_case(x)))
}
/// The words of a file, and how they were got.
fn words(p: &Path) -> Res<(String, &'static str)> {
    if !p.is_file() {
        return Err(if p.is_dir() { "This is a folder" } else { "There is no such file" }.into());
    }
    if has(p, &PICTURE) {
        return media::read_text(p.into()).map(|t| (t, "text seen in the picture"));
    }
    if let Some(t) = find::doc_text(p) {
        return Ok((t, "words only, without the layout"));
    }
    if p.metadata().map_err(err)?.len() > 24 << 20 {
        return Err("This file is too large to read".into());
    }
    code::decode(&std::fs::read(p).map_err(err)?).map(|t| (t.0, "")).ok_or_else(|| "This is not a text file".into())
}
fn arg<'a>(a: &'a Value, k: &str) -> Res<&'a str> {
    a[k].as_str().ok_or_else(|| format!("'{k}' is missing or not text"))
}
pub fn show(p: &Path, root: Option<&Path>) -> String {
    root.and_then(|r| p.strip_prefix(r).ok()).filter(|r| !r.as_os_str().is_empty()).unwrap_or(p).to_string_lossy().into_owned()
}

impl Work {
    pub fn run(&self, name: &str, a: &Value) -> Res<String> {
        let root = self.root.as_deref();
        let at = a["path"].as_str().filter(|s| !s.is_empty()).unwrap_or(".");
        match name {
            "list_folder" => {
                let d = self.place(at, false)?;
                if !d.is_dir() {
                    return Err("There is no such folder".into());
                }
                let mut out = String::new();
                let mut n = 0;
                walk(&d, a["depth"].as_u64().unwrap_or(1).clamp(1, 6) as usize, &mut |p, m| {
                    n += 1;
                    let when = m.modified().map(crate::pack::local_text).unwrap_or_default();
                    let size = if m.is_dir() { "folder".into() } else { format!("{} bytes", m.len()) };
                    out += &format!("{}{}\t{size}\t{when}\n", show(p, Some(&d)), if m.is_dir() { "\\" } else { "" });
                    n < 600 && self.alive()
                });
                Ok(if n == 0 { "The folder is empty".into() } else if n >= 600 { out + "[more items left out]" } else { out })
            }
            "find_files" => {
                let d = self.place(at, false)?;
                let q = arg(a, "pattern")?;
                let r = regex::escape(q);
                let r = if q.contains(['*', '?']) { format!("(?i)^{}$", r.replace(r"\*", ".*").replace(r"\?", ".")) } else { format!("(?i){r}") };
                let r = regex::Regex::new(&r).map_err(|e| e.to_string())?;
                let mut out = Vec::new();
                let t = Instant::now();
                walk(&d, 64, &mut |p, m| {
                    if r.is_match(&p.file_name().unwrap_or_default().to_string_lossy()) {
                        out.push(if m.is_dir() { format!("{}\\", show(p, root)) } else { format!("{}\t{} bytes", show(p, root), m.len()) });
                    }
                    out.len() < 400 && t.elapsed() < Duration::from_secs(20) && self.alive()
                });
                Ok(if out.is_empty() { "Nothing found".into() } else { out.join("\n") })
            }
            "search_text" => {
                let d = self.place(at, false)?;
                let q = arg(a, "query")?;
                let r = regex::RegexBuilder::new(&if a["regex"] == true { q.into() } else { regex::escape(q) }).case_insensitive(true).size_limit(1 << 20).build().map_err(|e| e.to_string())?;
                if d.is_file() {
                    self.secret(&d)?;
                }
                let one = d.is_file();
                let (mut out, mut files, t) = (Vec::new(), 0, Instant::now());
                let mut look = |p: &Path, m: &std::fs::Metadata| {
                    if m.is_file() && m.len() < 12 << 20 && (one || !is_secret(p)) && !has(p, &PICTURE) {
                        files += 1;
                        if let Ok((text, _)) = words(p) {
                            for (n, l) in text.lines().enumerate().filter(|(_, l)| r.is_match(l)).take(if one { 150 } else { 20 }) {
                                out.push(format!("{}:{}: {}", show(p, root), n + 1, l.trim().chars().take(240).collect::<String>()));
                            }
                        }
                    }
                    out.len() < 150 && t.elapsed() < Duration::from_secs(30) && self.alive()
                };
                if one {
                    look(&d, &d.metadata().map_err(err)?);
                } else {
                    walk(&d, 64, &mut look);
                }
                let end = if t.elapsed() >= Duration::from_secs(30) { "\n[stopped after 30 seconds; search a smaller folder for the rest]" } else { "" };
                Ok(if out.is_empty() { format!("Not found in {files} files{end}") } else { out.join("\n") + end })
            }
            "read_file" => {
                let p = self.place(arg(a, "path")?, false)?;
                self.secret(&p)?;
                let (t, how) = words(&p)?;
                let l: Vec<&str> = t.split_inclusive('\n').collect();
                let from = a["start_line"].as_u64().unwrap_or(1).max(1) as usize - 1;
                let many = a["lines"].as_u64().unwrap_or(800).clamp(1, 4000) as usize;
                if from >= l.len() {
                    return Ok(if t.is_empty() { "The file is empty".into() } else { format!("The file has only {} lines", l.len()) });
                }
                let to = (from + many).min(l.len());
                let mut out = cut(l[from..to].concat(), 60_000);
                if !how.is_empty() {
                    out = format!("[{how}]\n{out}");
                }
                if from > 0 || to < l.len() {
                    out += &format!("\n[lines {} to {to} of {}]", from + 1, l.len());
                }
                Ok(out)
            }
            "write_file" => {
                let p = self.place(arg(a, "path")?, true)?;
                self.put(&p, arg(a, "content")?)
            }
            "edit_file" => {
                let p = self.place(arg(a, "path")?, true)?;
                self.secret(&p)?;
                let (old, new) = (arg(a, "old_text")?.replace("\r\n", "\n"), arg(a, "new_text")?.replace("\r\n", "\n"));
                if old.is_empty() {
                    return Err("old_text is empty".into());
                }
                let (t, _) = code::decode(&std::fs::read(&p).map_err(err)?).ok_or("This is not a text file")?;
                let t = t.replace("\r\n", "\n");
                match t.matches(&old).count() {
                    0 => Err("old_text is not in the file. Read the file again and copy the text exactly".into()),
                    n if n > 1 && a["all"] != true => Err(format!("old_text is in the file {n} times. Add more of the text around it, or set all")),
                    _ => self.put(&p, &t.replace(&old, &new)),
                }
            }
            "make_folder" => {
                let p = self.place(arg(a, "path")?, true)?;
                if p.exists() {
                    return Ok("It is already there".into());
                }
                let first = p.ancestors().take_while(|x| !x.exists()).last().unwrap_or(&p).to_path_buf();
                std::fs::create_dir_all(&p).map_err(err)?;
                self.changed(Back::Made(first), json!({ "what": "made", "path": p, "dir": true }));
                Ok("Done".into())
            }
            "move_items" => self.shift(a["items"].as_array().filter(|l| !l.is_empty()).ok_or("'items' is missing")?),
            "copy_item" => {
                let (from, to) = (self.place(arg(a, "from")?, false)?, self.place(arg(a, "to")?, true)?);
                if to.symlink_metadata().is_ok() {
                    return Err("The new name is taken".into());
                }
                if to.starts_with(&from) {
                    return Err("A folder can't be copied into itself".into());
                }
                let first = to.ancestors().take_while(|x| !x.exists()).last().unwrap_or(&to).to_path_buf();
                let r = copy(&from, &to, &|| self.alive());
                if first.exists() {
                    self.changed(Back::Made(first), json!({ "what": "copied", "path": to, "dir": to.is_dir() }));
                }
                r.map(|n| format!("{n} files copied"))
            }
            "delete_items" => {
                let l = a["paths"].as_array().filter(|l| !l.is_empty()).ok_or("'paths' is missing")?;
                let mut v = Vec::new();
                for p in l {
                    let p = self.place(p.as_str().ok_or("'paths' must hold text")?, true)?;
                    if root.is_some_and(|r| r.starts_with(&p)) || p.parent().is_none() {
                        return Err("The open folder itself can't be deleted".into());
                    }
                    if p.symlink_metadata().is_err() {
                        return Err(format!("{} is not there. Nothing was deleted", show(&p, root)));
                    }
                    v.push(p);
                }
                let out = ops::Binned::default();
                ops::recycle(v.clone(), out.clone()).wait();
                let (left, gone): (Vec<_>, Vec<_>) = v.iter().partition(|p| p.symlink_metadata().is_ok());
                let names = |l: &[&PathBuf]| l.iter().take(200).map(|p| show(p, root)).collect::<Vec<_>>();
                let n = gone.len();
                if n > 0 {
                    self.changed(Back::Bin(out), json!({ "what": "deleted", "count": n, "rows": names(&gone) }));
                }
                Ok(if left.is_empty() { format!("{n} moved to the Recycle Bin") } else { format!("{n} moved to the Recycle Bin. Could not be deleted: {}", names(&left).join(", ")) })
            }
            "run_command" => {
                let c = arg(a, "command")?;
                let dir = root.ok_or("No folder is open")?;
                self.ask("command", a["why"].as_str().filter(|w| !w.is_empty()).unwrap_or("Run this command?"), c)?;
                command(c, dir, Duration::from_secs(a["timeout_seconds"].as_u64().unwrap_or(120).clamp(1, 900)), &|| self.alive())
            }
            _ => Err("There is no such tool".into()),
        }
    }
    fn shift(&self, l: &[Value]) -> Res<String> {
        let root = self.root.as_deref();
        let mut plan = Vec::new();
        for i in l {
            let (from, to) = (self.place(arg(i, "from")?, true)?, self.place(arg(i, "to")?, true)?);
            if root.is_some_and(|r| r.starts_with(&from)) {
                return Err("The open folder itself can't be moved".into());
            }
            plan.push((from, to));
        }
        let (mut done, mut bad, mut made) = (Vec::new(), Vec::new(), Vec::new());
        for (from, to) in plan {
            let same = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
            let r = if from.symlink_metadata().is_err() {
                Err("it is not there".to_string())
            } else if to.symlink_metadata().is_ok() && !same {
                Err("the new name is taken".into())
            } else {
                to.parent().map_or(Ok(Vec::new()), make).and_then(|new| { made.splice(0..0, new); std::fs::rename(&from, &to) }).map_err(|e| if e.raw_os_error() == Some(17) { "it is on another drive; copy it and then delete it".into() } else { err(e) })
            };
            match r {
                Ok(()) => done.push((from, to)),
                Err(e) => bad.push(format!("{}: {e}", show(&from, root))),
            }
        }
        let n = done.len();
        if n > 0 {
            let rows: Vec<Value> = done.iter().take(200).map(|(a, b)| json!([show(a, root), show(b, root)])).collect();
            self.changed(Back::Moved(done, made), json!({ "what": "moved", "count": n, "rows": rows }));
        }
        Ok(if bad.is_empty() { format!("{n} moved") } else { format!("{n} moved. Not moved:\n{}", bad.join("\n")) })
    }
    /// Writes text in the encoding and with the line ends the file had.
    fn put(&self, p: &Path, text: &str) -> Res<String> {
        if has(p, &NOT_TEXT) || has(p, &PICTURE) {
            return Err("Only text files can be written".into());
        }
        if p.is_dir() {
            return Err("There is a folder with this name".into());
        }
        let before = p.is_file().then(|| std::fs::read(p)).transpose().map_err(err)?;
        let old = match &before {
            Some(b) => Some(code::decode(b).ok_or("This is not a text file, so it can't be replaced")?),
            None => None,
        };
        let text = text.replace("\r\n", "\n");
        let data = match &old {
            Some((t, enc)) => {
                let t = if t.contains("\r\n") { text.replace('\n', "\r\n") } else { text.clone() };
                code::encode(&t, enc).or_else(|_| code::encode(&t, "UTF-8"))?
            }
            None => text.clone().into_bytes(),
        };
        if before.as_deref() == Some(&data[..]) {
            return Ok("The file already has exactly these contents".into());
        }
        let made = p.parent().map_or(Ok(Vec::new()), make).map_err(err)?;
        edit::replace(p, &data)?;
        let after = *blake3::hash(&data).as_bytes();
        let old = old.map(|o| o.0.replace("\r\n", "\n"));
        let small = text.len() + old.as_ref().map_or(0, String::len) < 400_000;
        let what = if old.is_some() { "changed" } else { "written" };
        self.changed(Back::Write { path: p.into(), before, after, made }, json!({ "what": what, "path": p, "before": if small { old } else { None }, "after": small.then_some(text) }));
        Ok("Saved".into())
    }
}
fn copy(from: &Path, to: &Path, alive: &dyn Fn() -> bool) -> Res<usize> {
    if !alive() {
        return Err("Stopped by the user".into());
    }
    let m = from.symlink_metadata().map_err(err)?;
    if m.is_symlink() {
        // Links could lead outside the folder, so they are left out.
        return Ok(0);
    }
    if m.is_dir() {
        std::fs::create_dir_all(to).map_err(err)?;
        let mut n = 0;
        for e in std::fs::read_dir(from).map_err(err)? {
            let e = e.map_err(err)?;
            n += copy(&e.path(), &to.join(e.file_name()), alive)?;
        }
        return Ok(n);
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(err)?;
    }
    std::fs::copy(from, to).map_err(err).map(|_| 1)
}

/// Collects what a program prints. The start and the end are kept.
fn drain(mut r: impl Read + Send + 'static) -> Arc<Mutex<Vec<u8>>> {
    let all = Arc::new(Mutex::new(Vec::new()));
    let a = all.clone();
    std::thread::spawn(move || {
        let mut b = [0u8; 8192];
        while let Ok(n @ 1..) = r.read(&mut b) {
            let mut a = a.lock().unwrap();
            if a.len() > 4 << 20 {
                a.drain(100_000..3 << 20);
            }
            a.extend_from_slice(&b[..n]);
        }
    });
    all
}
fn command(c: &str, dir: &Path, most: Duration, alive: &dyn Fn() -> bool) -> Res<String> {
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    use std::process::{Command, Stdio};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::*;
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'\n{c}\nif ($LASTEXITCODE) {{ exit $LASTEXITCODE }}");
    let packed = base64(&script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    if packed.len() > 30_000 {
        return Err("This command is too long. Write it to a .ps1 file and run that".into());
    }
    let mut k = Command::new(exe)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-OutputFormat", "Text", "-EncodedCommand", &packed])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(err)?;
    // Whatever it starts ends together with it.
    let job = unsafe {
        let j = CreateJobObjectW(None, windows::core::PCWSTR::null()).map_err(|e| e.message())?;
        let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(j, JobObjectExtendedLimitInformation, &i as *const _ as *const _, std::mem::size_of_val(&i) as u32);
        let _ = AssignProcessToJobObject(j, HANDLE(k.as_raw_handle()));
        j
    };
    let (o, e) = (drain(k.stdout.take().unwrap()), drain(k.stderr.take().unwrap()));
    let t = Instant::now();
    let end = loop {
        match k.try_wait() {
            Ok(Some(s)) => break Ok(s.code().unwrap_or(-1)),
            Ok(None) if !alive() => break Err("Stopped by the user".to_string()),
            Ok(None) if t.elapsed() > most => break Err(format!("Stopped after {} seconds", most.as_secs())),
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(e) => break Err(err(e)),
        }
    };
    unsafe {
        let _ = TerminateJobObject(job, 1);
        let _ = CloseHandle(job);
    }
    let _ = k.wait();
    // The pipes close once everything has ended; give the readers that moment.
    let t = Instant::now();
    while (Arc::strong_count(&o) > 1 || Arc::strong_count(&e) > 1) && t.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let text = |b: &Mutex<Vec<u8>>, most| cut(String::from_utf8_lossy(&b.lock().unwrap()).trim().to_string(), most);
    let (o, e) = (text(&o, 24_000), text(&e, 8_000));
    let mut out = match &end {
        Ok(c) => format!("Exit code {c}"),
        Err(w) => w.clone(),
    };
    if !o.is_empty() {
        out += &format!("\n{o}");
    }
    if !e.is_empty() {
        out += &format!("\nErrors:\n{e}");
    }
    if end.is_err() { Err(out) } else { Ok(out) }
}
fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let one = |c: &[u8]| {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        (0..4).map(|k| if k > c.len() { '=' } else { A[(n >> (18 - 6 * k) & 63) as usize] as char }).collect::<String>()
    };
    b.chunks(3).map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stays_in_the_folder() {
        let d = std::env::temp_dir().join(format!("glide-ai-{}", std::process::id()));
        let r = d.join("open");
        std::fs::create_dir_all(r.join("sub")).unwrap();
        std::fs::create_dir_all(d.join("open2")).unwrap();
        let inside = |p: &str| resolve(Some(&r), p).map(|x| x.1);
        for p in [".", "a.txt", "sub/new/x.txt", "sub\\..\\b", &r.join("c").to_string_lossy().to_uppercase()] {
            assert_eq!(inside(p), Ok(true), "{p}");
        }
        for p in ["..", "../open2/x", "sub/../../x", "C:\\Windows\\win.ini", "\\\\server\\share\\x"] {
            assert_eq!(inside(p), Ok(false), "{p}");
        }
        for p in [r"\\?\C:\x", r"\\.\PhysicalDrive0", "a.txt:hidden", "C:x", "\\x"] {
            assert!(inside(p).is_err(), "{p}");
        }
        // A junction that leads out.
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(r.join("way")).arg(d.join("open2")).output().unwrap().status.success());
        assert_eq!(inside("way/x.txt"), Ok(false));
        std::fs::remove_dir(r.join("way")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert!(is_secret(Path::new("a/.env.local")) && is_secret(Path::new("x.PEM")) && !is_secret(Path::new(".env.example")));
    }
    #[test]
    fn commands_end() {
        let d = std::env::temp_dir();
        assert_eq!(command("Write-Output 'سلام'; cmd /c exit 3", &d, Duration::from_secs(30), &|| true).unwrap(), "Exit code 3\nسلام");
        let t = Instant::now();
        assert!(command("Start-Sleep 60", &d, Duration::from_secs(2), &|| true).unwrap_err().starts_with("Stopped after 2"));
        assert!(t.elapsed() < Duration::from_secs(8));
        assert_eq!((base64(b"ab"), base64(b"a"), base64(b"abc")), ("YWI=".into(), "YQ==".into(), "YWJj".into()));
    }
}
