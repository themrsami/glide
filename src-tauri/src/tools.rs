//! Previews that need parsing, and the quick tools.
use crate::{begin, ops, remember, thumbs, track, App, Undo};
use glide_engine::{index::Hit, Job, Op};
use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;

/* Spreadsheets */

#[derive(Serialize)]
pub struct Sheet {
    names: Vec<String>,
    rows: Vec<Vec<String>>,
    total: usize,
}

#[tauri::command(async)]
pub fn sheet(path: PathBuf, index: usize) -> Res<Sheet> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut book = open_workbook_auto(&path).map_err(|e| format!("This workbook can't be read: {e}"))?;
    let names = book.sheet_names().to_vec();
    let range = book.worksheet_range_at(index).ok_or("That sheet is missing")?.map_err(|e| e.to_string())?;
    // Keep the sheet's own row and column numbers.
    let (r0, c0) = range.start().unwrap_or((0, 0));
    let text = |d: &Data| match d {
        Data::Empty => String::new(),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
        Data::Float(f) => {
            let s = format!("{f:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        Data::DateTime(t) => t.as_datetime().map_or_else(|| t.to_string(), |t| t.to_string().trim_end_matches(" 00:00:00").to_string()),
        d => d.to_string(),
    };
    let total = range.height() + r0 as usize;
    let mut rows = vec![Vec::new(); (r0 as usize).min(2000)];
    rows.extend(range.rows().take(20_000).map(|r| {
        let mut v = vec![String::new(); (c0 as usize).min(200)];
        v.extend(r.iter().take(200).map(text));
        while v.last().is_some_and(|s| s.is_empty()) {
            v.pop();
        }
        v
    }));
    Ok(Sheet { names, rows, total })
}

const NO_WINDOW: u32 = 0x0800_0000;

/// Names inside an archive, without unpacking it.
#[tauri::command(async)]
pub fn archive_list(path: PathBuf) -> Res<(Vec<String>, bool)> {
    use std::io::{BufRead, BufReader};
    if crate::lock::has_ext(&path, "rar") || crate::pack::locked(&path) {
        let l = crate::pack::pack_list(path).map_err(|e| if e.starts_with("LOCKED|") { "Protected by a password. Double-click the archive to enter it".into() } else { e })?;
        let more = l.len() > 5000;
        return Ok((l.into_iter().take(5000).map(|i| if i.dir { i.name + "\\" } else { i.name }).collect(), more));
    }
    let tar = PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32\\tar.exe");
    let mut c = std::process::Command::new(tar)
        .arg("-tf")
        .arg(&path)
        .creation_flags(NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    let mut more = false;
    for l in BufReader::new(c.stdout.take().unwrap()).split(b'\n') {
        let Ok(l) = l else { break };
        if names.len() == 5000 {
            more = true;
            break;
        }
        names.push(String::from_utf8_lossy(&l).trim_end().to_string());
    }
    let _ = c.kill();
    let _ = c.wait();
    if names.is_empty() { Err("This archive can't be read".into()) } else { Ok((names, more)) }
}

/* Thumbnails ahead of scrolling */

#[tauri::command(async)]
pub fn warm(paths: Vec<String>, size: i32) {
    thumbs::warm(paths, size);
}

/* Finding things */

#[derive(Serialize)]
pub struct Rows {
    pub paths: Vec<String>,
    pub sizes: Vec<u64>,
    pub times: Vec<i64>,
    pub flags: Vec<u8>,
}
/// Details of files that don't come from the index. Missing ones are left out.
pub fn rows_of(paths: Vec<PathBuf>) -> Rows {
    use std::os::windows::fs::MetadataExt;
    let mut r = Rows { paths: vec![], sizes: vec![], times: vec![], flags: vec![] };
    for p in paths {
        let Ok(m) = p.symlink_metadata() else { continue };
        r.paths.push(p.display().to_string());
        r.sizes.push(if m.is_dir() { 0 } else { m.file_size() });
        r.times.push(crate::files::ms(m.last_write_time() as i64));
        r.flags.push(m.is_dir() as u8);
    }
    r
}
fn rows(hits: Vec<Hit>) -> Rows {
    let mut r = Rows { paths: vec![], sizes: vec![], times: vec![], flags: vec![] };
    for h in hits {
        r.paths.push(h.path);
        r.sizes.push(h.size);
        r.times.push(crate::files::ms(h.mtime));
        r.flags.push(h.flags);
    }
    r
}

#[tauri::command(async)]
pub fn largest(app: AppHandle, scope: Option<String>) -> Rows {
    rows(app.state::<App>().index.largest(scope.as_deref(), 300))
}

#[tauri::command(async)]
pub fn recent(app: AppHandle, scopes: Vec<String>) -> Rows {
    let ix = &app.state::<App>().index;
    let mut all: Vec<Hit> = scopes.iter().flat_map(|s| ix.recent(Some(s), 12)).collect();
    all.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));
    all.dedup_by(|a, b| a.path == b.path);
    all.truncate(12);
    rows(all)
}

/// Groups of identical files, biggest waste first.
#[tauri::command(async)]
pub fn duplicates(app: AppHandle, scope: String) -> Res<Vec<(u64, Vec<String>)>> {
    let same_size = app.state::<App>().index.same_size(&scope, 4096).ok_or("This drive isn't indexed, so it can't be searched for copies")?;
    let work = Mutex::new(same_size.into_iter());
    let found = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| loop {
                let Some((size, paths)) = work.lock().unwrap().next() else { return };
                // The first 64 KB rules out most files cheaply.
                for group in split(paths, Some(64 << 10)) {
                    let exact = if size <= 64 << 10 { vec![group] } else { split(group, None) };
                    found.lock().unwrap().extend(exact.into_iter().map(|g| (size, g)));
                }
            });
        }
    });
    let mut v = found.into_inner().unwrap();
    v.sort_by_key(|(s, g)| std::cmp::Reverse(s * (g.len() as u64 - 1)));
    v.truncate(400);
    Ok(v)
}

fn split(paths: Vec<String>, limit: Option<u64>) -> Vec<Vec<String>> {
    let mut by: HashMap<[u8; 32], Vec<String>> = HashMap::new();
    for p in paths.into_iter().filter(|p| !crate::photos::away(Path::new(p))) {
        let Ok(f) = std::fs::File::open(&p) else { continue };
        let mut h = blake3::Hasher::new();
        if h.update_reader(f.take(limit.unwrap_or(u64::MAX))).is_ok() {
            by.entry(*h.finalize().as_bytes()).or_default().push(p);
        }
    }
    by.into_values().filter(|g| g.len() > 1).collect()
}

#[tauri::command(async)]
pub fn checksums(path: PathBuf) -> Res<(String, String)> {
    use md5::Md5;
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let (mut a, mut b) = (Sha256::new(), Md5::new());
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        a.update(&buf[..n]);
        b.update(&buf[..n]);
    }
    let hex = |d: &[u8]| d.iter().map(|x| format!("{x:02x}")).collect::<String>();
    Ok((hex(&a.finalize()), hex(&b.finalize())))
}

/// Programs that have a file open.
#[tauri::command(async)]
pub fn lockers(paths: Vec<PathBuf>) -> Vec<String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::RestartManager::*;
    unsafe {
        let (mut s, mut key) = (0u32, [0u16; 64]);
        if RmStartSession(&mut s, None, PWSTR(key.as_mut_ptr())).is_err() {
            return vec![];
        }
        let z: Vec<_> = paths.iter().map(|p| ops::z(p)).collect();
        let names: Vec<_> = z.iter().map(|p| PCWSTR(p.as_ptr())).collect();
        let mut out = Vec::new();
        if RmRegisterResources(s, Some(&names), None, None).is_ok() {
            let mut info = vec![RM_PROCESS_INFO::default(); 32];
            let (mut need, mut n, mut why) = (0, 32, 0);
            if RmGetList(s, &mut need, &mut n, Some(info.as_mut_ptr()), &mut why).is_ok() {
                for i in &info[..n as usize] {
                    let e = i.strAppName.iter().position(|&c| c == 0).unwrap_or(0);
                    out.push(String::from_utf16_lossy(&i.strAppName[..e]));
                }
            }
        }
        let _ = RmEndSession(s);
        out.sort();
        out.dedup();
        out
    }
}

/* Changing files */

/// A name in `dir` like that of `p` that is not taken yet.
pub fn free_like(dir: &Path, p: &Path) -> PathBuf {
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() && !p.is_dir() => free(dir, a, &format!(".{b}")),
        _ => free(dir, &name, ""),
    }
}
pub fn free(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    (1..).map(|i| dir.join(if i == 1 { format!("{stem}{ext}") } else { format!("{stem} ({i}){ext}") })).find(|p| !p.exists()).unwrap()
}

/// Writes resized or converted copies next to the originals.
#[tauri::command(async)]
pub fn convert(app: AppHandle, paths: Vec<PathBuf>, format: String, max: u32) -> Res<()> {
    let dest = paths.first().and_then(|p| p.parent()).ok_or("Nothing selected")?.to_path_buf();
    let title = if paths.len() == 1 { "1 picture".into() } else { format!("{} pictures", paths.len()) };
    let a = app.clone();
    let job = Job::custom(Op::Archive, paths.len() as u64, move |job| {
        let work = Mutex::new(paths.into_iter());
        let made = Mutex::new(Vec::new());
        // Names are picked one at a time, so two workers never choose the same.
        let naming = Mutex::new(());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
                    loop {
                        let Some(p) = work.lock().unwrap().next() else { return };
                        if job.stopping() {
                            return;
                        }
                        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let side = if max == 0 { u32::MAX } else { max };
                        let px = match thumbs::decode(&p, side) {
                            Ok(px) => px,
                            Err(_) => {
                                job.report(&p, "This picture can't be read");
                                continue;
                            }
                        };
                        let bytes = if format == "png" { px.png() } else { px.jpeg(90) };
                        let Some(bytes) = bytes else {
                            job.report(&p, "This picture is too large to convert");
                            continue;
                        };
                        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                        let stem = if max > 0 { format!("{stem} {}x{}", px.w, px.h) } else { stem };
                        let _g = naming.lock().unwrap();
                        let out = free(p.parent().unwrap_or(Path::new("")), &stem, if format == "png" { ".png" } else { ".jpg" });
                        match std::fs::write(&out, bytes) {
                            Ok(()) => made.lock().unwrap().push(out),
                            Err(e) => job.report(&out, &e.to_string()),
                        }
                        job.step(1, &name);
                    }
                });
            }
        });
        let made = made.into_inner().unwrap();
        if !made.is_empty() {
            remember(&a, Undo::Create(made));
        }
    });
    track(&app, job, title, dest);
    Ok(())
}

/// Moves the selection into a new folder beside it.
#[tauri::command(async)]
pub fn into_folder(app: AppHandle, paths: Vec<PathBuf>, name: String) -> Res<String> {
    let dir = paths.first().and_then(|p| p.parent()).ok_or("Nothing selected")?.to_path_buf();
    let to = free(&dir, &name, "");
    std::fs::create_dir(&to).map_err(|e| if e.raw_os_error() == Some(5) { "Access denied".to_string() } else { e.to_string() })?;
    begin(&app, paths, to.clone(), Op::Move, true)?;
    Ok(to.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/* Network */

#[tauri::command(async)]
pub fn network(path: Option<String>) -> Vec<(String, String)> {
    ops::shell_children(path)
}

#[tauri::command(async)]
pub fn map_drive(connect: bool) {
    use windows::Win32::NetworkManagement::WNet::*;
    ops::sta(move || unsafe {
        if connect {
            let _ = WNetConnectionDialog(Default::default(), RESOURCETYPE_DISK.0);
        } else {
            let _ = WNetDisconnectDialog(Default::default(), RESOURCETYPE_DISK.0);
        }
    });
}
