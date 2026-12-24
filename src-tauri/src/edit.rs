//! Saving what was changed in Glide's own viewers and editors.
use crate::{files::{err, Res}, ops, remember, Undo};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::{ipc::{InvokeBody, Request}, AppHandle};

fn time_of(p: &Path) -> Option<f64> {
    let t = p.metadata().ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_micros() as f64)
}
/// Microseconds, so two saves in a row still differ.
#[tauri::command(async)]
pub fn file_time(path: PathBuf) -> f64 {
    time_of(&path).unwrap_or(0.0)
}

/// The viewer holds changes that aren't saved.
pub static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[tauri::command]
pub fn hold(on: bool) {
    HELD.store(on, std::sync::atomic::Ordering::SeqCst);
}

#[derive(Serialize)]
pub struct Saved {
    path: PathBuf,
    name: String,
    time: f64,
}

/// A name beside the file that nothing takes for a picture or a document to look into.
fn beside(to: &Path) -> PathBuf {
    to.with_file_name(format!(".glide-save-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())))
}

/// Writes beside the file first and swaps at the end, so a full drive or a
/// crash never leaves half a file. Rights and other details stay.
pub fn replace(to: &Path, data: &[u8]) -> Res<()> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
    // A link stays a link: the file it points to is written.
    let to = &if to.is_symlink() { std::fs::canonicalize(to).map_err(err)? } else { to.to_path_buf() };
    if to.metadata().is_ok_and(|m| m.permissions().readonly()) {
        return Err("This file is read-only".into());
    }
    let tmp = beside(to);
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()
    };
    let r = write().map_err(err).and_then(|_| {
        if !to.exists() {
            return std::fs::rename(&tmp, to).map_err(err);
        }
        unsafe { ReplaceFileW(&HSTRING::from(to.as_path()), &HSTRING::from(tmp.as_path()), PCWSTR::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) }
            .map_err(|e| if matches!(e.code().0 as u32, 0x8007_0020 | 0x8007_0497) { "Another program is using this file".into() } else { e.message() })
    });
    if r.is_err() {
        // Only the file made above.
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Gives the new file its name. A virus scanner or a preview may have it open for a
/// moment, and by now the old one is gone, so this must not give up.
fn settle(tmp: &Path, path: &Path, data: &[u8]) -> Res<()> {
    for n in 0..20 {
        if std::fs::rename(tmp, path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20 + n * 10));
    }
    if let Err(e) = std::fs::write(path, data) {
        return Err(format!("{}. The new version is in this folder as {}, the old one is in the Recycle Bin", err(e), tmp.file_name().unwrap_or_default().to_string_lossy()));
    }
    let tmp = tmp.to_path_buf();
    std::thread::spawn(move || {
        for _ in 0..60 {
            if std::fs::remove_file(&tmp).is_ok() || !tmp.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
    Ok(())
}

/// Like `replace`, but the old version can be brought back from the Recycle Bin.
pub fn swap(app: &AppHandle, path: &Path, data: &[u8]) -> Res<()> {
    // The new one is written first, so a failure leaves the old one alone.
    let tmp = beside(path);
    if let Err(e) = std::fs::write(&tmp, data) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    let out = ops::Binned::default();
    ops::recycle(vec![path.to_path_buf()], out.clone()).wait();
    if path.exists() {
        let _ = std::fs::remove_file(&tmp);
        return Err("The old version couldn't be moved to the Recycle Bin, so nothing was changed".into());
    }
    settle(&tmp, path, data)?;
    remember(app, Undo::Many(vec![Undo::Recycle(out), Undo::Create(vec![path.to_path_buf()])]));
    Ok(())
}

/// The contents come as raw bytes; everything else is in the headers.
#[tauri::command(async)]
pub fn save_file(app: AppHandle, request: Request<'_>) -> Res<Saved> {
    let InvokeBody::Raw(data) = request.body() else { return Err("Nothing to save".into()) };
    let get = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let path = PathBuf::from(percent(&get("x-path")));
    if !path.is_absolute() {
        return Err("This can't be saved".into());
    }
    let (dir, stem) = (path.parent().unwrap_or(Path::new("")), path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    let ext = match get("x-ext") {
        e if e.is_empty() => path.extension().unwrap_or_default().to_string_lossy().into_owned(),
        e => e,
    };
    let other = !path.extension().is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(&ext));
    let mut to = path.clone();
    if get("x-copy") == "1" || other {
        to = crate::tools::free(dir, &format!("{stem}{}", if other { "" } else { " edited" }), &format!(".{ext}"));
        std::fs::write(&to, data).map_err(err)?;
        remember(&app, Undo::Create(vec![to.clone()]));
    } else {
        let want: f64 = get("x-time").parse().unwrap_or(0.0);
        if want > 0.0 && time_of(&path).is_some_and(|t| t != want) {
            return Err("CHANGED".into());
        }
        if get("x-keep") == "1" && path.exists() {
            swap(&app, &path, data)?;
        } else {
            replace(&path, data)?;
        }
    }
    Ok(saved(to))
}
pub fn saved(p: PathBuf) -> Saved {
    Saved { name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), time: time_of(&p).unwrap_or(0.0), path: p }
}

/// Undoes encodeURIComponent.
pub fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(c)) => (out.push(c), i += 3).1,
            (c, _) => (out.push(c), i += 1).1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Another program has the new file open and doesn't let go.
    #[test]
    fn gets_its_name_anyway() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("glide-settle-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (to, tmp) = (d.join("a.png"), d.join(".glide-save-1"));
        std::fs::write(&tmp, b"new").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&tmp).unwrap();
        settle(&tmp, &to, b"new").unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"new");
        drop(held);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!tmp.exists(), "nothing left over");
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn names_and_swapping() {
        assert_eq!(percent("C%3A%5C%D8%A7%20a%25.txt"), "C:\\ا a%.txt");
        let d = std::env::temp_dir().join(format!("glide-edit-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.txt");
        replace(&p, b"one").unwrap();
        replace(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let mut ro = p.metadata().unwrap().permissions();
        ro.set_readonly(true);
        std::fs::set_permissions(&p, ro.clone()).unwrap();
        assert!(replace(&p, b"three").is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "nothing left over");
        #[allow(clippy::permissions_set_readonly_false)]
        ro.set_readonly(false);
        std::fs::set_permissions(&p, ro).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }
}
