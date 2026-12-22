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
    let tmp = to.with_file_name(format!(".glide-save-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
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

/// Like `replace`, but the old version can be brought back from the Recycle Bin.
pub fn swap(app: &AppHandle, path: &Path, data: &[u8]) -> Res<()> {
    let (dir, stem) = (path.parent().unwrap_or(Path::new("")), path.file_stem().unwrap_or_default().to_string_lossy());
    // The new one is written first, so a failure leaves the old one alone.
    let tmp = crate::tools::free(dir, &format!("{stem} new"), &path.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy())));
    std::fs::write(&tmp, data).map_err(err)?;
    let out = ops::Binned::default();
    ops::recycle(vec![path.to_path_buf()], out.clone()).wait();
    if path.exists() {
        let _ = std::fs::remove_file(&tmp);
        return Err("The old version couldn't be moved to the Recycle Bin, so nothing was changed".into());
    }
    std::fs::rename(&tmp, path).map_err(err)?;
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
