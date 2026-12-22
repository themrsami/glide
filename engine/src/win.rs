//! Thin wrappers over the Win32 calls the engine needs.
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

pub const BSLASH: u16 = b'\\' as u16;
pub const TAG_SYMLINK: u32 = 0xA000_000C;
pub const TAG_JUNCTION: u32 = 0xA000_0003;

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn last() -> u32 {
    unsafe { GetLastError() }
}

pub fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().collect()
}

pub fn path_of(w: &[u16]) -> PathBuf {
    PathBuf::from(OsString::from_wide(w))
}

/// `dir\name\0` written into a reusable buffer.
pub fn join_z(buf: &mut Vec<u16>, dir: &[u16], name: &[u16]) {
    buf.clear();
    buf.extend_from_slice(dir);
    if buf.last() != Some(&BSLASH) {
        buf.push(BSLASH);
    }
    buf.extend_from_slice(name);
    buf.push(0);
}

pub fn join(dir: &[u16], name: &[u16]) -> Vec<u16> {
    let mut b = Vec::with_capacity(dir.len() + name.len() + 2);
    join_z(&mut b, dir, name);
    b.pop();
    b
}

/// Human form of a verbatim path.
pub fn display(w: &[u16]) -> String {
    let s = String::from_utf16_lossy(w);
    if let Some(r) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{r}")
    } else if let Some(r) = s.strip_prefix(r"\\?\") {
        r.to_string()
    } else {
        s
    }
}

/// Absolute verbatim (`\\?\`) form, so paths beyond 260 characters work.
pub fn verbatim(p: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().into_owned();
    if s.starts_with(r"\\?\") {
        return abs;
    }
    let kind = match abs.components().next() {
        Some(Component::Prefix(pr)) => match pr.kind() {
            Prefix::UNC(..) => 1,
            Prefix::Disk(_) => 2,
            _ => 0,
        },
        _ => 0,
    };
    match kind {
        1 => PathBuf::from(format!(r"\\?\UNC\{}", &s[2..])),
        2 => PathBuf::from(format!(r"\\?\{s}")),
        _ => abs,
    }
}

/// Attributes, size and modified time of a null-terminated path.
pub fn attrs_z(p: &[u16]) -> Option<(u32, u64, i64)> {
    unsafe {
        let mut d: WIN32_FILE_ATTRIBUTE_DATA = std::mem::zeroed();
        if GetFileAttributesExW(p.as_ptr(), GetFileExInfoStandard, &mut d as *mut _ as *mut c_void) == 0 {
            return None;
        }
        let t = d.ftLastWriteTime;
        Some((
            d.dwFileAttributes,
            ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64,
            ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64,
        ))
    }
}

/// When a file was made.
pub fn born_z(p: &[u16]) -> i64 {
    unsafe {
        let mut d: WIN32_FILE_ATTRIBUTE_DATA = std::mem::zeroed();
        GetFileAttributesExW(p.as_ptr(), GetFileExInfoStandard, &mut d as *mut _ as *mut c_void);
        ((d.ftCreationTime.dwHighDateTime as i64) << 32) | d.ftCreationTime.dwLowDateTime as i64
    }
}

/// Names of a file's extra streams, such as `:Zone.Identifier:$DATA`.
pub fn streams(p: &Path) -> Vec<OsString> {
    let mut z = wide(p);
    z.push(0);
    let mut v = Vec::new();
    unsafe {
        let mut d: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let h = FindFirstStreamW(z.as_ptr(), FindStreamInfoStandard, &mut d as *mut _ as *mut c_void, 0);
        if h == INVALID_HANDLE_VALUE {
            return v;
        }
        loop {
            let n = d.cStreamName.iter().position(|&c| c == 0).unwrap_or(0);
            let s = OsString::from_wide(&d.cStreamName[..n]);
            if s != "::$DATA" && d.StreamSize < 16 << 20 {
                v.push(s);
            }
            if FindNextStreamW(h, &mut d as *mut _ as *mut c_void) == 0 {
                FindClose(h);
                return v;
            }
        }
    }
}

pub struct Entry {
    pub name: Box<[u16]>,
    pub attrs: u32,
    pub size: u64,
    pub mtime: i64,
    pub tag: u32,
}

/// Lists a folder in large batches. Sizes and attributes come with the listing,
/// so no per-file stat is needed.
pub fn list(dir: &[u16], mut f: impl FnMut(Entry)) -> Result<(), u32> {
    let mut pat = Vec::new();
    join_z(&mut pat, dir, &[b'*' as u16]);
    unsafe {
        let mut d: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileExW(
            pat.as_ptr(),
            FindExInfoBasic,
            &mut d as *mut _ as *mut c_void,
            FindExSearchNameMatch,
            null(),
            FIND_FIRST_EX_LARGE_FETCH,
        );
        if h == INVALID_HANDLE_VALUE {
            let e = last();
            return if e == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(e) };
        }
        let dot = b'.' as u16;
        loop {
            let n = d.cFileName.iter().position(|&c| c == 0).unwrap_or(260);
            let name = &d.cFileName[..n];
            if name != [dot] && name != [dot, dot] {
                let link = d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                f(Entry {
                    name: name.into(),
                    attrs: d.dwFileAttributes,
                    size: ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64,
                    mtime: ((d.ftLastWriteTime.dwHighDateTime as i64) << 32) | d.ftLastWriteTime.dwLowDateTime as i64,
                    tag: if link { d.dwReserved0 } else { 0 },
                });
            }
            if FindNextFileW(h, &mut d) == 0 {
                let e = last();
                FindClose(h);
                return if e == ERROR_NO_MORE_FILES { Ok(()) } else { Err(e) };
            }
        }
    }
}

/// Recreates a junction or directory symlink instead of descending into it.
pub fn clone_dir_link(src: &[u16], dst: &[u16]) -> Result<(), u32> {
    unsafe fn open(p: &[u16], access: u32) -> Result<Handle, u32> {
        let h = CreateFileW(
            p.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE { Err(last()) } else { Ok(Handle(h)) }
    }
    unsafe {
        let hs = open(src, 0)?;
        let mut buf = vec![0u64; 2048];
        let mut n = 0u32;
        if DeviceIoControl(hs.0, FSCTL_GET_REPARSE_POINT, null(), 0, buf.as_mut_ptr() as *mut c_void, 16384, &mut n, null_mut()) == 0 {
            return Err(last());
        }
        if CreateDirectoryW(dst.as_ptr(), null()) == 0 {
            return Err(last());
        }
        let set = || -> Result<(), u32> {
            let hd = open(dst, GENERIC_WRITE)?;
            let mut r = 0u32;
            if DeviceIoControl(hd.0, FSCTL_SET_REPARSE_POINT, buf.as_ptr() as *const c_void, n, null_mut(), 0, &mut r, null_mut()) == 0 {
                return Err(last());
            }
            Ok(())
        };
        set().inspect_err(|_| {
            RemoveDirectoryW(dst.as_ptr());
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Media {
    Ssd,
    Hdd,
    /// USB sticks and memory cards. Writing two files at once can make them
    /// many times slower than one after the other.
    Flash,
    Network,
}

/// Asks the drive whether seeking costs anything.
pub fn media(p: &Path) -> Media {
    let s = display(&wide(p));
    if s.starts_with(r"\\") {
        return Media::Network;
    }
    let b = s.as_bytes();
    if b.len() < 2 || b[1] != b':' {
        return Media::Ssd;
    }
    let root: Vec<u16> = format!("{}:\\\0", b[0] as char).encode_utf16().collect();
    let dev: Vec<u16> = format!("\\\\.\\{}:\0", b[0] as char).encode_utf16().collect();
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;
    // STORAGE_BUS_TYPE
    const USB: i32 = 7;
    const SD: i32 = 12;
    const MMC: i32 = 13;
    unsafe {
        match GetDriveTypeW(root.as_ptr()) {
            DRIVE_REMOTE => return Media::Network,
            DRIVE_REMOVABLE => return Media::Flash,
            _ => {}
        }
        let h = CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return Media::Ssd;
        }
        let h = Handle(h);
        let mut q: STORAGE_PROPERTY_QUERY = std::mem::zeroed();
        q.PropertyId = StorageDeviceSeekPenaltyProperty;
        q.QueryType = PropertyStandardQuery;
        let mut d: DEVICE_SEEK_PENALTY_DESCRIPTOR = std::mem::zeroed();
        let mut n = 0u32;
        let ok = DeviceIoControl(
            h.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &q as *const _ as *const c_void,
            std::mem::size_of_val(&q) as u32,
            &mut d as *mut _ as *mut c_void,
            std::mem::size_of_val(&d) as u32,
            &mut n,
            null_mut(),
        );
        if ok != 0 && d.IncursSeekPenalty as u8 != 0 {
            return Media::Hdd;
        }
        q.PropertyId = StorageDeviceProperty;
        // The descriptor is followed by the drive's names, which are not needed.
        let mut b = [0u64; 128];
        let told = DeviceIoControl(
            h.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &q as *const _ as *const c_void,
            std::mem::size_of_val(&q) as u32,
            b.as_mut_ptr() as *mut c_void,
            std::mem::size_of_val(&b) as u32,
            &mut n,
            null_mut(),
        );
        match (*(b.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR)).BusType {
            SD | MMC if told != 0 => Media::Flash,
            // Many USB cases do not say what is inside. Being careful costs little.
            USB if told != 0 && ok == 0 => Media::Hdd,
            _ => Media::Ssd,
        }
    }
}

/// Not a Windows code: the copy was read back and differs.
pub const BAD_COPY: u32 = 0xE000_0001;

pub fn message(code: u32) -> String {
    match code {
        BAD_COPY => "The copy did not match the original, so it was removed".into(),
        ERROR_ACCESS_DENIED => "Access denied".into(),
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => "In use by another program".into(),
        ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL => "The destination is full".into(),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => "No longer exists".into(),
        ERROR_WRITE_PROTECT => "The destination is write-protected".into(),
        ERROR_PRIVILEGE_NOT_HELD => "Creating this link needs administrator rights".into(),
        ERROR_FILE_TOO_LARGE => "Too large for the destination's file system".into(),
        c => {
            let s = std::io::Error::from_raw_os_error(c as i32).to_string();
            s.split(" (os error").next().unwrap_or("").trim_end_matches('.').to_string()
        }
    }
}
