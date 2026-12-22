//! Reading a copy back, and finishing one that was cut off.
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_FLAG_SEQUENTIAL_SCAN};

#[derive(Clone)]
#[repr(align(4096))]
struct Page(#[allow(dead_code)] [u8; 4096]);

const PAGES: usize = 1024;

struct Block(Vec<Page>);
impl Block {
    fn new(size: u64) -> Self {
        Block(vec![Page([0; 4096]); PAGES.min(size.div_ceil(4096) as usize).max(1)])
    }
    fn bytes(&mut self) -> &mut [u8] {
        let n = self.0.len() * 4096;
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr() as *mut u8, n) }
    }
}

/// Fills `b` as far as the file goes, always asking for whole pages.
fn fill(f: &mut File, b: &mut [u8], want: usize) -> io::Result<usize> {
    let mut n = 0;
    while n < want {
        let room = (want - n).div_ceil(4096) * 4096;
        match f.read(&mut b[n..n + room])? {
            0 => break,
            r => n += r,
        }
    }
    Ok(n.min(want))
}

/// Whether two files hold the same bytes. The copy is read from the drive
/// itself, because Windows would otherwise answer from memory.
/// `step` gets the bytes compared so far; false stops.
pub fn same(src: &Path, dst: &Path, mut step: impl FnMut(u64) -> bool) -> io::Result<bool> {
    let mut told = 0;
    let mut go = |flags: u32| -> io::Result<bool> {
        let mut a = OpenOptions::new().read(true).custom_flags(FILE_FLAG_SEQUENTIAL_SCAN).open(src)?;
        let mut b = OpenOptions::new().read(true).custom_flags(flags).open(dst)?;
        let size = a.metadata()?.len();
        if b.metadata()?.len() != size {
            return Ok(false);
        }
        let (mut x, mut y) = (Block::new(size), Block::new(size));
        let mut at = 0;
        while at < size {
            let want = (size - at).min(x.bytes().len() as u64) as usize;
            let (n, m) = (fill(&mut a, x.bytes(), want)?, fill(&mut b, y.bytes(), want)?);
            if n != want || m != want || x.bytes()[..want] != y.bytes()[..want] {
                return Ok(false);
            }
            at += want as u64;
            if at > told {
                told = at;
                if !step(at) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
            }
        }
        Ok(true)
    };
    match go(FILE_FLAG_NO_BUFFERING) {
        // Some network drives refuse to be read past the cache.
        Err(e) if e.kind() != io::ErrorKind::Interrupted => go(FILE_FLAG_SEQUENTIAL_SCAN),
        r => r,
    }
}

/// Makes a half-written copy whole. What already arrived is only read, which
/// on USB sticks and networks is much quicker than writing it again.
pub fn mend(src: &Path, dst: &Path, mut step: impl FnMut(u64) -> bool) -> io::Result<()> {
    let mut a = OpenOptions::new().read(true).custom_flags(FILE_FLAG_SEQUENTIAL_SCAN).open(src)?;
    let mut b = OpenOptions::new().read(true).write(true).open(dst)?;
    let info = a.metadata()?;
    let size = info.len();
    let (mut x, mut y) = (Block::new(size), Block::new(size));
    let mut have = b.metadata()?.len();
    let mut at = 0;
    while at < size {
        let want = (size - at).min(x.bytes().len() as u64) as usize;
        a.read_exact(&mut x.bytes()[..want])?;
        let good = at + want as u64 <= have && {
            b.seek(SeekFrom::Start(at))?;
            b.read_exact(&mut y.bytes()[..want])?;
            x.bytes()[..want] == y.bytes()[..want]
        };
        if !good {
            b.seek(SeekFrom::Start(at))?;
            b.write_all(&x.bytes()[..want])?;
            have = have.max(at + want as u64);
        }
        at += want as u64;
        if !step(at) {
            return Err(io::ErrorKind::Interrupted.into());
        }
    }
    b.set_len(size)?;
    // For example the note that a file came from the internet.
    for s in crate::win::streams(src) {
        let of = |p: &Path| {
            let mut o = p.as_os_str().to_os_string();
            o.push(&s);
            o
        };
        std::fs::write(of(dst), std::fs::read(of(src))?)?;
    }
    b.set_modified(info.modified()?)
}
