//! Hears of changes in one folder, or in everything below it.
use crate::win::*;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

struct Shared {
    stop: AtomicBool,
    /// The folder is gone, or can't be watched any more.
    gone: AtomicBool,
    ended: AtomicBool,
}

struct Open(Arc<Handle>);
unsafe impl Send for Open {}
unsafe impl Sync for Open {}

/// Watches until it is dropped. Dropping waits until the folder is closed, so a drive
/// can be ejected right after.
pub struct Eye {
    s: Arc<Shared>,
    h: Open,
}

impl Eye {
    /// `told` gets what happened and the name below `dir`, or `None` when there was too
    /// much at once to say what. It gives back whether to go on. `deep` includes all
    /// folders below, but then not every kind of change.
    #[allow(clippy::arc_with_non_send_sync)]
    pub fn new(dir: &Path, deep: bool, mut told: impl FnMut(Option<(u32, &str)>) -> bool + Send + 'static) -> Option<Eye> {
        let mut z = wide(&verbatim(dir));
        z.push(0);
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let h = unsafe { CreateFileW(z.as_ptr(), FILE_LIST_DIRECTORY, share, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, null_mut()) };
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let h = Arc::new(Handle(h));
        let s = Arc::new(Shared { stop: AtomicBool::new(false), gone: AtomicBool::new(false), ended: AtomicBool::new(false) });
        let (mine, held) = (s.clone(), Open(h.clone()));
        let (tx, listening) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let held = held;
            let mut tx = Some(tx);
            let mut buf = vec![0u64; if deep { 128 << 10 } else { 8 << 10 }];
            let size = (buf.len() * 8) as u32;
            let names = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE;
            let what = if deep { names } else { names | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES };
            'wait: while !mine.stop.load(SeqCst) {
                let mut n = 0u32;
                let mut o: OVERLAPPED = unsafe { std::mem::zeroed() };
                let begun = unsafe { ReadDirectoryChangesW(held.0 .0, buf.as_mut_ptr() as *mut c_void, size, deep as i32, what, null_mut(), &mut o, None) } != 0;
                let mut why = if begun { 0 } else { last() };
                // From here on Windows remembers what happens, so whoever asked may go on.
                drop(tx.take());
                if begun && unsafe { GetOverlappedResult(held.0 .0, &o, &mut n, 1) } == 0 {
                    why = last();
                }
                let ok = why == 0;
                if mine.stop.load(SeqCst) {
                    break;
                }
                if !ok && why != ERROR_NOTIFY_ENUM_DIR {
                    // Some file systems have no news at all. That is no reason to start over.
                    if !matches!(why, ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER) {
                        mine.gone.store(true, SeqCst);
                    }
                    break;
                }
                if !ok || n == 0 {
                    if !told(None) {
                        break;
                    }
                    continue;
                }
                let mut p = buf.as_ptr() as *const u8;
                loop {
                    let i = unsafe { &*(p as *const FILE_NOTIFY_INFORMATION) };
                    let name = unsafe { std::slice::from_raw_parts(i.FileName.as_ptr(), i.FileNameLength as usize / 2) };
                    if !told(Some((i.Action, &String::from_utf16_lossy(name)))) {
                        break 'wait;
                    }
                    if i.NextEntryOffset == 0 {
                        break;
                    }
                    p = unsafe { p.add(i.NextEntryOffset as usize) };
                }
            }
            // Closed before anyone hears that it ended.
            drop(held);
            mine.ended.store(true, SeqCst);
        });
        let _ = listening.recv();
        Some(Eye { s, h: Open(h) })
    }

    /// The drive or folder went away.
    pub fn gone(&self) -> bool {
        self.s.gone.load(SeqCst)
    }
}
impl Drop for Eye {
    fn drop(&mut self) {
        self.s.stop.store(true, SeqCst);
        // The thread may be just before its next wait, so once is not enough.
        for _ in 0..200 {
            if self.s.ended.load(SeqCst) {
                break;
            }
            unsafe { CancelIoEx(self.h.0 .0, null()) };
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn hears_and_lets_go() {
        let d = std::env::temp_dir().join(format!("glide-eye-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (tx, rx) = channel();
        let e = Eye::new(&d, false, move |c| tx.send(c.map(|c| c.1.to_string())).is_ok()).unwrap();
        std::fs::write(d.join("a.txt"), "x").unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), Some("a.txt".into()));
        let t = std::time::Instant::now();
        drop(e);
        assert!(t.elapsed() < Duration::from_millis(300), "{:?}", t.elapsed());

        // A slow listener makes the news run over. That must be said.
        let (tx, rx) = channel();
        let e = Eye::new(&d, false, move |c| {
            if c.is_some() {
                std::thread::sleep(Duration::from_millis(2));
            }
            tx.send(c.is_none()).is_ok()
        })
        .unwrap();
        for i in 0..3000 {
            std::fs::write(d.join(format!("a rather long name so that the room is used up soon {i}.txt")), "x").unwrap();
        }
        assert!((0..9000).any(|_| rx.recv_timeout(Duration::from_secs(5)).is_ok_and(|lost| lost)));
        drop(e);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
