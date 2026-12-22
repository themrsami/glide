//! Looking inside archives without unpacking them whole. ZIP is read here,
//! RAR and protected 7z in `lock.rs`, everything else through the tar that ships with Windows.
use crate::{lock, remember, tools, track, App, Undo};
use glide_engine::{Job, Op};
use serde::Serialize;
use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;
type Zip = zip::ZipArchive<std::io::BufReader<std::fs::File>>;
const NO_WINDOW: u32 = 0x0800_0000;

fn is_zip(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["zip", "jar"].iter().any(|z| e.eq_ignore_ascii_case(z)))
}
fn open(p: &Path) -> Res<Zip> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|_| "This archive is damaged or not a ZIP file".into())
}
fn tar() -> std::process::Command {
    let mut c = std::process::Command::new(PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32\\tar.exe"));
    c.creation_flags(NO_WINDOW).stdin(std::process::Stdio::null());
    c
}

#[derive(Serialize)]
pub struct Inner {
    /// With backslashes, without one at the end.
    pub name: String,
    pub size: u64,
    /// Local time, for the page to read.
    pub time: String,
    pub dir: bool,
}
#[cfg(test)]
impl Inner {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn dir(&self) -> bool {
        self.dir
    }
}

/// Some of the contents need a password.
pub fn locked(p: &Path) -> bool {
    if lock::has_ext(p, "rar") {
        return lock::rar_locked(p);
    }
    if lock::has_ext(p, "7z") {
        return lock::seven_locked(p);
    }
    is_zip(p) && open(p).is_ok_and(|mut z| (0..z.len()).any(|i| z.by_index_raw(i).is_ok_and(|e| e.encrypted())))
}
pub fn zip_fits(p: &Path, k: &str) -> bool {
    let Ok(mut z) = open(p) else { return false };
    // The smallest file is the quickest proof. Its checksum is compared at the end.
    let best = (0..z.len()).filter_map(|i| z.by_index_raw(i).ok().filter(|e| e.encrypted()).map(|e| (e.size() == 0, e.size(), i))).min();
    let Some((_, _, i)) = best else { return true };
    z.by_index_decrypt(i, k.as_bytes()).is_ok_and(|mut e| std::io::copy(&mut e, &mut std::io::sink()).is_ok())
}
/// What must go through the readers in `lock.rs`.
fn special(p: &Path) -> bool {
    lock::has_ext(p, "rar") || (lock::has_ext(p, "7z") && locked(p))
}
pub fn local_text(t: std::time::SystemTime) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let n = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100) + 116_444_736_000_000_000;
    let f = FILETIME { dwLowDateTime: n as u32, dwHighDateTime: (n >> 32) as u32 };
    let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let ok = unsafe { FileTimeToSystemTime(&f, &mut u).is_ok() && SystemTimeToTzSpecificLocalTime(None, &u, &mut l).is_ok() };
    if ok { format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wSecond) } else { String::new() }
}

/// Only plain relative names. Anything that points outside the archive is refused.
pub fn clean(n: &str) -> Option<String> {
    let n = n.replace('/', "\\");
    let n = n.trim_start_matches(".\\").trim_end_matches('\\');
    (!n.is_empty() && Path::new(n).components().all(|c| matches!(c, Component::Normal(_))) && !n.contains(':')).then(|| n.to_string())
}

#[tauri::command(async)]
pub fn pack_list(path: PathBuf) -> Res<Vec<Inner>> {
    if special(&path) {
        return if lock::has_ext(&path, "rar") { lock::rar_list(&path) } else { lock::seven_list(&path) };
    }
    let mut v = Vec::new();
    if is_zip(&path) {
        let mut z = open(&path)?;
        for i in 0..z.len() {
            let Ok(e) = z.by_index_raw(i) else { continue };
            let Some(name) = e.name().ok().and_then(|n| clean(&n)) else { continue };
            let time = e.last_modified().map(|t| format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second())).unwrap_or_default();
            v.push(Inner { name, size: e.size(), time, dir: e.is_dir() });
        }
    } else {
        let o = tar().arg("-tvf").arg(&path).output().map_err(|e| e.to_string())?;
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            // mode, links, owner, group, size, month, day, time or year, name
            let mut rest = l;
            let mut f = Vec::new();
            for _ in 0..8 {
                rest = rest.trim_start();
                let n = rest.find(' ').unwrap_or(rest.len());
                f.push(&rest[..n]);
                rest = &rest[n..];
            }
            let name = rest.strip_prefix(' ').unwrap_or(rest);
            let Some(name) = clean(name.split(" -> ").next().unwrap_or(name)) else { continue };
            v.push(Inner { name, size: f[4].parse().unwrap_or(0), time: f[5..8].join(" "), dir: l.starts_with('d') });
        }
        if v.is_empty() && !o.status.success() {
            return Err("This archive can't be read. It may be damaged or protected by a password".into());
        }
    }
    Ok(v)
}

/// `name` is one of the chosen items or lies inside one.
pub fn chosen(name: &str, names: &[String]) -> bool {
    names.iter().any(|n| name == n || name.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('\\')))
}
/// The part of a name kept after extracting: from the chosen item on.
pub fn kept(name: &str, names: &[String]) -> PathBuf {
    let top = names.iter().find(|n| chosen(name, std::slice::from_ref(n))).map_or("", |n| n.as_str());
    let cut = top.rfind('\\').map_or(0, |i| i + 1);
    name[cut..].into()
}

/// Unpacks the chosen names into `dest`. Returns the topmost results.
fn unpack(path: &Path, names: &[String], dest: &Path, job: Option<&Job>) -> Res<Vec<PathBuf>> {
    if special(path) {
        if lock::has_ext(path, "rar") { lock::rar_unpack(path, names, dest, job)? } else { lock::seven_unpack(path, names, dest, job)? };
        return Ok(names.iter().map(|n| dest.join(Path::new(n).file_name().unwrap_or_default())).filter(|p| p.exists()).collect());
    }
    let mut tops: Vec<PathBuf> = Vec::new();
    let key = lock::key(path);
    if !is_zip(path) {
        let work = dest.join(".unpacking");
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let null = std::process::Stdio::null;
        let mut child = tar()
            .arg("-xf")
            .arg(path)
            .arg("-C")
            .arg(&work)
            .arg("--")
            .args(names.iter().map(|n| n.replace('\\', "/")))
            .stdout(null())
            .stderr(null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let ok = loop {
            if job.is_some_and(|j| j.stopping()) {
                let _ = child.kill();
                let _ = child.wait();
                break true;
            }
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) => break s.success(),
                None => std::thread::sleep(std::time::Duration::from_millis(15)),
            }
        };
        for n in names {
            let from = work.join(n);
            let to = dest.join(from.file_name().unwrap_or_default());
            if from.exists() && std::fs::rename(&from, &to).is_ok() {
                tops.push(to);
            }
        }
        // Only the folder made above.
        let _ = std::fs::remove_dir_all(&work);
        return if ok && !tops.is_empty() { Ok(tops) } else { Err("This couldn't be extracted. The archive may be damaged or protected by a password".into()) };
    }
    let mut z = open(path)?;
    let mut seen = HashSet::new();
    for i in 0..z.len() {
        if job.is_some_and(|j| j.stopping()) {
            break;
        }
        let (name, dir, locked) = {
            let Ok(e) = z.by_index_raw(i) else { continue };
            let Some(n) = e.name().ok().and_then(|n| clean(&n)) else { continue };
            (n, e.is_dir(), e.encrypted())
        };
        if !chosen(&name, names) {
            continue;
        }
        let rel = kept(&name, names);
        let to = dest.join(&rel);
        let top = dest.join(rel.components().next().unwrap());
        if seen.insert(top.clone()) {
            tops.push(top);
        }
        let mut write = || -> Res<()> {
            if dir {
                return std::fs::create_dir_all(&to).map_err(|e| e.to_string());
            }
            if locked && key.is_none() {
                return Err(lock::ask(path));
            }
            std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
            let e = match &key {
                Some(k) if locked => z.by_index_decrypt(i, k.as_bytes()),
                _ => z.by_index(i),
            };
            let mut e = match e {
                Err(zip::result::ZipError::InvalidPassword) => return Err(lock::ask(path)),
                e => e.map_err(|e| e.to_string())?,
            };
            let stamp = e.last_modified();
            let mut f = std::fs::File::create(&to).map_err(|e| e.to_string())?;
            std::io::copy(&mut e, &mut f).map_err(|e| e.to_string())?;
            let _ = stamp.and_then(local).map(|t| f.set_modified(t));
            Ok(())
        };
        match (write(), job) {
            (Ok(()), Some(j)) => {
                j.step(!dir as u64, &name);
            }
            (Err(e), Some(j)) => j.report(&to, &e),
            (Err(e), None) => return Err(e),
            _ => {}
        }
    }
    Ok(tops)
}
/// Dates in ZIP files are in local time.
fn local(t: zip::DateTime) -> Option<std::time::SystemTime> {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
    let s = SYSTEMTIME { wYear: t.year(), wMonth: t.month() as u16, wDay: t.day() as u16, wHour: t.hour() as u16, wMinute: t.minute() as u16, wSecond: t.second() as u16, ..Default::default() };
    let (mut u, mut f) = (SYSTEMTIME::default(), FILETIME::default());
    unsafe {
        TzSpecificLocalTimeToSystemTime(None, &s, &mut u).ok()?;
        SystemTimeToFileTime(&u, &mut f).ok()?;
    }
    let n = (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_nanos(n.checked_sub(116_444_736_000_000_000)? * 100))
}

const HELD: &str = "locked-";
/// Removes the readable copies of protected files.
pub fn forget() {
    for e in std::fs::read_dir(temp()).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(HELD)) {
        let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
    }
}
/// Where the readable copy of a protected document goes.
pub fn held(p: &Path) -> Res<PathBuf> {
    let m = std::fs::metadata(p).map_err(|e| e.to_string())?;
    let id = blake3::hash(format!("{p:?}{:?}{}", m.modified().ok(), m.len()).as_bytes()).to_hex();
    let dir = temp().join(format!("{HELD}{}", &id[..16]));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(p.file_name().unwrap_or_default()))
}
pub fn zip_time(t: std::time::SystemTime) -> Option<zip::DateTime> {
    let s = local_text(t);
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<u16>().ok();
    zip::DateTime::from_date_and_time(n(0, 4)?, n(5, 7)? as u8, n(8, 10)? as u8, n(11, 13)? as u8, n(14, 16)? as u8, n(17, 19)? as u8).ok()
}
fn temp() -> PathBuf {
    std::env::temp_dir().join("Glide")
}

/// Unpacks items for a look, a copy or a drag. Asking again costs nothing.
#[tauri::command(async)]
pub fn pack_take(path: PathBuf, names: Vec<String>) -> Res<Vec<PathBuf>> {
    let m = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    let id = blake3::hash(format!("{path:?}{:?}{}{names:?}", m.modified().ok(), m.len()).as_bytes()).to_hex();
    // What was protected is removed when Glide closes.
    let held = locked(&path);
    if held && lock::key(&path).is_none() {
        return Err(lock::ask(&path));
    }
    let dest = temp().join(format!("{}{}", if held { HELD } else { "" }, &id[..16]));
    let want: Vec<PathBuf> = names.iter().map(|n| dest.join(Path::new(n).file_name().unwrap_or_default())).collect();
    let done = dest.with_extension("ok");
    if done.exists() && want.iter().all(|p| p.exists()) {
        return Ok(want);
    }
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    let out = unpack(&path, &names, &dest, None)?;
    let _ = std::fs::write(done, b"");
    Ok(out)
}

#[tauri::command(async)]
pub fn pack_locked(path: PathBuf) -> bool {
    locked(&path)
}

/// A ZIP with the same contents that opens without a password.
#[tauri::command(async)]
pub fn pack_unlocked(app: AppHandle, path: PathBuf) -> Res<()> {
    use std::io::Write;
    if locked(&path) && lock::key(&path).is_none() {
        return Err(lock::ask(&path));
    }
    let inside = pack_list(path.clone())?;
    let names: Vec<String> = inside.iter().map(|i| i.name.split('\\').next().unwrap_or_default().to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let count = inside.iter().filter(|i| !i.dir).count() as u64;
    let dir = path.parent().ok_or("Nothing to do here")?.to_path_buf();
    let work = dir.join(format!(".glide-{}-u{}", std::process::id(), app.state::<App>().next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::create_dir_all(&work).map_err(crate::files::err)?;
    let out = tools::free(&dir, &format!("{} without password", path.file_stem().unwrap_or_default().to_string_lossy()), ".zip");
    let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (a, to) = (app.clone(), dir.clone());
    let job = Job::custom(Op::Archive, count, move |job| {
        let write = || -> Result<(), Box<dyn std::error::Error>> {
            unpack(&path, &names, &work, Some(job))?;
            if job.stopping() {
                return Ok(());
            }
            if !job.failures(1).is_empty() {
                return Err("Not everything could be opened, so no copy was made".into());
            }
            let mut z = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&out)?));
            let mut stack = vec![work.clone()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d)? {
                    let (p, m) = { let e = e?; (e.path(), e.metadata()?) };
                    let name = p.strip_prefix(&work)?.to_string_lossy().replace('\\', "/");
                    let mut o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(m.len() >= u32::MAX as u64);
                    if let Some(t) = m.modified().ok().and_then(zip_time) {
                        o = o.last_modified_time(t);
                    }
                    if m.is_dir() {
                        z.add_directory(name, o)?;
                        stack.push(p);
                        continue;
                    }
                    if job.stopping() {
                        return Ok(());
                    }
                    z.start_file(name.as_str(), o)?;
                    std::io::copy(&mut std::fs::File::open(&p)?, &mut z)?;
                }
            }
            z.finish()?.flush()?;
            remember(&a, Undo::Create(vec![out.clone()]));
            Ok(())
        };
        let r = write();
        // Only what was made above.
        let _ = std::fs::remove_dir_all(&work);
        if r.is_err() || job.stopping() {
            let _ = std::fs::remove_file(&out);
        }
        if let Err(e) = r {
            let e = e.to_string();
            job.report(&path, if e.starts_with("LOCKED|") { "That password doesn't open everything in this archive" } else { &e });
        }
    });
    track(&app, job, title, to);
    Ok(())
}

/// Unpacks items into a folder as a job with progress and undo. Without names,
/// everything goes into a new folder named after the archive.
#[tauri::command(async)]
pub fn pack_extract(app: AppHandle, path: PathBuf, names: Vec<String>, dest: PathBuf) -> Res<()> {
    if locked(&path) && lock::key(&path).is_none() {
        return Err(lock::ask(&path));
    }
    let inside = pack_list(path.clone())?;
    let whole = names.is_empty();
    let mut names = names;
    if whole {
        names = inside.iter().map(|i| i.name.split('\\').next().unwrap_or_default().to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    }
    let count = inside.iter().filter(|i| !i.dir && chosen(&i.name, &names)).count();
    let n = app.state::<App>().next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    // Unpacked beside the target first, so a name that is taken never mixes with it.
    let work = dest.join(format!(".glide-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| if e.raw_os_error() == Some(5) { "Access denied".to_string() } else { e.to_string() })?;
    let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (a, to) = (app.clone(), dest.clone());
    let job = Job::custom(Op::Archive, count as u64, move |job| {
        let mut made = Vec::new();
        match unpack(&path, &names, &work, Some(job)) {
            Ok(_) if !job.stopping() && whole => {
                let out = tools::free(&to, &path.file_stem().unwrap_or_default().to_string_lossy(), "");
                match std::fs::rename(&work, &out) {
                    Ok(()) => made.push(out),
                    Err(e) => job.report(&out, &e.to_string()),
                }
                if !is_zip(&path) && !special(&path) {
                    job.step(count as u64, "");
                }
            }
            Ok(tops) if !job.stopping() => {
                for t in tops {
                    let out = tools::free_like(&to, &t);
                    match std::fs::rename(&t, &out) {
                        Ok(()) => made.push(out),
                        Err(e) => job.report(&out, &e.to_string()),
                    }
                }
                if !is_zip(&path) && !special(&path) {
                    job.step(count as u64, "");
                }
            }
            Ok(_) => {}
            Err(e) if e.starts_with("LOCKED|") => job.report(&path, "That password doesn't open everything in this archive"),
            Err(e) => job.report(&path, &e),
        }
        let _ = std::fs::remove_dir_all(&work);
        if !made.is_empty() {
            remember(&a, Undo::Create(made));
        }
    });
    track(&app, job, title, dest);
    Ok(())
}

/// Removes what earlier looks into archives left behind.
pub fn tidy() {
    forget();
    let old = std::time::Duration::from_secs(2 * 86_400);
    for e in std::fs::read_dir(temp()).into_iter().flatten().flatten() {
        let stale = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > old));
        if stale {
            let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_names_outside() {
        assert_eq!(clean("a/b/").as_deref(), Some("a\\b"));
        assert_eq!(clean("./a.txt").as_deref(), Some("a.txt"));
        for bad in ["../x", "a/../../x", "/etc/x", "C:\\x", "a:stream", ""] {
            assert_eq!(clean(bad), None, "{bad}");
        }
    }
    #[test]
    fn keeps_from_the_chosen_item() {
        let n = vec!["a\\b".to_string()];
        assert!(chosen("a\\b\\c.txt", &n) && !chosen("a\\bc.txt", &n));
        assert_eq!(kept("a\\b\\c.txt", &n), PathBuf::from("b\\c.txt"));
    }
}
