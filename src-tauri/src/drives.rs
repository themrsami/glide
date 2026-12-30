//! Drives: what is there, what comes and goes, and taking one out safely.
use crate::{files, history, ops, App};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{w, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Drive {
    name: String,
    path: String,
    total: u64,
    free: u64,
    /// Can be taken out, so it has an Eject button.
    removable: bool,
    /// fixed, usb, net or disc.
    kind: &'static str,
    /// Empty when all is well. Otherwise locked, empty, slow or off.
    state: &'static str,
}

/// The last answer of each drive, for when one takes long.
static KNOWN: Mutex<Option<HashMap<u8, Option<Drive>>>> = Mutex::new(None);
/// Drives that have been asked and have not answered.
static ASKED: Mutex<Option<HashSet<u8>>> = Mutex::new(None);

const REMOVABLE: u32 = 2;
const REMOTE: u32 = 4;
const DISC: u32 = 5;

fn root(i: u8) -> (String, Vec<u16>) {
    let s = format!("{}:\\", (b'A' + i) as char);
    let z = s.encode_utf16().chain([0]).collect();
    (s, z)
}
fn letter(p: &str) -> Option<char> {
    let b = p.as_bytes();
    (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic()).then(|| b[0].to_ascii_uppercase() as char)
}
fn volume(c: char, access: u32) -> windows::core::Result<HANDLE> {
    let z: Vec<u16> = format!(r"\\.\{c}:").encode_utf16().chain([0]).collect();
    unsafe { CreateFileW(PCWSTR(z.as_ptr()), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None) }
}

/// Whether a drive hangs on a USB cable. Large ones call themselves fixed.
fn on_usb(c: char) -> bool {
    let Ok(h) = volume(c, 0) else { return false };
    let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut b = [0u64; 128];
    let mut n = 0;
    unsafe {
        let ok = DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q as *const _ as *const c_void), std::mem::size_of_val(&q) as u32, Some(b.as_mut_ptr() as *mut c_void), std::mem::size_of_val(&b) as u32, Some(&mut n), None).is_ok();
        let _ = CloseHandle(h);
        // 7 is USB, 4 is FireWire.
        ok && matches!((*(b.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR)).BusType.0, 7 | 4)
    }
}

fn probe(i: u8) -> Option<Drive> {
    let (path, z) = root(i);
    let p = PCWSTR(z.as_ptr());
    unsafe {
        let kind = GetDriveTypeW(p);
        let (mut free, mut total) = (0, 0);
        let r = GetDiskFreeSpaceExW(p, Some(&mut free), Some(&mut total), None);
        let mut n = [0u16; 64];
        let _ = GetVolumeInformationW(p, Some(&mut n), None, None, None, None);
        let label = String::from_utf16_lossy(&n[..n.iter().position(|&c| c == 0).unwrap_or(0)]);
        let usb = kind == REMOVABLE || (kind == 3 && on_usb(path.as_bytes()[0] as char));
        const LOCKED: u32 = 0x8031_0000;
        let state = match r.map_err(|e| e.code()) {
            Ok(()) => "",
            Err(c) if c.0 as u32 == LOCKED => "locked",
            Err(_) if kind == REMOTE => "off",
            Err(_) if kind == DISC => "empty",
            // Card readers keep a letter without a card. File Explorer hides those unless told otherwise.
            Err(_) if kind == REMOVABLE && !hides_empty() => "empty",
            Err(_) => return None,
        };
        let name = match (label.is_empty(), kind) {
            (false, _) => label,
            (_, REMOVABLE) => "USB drive".into(),
            (_, REMOTE) => share_name(i).unwrap_or("Network drive".into()),
            (_, DISC) => "Disc drive".into(),
            _ if state == "locked" => "Locked drive".into(),
            _ => "Local Disk".into(),
        };
        let what = match kind {
            REMOTE => "net",
            DISC => "disc",
            _ if usb => "usb",
            _ => "fixed",
        };
        Some(Drive { name: format!("{name} ({})", &path[..2]), path, total, free, removable: (usb || kind == DISC) && state != "empty", kind: what, state })
    }
}
fn hides_empty() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced")
        .and_then(|k| k.get_value::<u32, _>("HideDrivesWithNoMedia"))
        .map_or(true, |v| v != 0)
}
/// `\\server\share` of a network drive, for its name. Known without asking the server.
fn share_name(i: u8) -> Option<String> {
    use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
    let z: Vec<u16> = format!("{}:", (b'A' + i) as char).encode_utf16().chain([0]).collect();
    let mut b = [0u16; 512];
    let mut n = b.len() as u32;
    let r = unsafe { WNetGetConnectionW(PCWSTR(z.as_ptr()), Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n) };
    let s = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?]);
    let (server, share) = s.trim_start_matches('\\').split_once('\\')?;
    r.is_ok().then(|| format!("{share} on {server}"))
}

/// Every drive. Each is asked on its own, so one that sleeps or can't be reached does
/// not hold up the others; it is shown as last known, and news follow when it answers.
pub fn all(app: &AppHandle) -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let there: Vec<u8> = (0..26u8).filter(|i| mask & (1 << i) != 0).collect();
    let (tx, rx) = channel::<(u8, Option<Drive>)>();
    let mut open = HashSet::new();
    for &i in &there {
        open.insert(i);
        if !ASKED.lock().unwrap().get_or_insert_default().insert(i) {
            continue;
        }
        let (tx, app) = (tx.clone(), app.clone());
        std::thread::spawn(move || {
            let d = probe(i);
            let was = KNOWN.lock().unwrap().get_or_insert_default().insert(i, d.clone());
            ASKED.lock().unwrap().get_or_insert_default().remove(&i);
            // Nobody waited that long.
            if tx.send((i, d.clone())).is_err() && was != Some(d) {
                let _ = app.emit("drives", ());
            }
        });
    }
    drop(tx);
    let end = Instant::now() + Duration::from_millis(350);
    let mut got: HashMap<u8, Option<Drive>> = HashMap::new();
    while !open.is_empty() {
        let Ok((i, d)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) else { break };
        open.remove(&i);
        got.insert(i, d);
    }
    drop(rx);
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_default();
    known.retain(|i, _| there.contains(i));
    there
        .into_iter()
        .filter_map(|i| match got.remove(&i) {
            Some(d) => d,
            None => match known.get(&i) {
                Some(d) => d.clone(),
                None => {
                    let (path, z) = root(i);
                    let net = unsafe { GetDriveTypeW(PCWSTR(z.as_ptr())) } == REMOTE;
                    let name = if net { share_name(i).unwrap_or("Network drive".into()) } else { "Drive".into() };
                    Some(Drive { name: format!("{name} ({})", &path[..2]), path, total: 0, free: 0, removable: false, kind: if net { "net" } else { "fixed" }, state: "slow" })
                }
            },
        })
        .collect()
}

/* Coming and going */

static WINDOW: OnceLock<isize> = OnceLock::new();
static NEWS: OnceLock<Mutex<Sender<()>>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
/// Drives that can be taken out, each with the open folder and the notice about it.
static HELD: Mutex<Vec<(char, isize, isize)>> = Mutex::new(Vec::new());

const ARRIVED: usize = 0x8000;
const MAY_I: usize = 0x8001;
const STAYS: usize = 0x8002;
const LEFT: usize = 0x8004;
const NODES: usize = 7;

#[repr(C)]
struct Header {
    size: u32,
    kind: u32,
    reserved: u32,
}
/// DEV_BROADCAST_HANDLE
#[repr(C)]
struct OfHandle {
    head: Header,
    handle: isize,
    notice: isize,
    event: windows::core::GUID,
    offset: i32,
    data: [u8; 4],
}

/// Hears from Windows when a drive comes, goes or is about to go.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let (tx, rx) = channel::<()>();
    let _ = NEWS.set(Mutex::new(tx));
    let a = app.clone();
    std::thread::spawn(move || {
        hold_all();
        while rx.recv().is_ok() {
            // One drive makes many announcements.
            while rx.recv_timeout(Duration::from_millis(200)).is_ok() {}
            for wait in [0, 1200] {
                // Some drives can only be read a moment after their letter shows.
                std::thread::sleep(Duration::from_millis(wait));
                a.state::<App>().index.sync_drives();
                files::look_again(&a);
                let _ = a.emit("drives", ());
                hold_all();
            }
            history::watch(history::folders(&a));
        }
    });
    std::thread::spawn(|| unsafe {
        let module = GetModuleHandleW(None).map(|h| HINSTANCE(h.0)).unwrap_or_default();
        let class = WNDCLASSW { lpfnWndProc: Some(hear), hInstance: module, lpszClassName: w!("GlideDrives"), ..Default::default() };
        RegisterClassW(&class);
        // Never shown. A window only for messages would not get these.
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GlideDrives"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None) else { return };
        let _ = WINDOW.set(h.0 as isize);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}
fn news() {
    if let Some(t) = NEWS.get() {
        let _ = t.lock().unwrap().send(());
    }
}
unsafe extern "system" fn hear(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_DEVICECHANGE {
        let kind = if l.0 != 0 && w.0 >= ARRIVED { (*(l.0 as *const Header)).kind } else { 0 };
        const HANDLE_NEWS: u32 = 6;
        match w.0 {
            // Someone wants to take it out, for example with the button on the taskbar.
            MAY_I if kind == HANDLE_NEWS => {
                let of = (*(l.0 as *const OfHandle)).handle;
                if let Some(c) = HELD.lock().unwrap().iter().find(|x| x.1 == of).map(|x| x.0) {
                    let_go(c);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(8));
                        take_back(c);
                    });
                }
            }
            STAYS | ARRIVED | LEFT | NODES => news(),
            _ => {}
        }
        return LRESULT(1);
    }
    DefWindowProcW(h, m, w, l)
}
/// Asks to be told before one of these drives is taken out.
fn hold_all() {
    let Some(&w) = WINDOW.get() else { return };
    let mask = unsafe { GetLogicalDrives() };
    for i in (0..26u8).filter(|i| mask & (1 << i) != 0) {
        let c = (b'A' + i) as char;
        let (_, z) = root(i);
        let p = PCWSTR(z.as_ptr());
        unsafe {
            let kind = GetDriveTypeW(p);
            if HELD.lock().unwrap().iter().any(|x| x.0 == c) || !(kind == REMOVABLE || kind == 3 && on_usb(c)) {
                continue;
            }
            let Ok(h) = CreateFileW(p, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) else { continue };
            let size = std::mem::size_of::<OfHandle>() as u32;
            let ask = OfHandle { head: Header { size, kind: 6, reserved: 0 }, handle: h.0 as isize, notice: 0, event: Default::default(), offset: 0, data: [0; 4] };
            match RegisterDeviceNotificationW(HANDLE(w as *mut c_void), &ask as *const _ as *const c_void, DEVICE_NOTIFY_WINDOW_HANDLE) {
                Ok(n) => HELD.lock().unwrap().push((c, h.0 as isize, n.0 as isize)),
                Err(_) => drop(CloseHandle(h)),
            }
        }
    }
}

/// Closes everything Glide has open on a drive.
fn let_go(c: char) {
    let Some(app) = APP.get() else { return };
    let mine: Vec<_> = {
        let mut all = HELD.lock().unwrap();
        let (mine, rest) = std::mem::take(&mut *all).into_iter().partition(|x| x.0 == c);
        *all = rest;
        mine
    };
    for (_, h, n) in mine {
        unsafe {
            let _ = CloseHandle(HANDLE(h as *mut c_void));
            // Not from inside the notice itself.
            std::thread::spawn(move || {
                let _ = UnregisterDeviceNotification(HDEVNOTIFY(n as *mut c_void));
            });
        }
    }
    app.state::<App>().index.release(c);
    files::unwatch(app, c);
    let on = |p: &PathBuf| letter(&p.to_string_lossy()) == Some(c);
    let kept = history::folders(app);
    if kept.iter().any(on) {
        history::watch(kept.into_iter().filter(|p| !on(p)).collect());
    }
}
/// The drive may be used again, if it is still there.
fn take_back(c: char) {
    if let Some(app) = APP.get() {
        app.state::<App>().index.back(c);
        news();
    }
}

/* Taking out */

/// Makes a drive safe to unplug. Fails while anything on it is open.
#[tauri::command(async)]
pub fn eject(path: PathBuf) -> Result<(), String> {
    let c = letter(&path.to_string_lossy()).ok_or("This isn't a drive")?;
    let (_, z) = root(c as u8 - b'A');
    let kind = unsafe { GetDriveTypeW(PCWSTR(z.as_ptr())) };
    let_go(c);
    let r = if kind == REMOVABLE || kind == DISC { media_out(c) } else { device_out(c) };
    take_back(c);
    r
}

const BUSY: &str = "Something on this drive is still in use. Close it and try again";

/// For sticks, cards and discs.
fn media_out(c: char) -> Result<(), String> {
    const LOCK: u32 = 0x0009_0018;
    const DISMOUNT: u32 = 0x0009_0020;
    const REMOVAL: u32 = 0x002D_4804;
    const EJECT: u32 = 0x002D_4808;
    let h = volume(c, 0xC000_0000).or_else(|_| volume(c, 0x8000_0000)).map_err(|e| e.message())?;
    unsafe {
        let _ = FlushFileBuffers(h);
        let go = |code: u32, data: Option<u8>| {
            let mut got = 0u32;
            DeviceIoControl(h, code, data.as_ref().map(|d| d as *const u8 as *const c_void), data.is_some() as u32, None, 0, Some(&mut got), None)
        };
        let locked = (0..12).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(150));
            }
            go(LOCK, None).is_ok()
        });
        let r = if !locked { Err(BUSY.to_string()) } else { go(DISMOUNT, None).and_then(|_| go(REMOVAL, Some(0))).and_then(|_| go(EJECT, None)).map_err(|e| e.message()) };
        let _ = CloseHandle(h);
        r
    }
}

fn number_of(h: HANDLE) -> Option<u32> {
    let mut d = STORAGE_DEVICE_NUMBER::default();
    let mut n = 0;
    unsafe { DeviceIoControl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, 0, Some(&mut d as *mut _ as *mut c_void), std::mem::size_of_val(&d) as u32, Some(&mut n), None) }.ok()?;
    Some(d.DeviceNumber)
}

/// For whole USB disks: Windows closes every part of it and cuts the connection.
fn device_out(c: char) -> Result<(), String> {
    let h = volume(c, 0).map_err(|e| e.message())?;
    let number = number_of(h);
    unsafe {
        let _ = CloseHandle(h);
        let node = number.and_then(|n| disk_node(n)).ok_or("Windows doesn't know how to take this drive out")?;
        let mut up = 0;
        if CM_Get_Parent(&mut up, node, 0) != CR_SUCCESS {
            return Err("Windows doesn't know how to take this drive out".into());
        }
        for i in 0..4 {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(400));
            }
            let mut why = PNP_VETO_TYPE::default();
            let mut who = [0u16; 260];
            if CM_Request_Device_EjectW(up, Some(&mut why), Some(&mut who), 0) == CR_SUCCESS && why.0 == 0 {
                return Ok(());
            }
        }
        Err(BUSY.into())
    }
}
/// The device behind a disk number.
unsafe fn disk_node(number: u32) -> Option<u32> {
    let list = SetupDiGetClassDevsW(Some(&GUID_DEVINTERFACE_DISK), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
    let mut found = None;
    for i in 0.. {
        let mut one = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        if SetupDiEnumDeviceInterfaces(list, None, &GUID_DEVINTERFACE_DISK, i, &mut one).is_err() {
            break;
        }
        let mut b = [0u64; 256];
        let detail = b.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        let mut info = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        if SetupDiGetDeviceInterfaceDetailW(list, &one, Some(detail), std::mem::size_of_val(&b) as u32, None, Some(&mut info)).is_err() {
            continue;
        }
        let path = PCWSTR(std::ptr::addr_of!((*detail).DevicePath) as *const u16);
        let Ok(h) = CreateFileW(path, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None) else { continue };
        let n = number_of(h);
        let _ = CloseHandle(h);
        if n == Some(number) {
            found = Some(info.DevInst);
            break;
        }
    }
    let _ = SetupDiDestroyDeviceInfoList(list);
    found
}

/* Names and locks */

/// Asks Windows for the password of a BitLocker drive.
#[tauri::command(async)]
pub fn drive_unlock(path: PathBuf) -> Result<(), String> {
    ops::execute(&path, "unlock-bde", "", None)
}

/// Gives a drive another name. An empty one takes the name away.
#[tauri::command(async)]
pub fn drive_rename(app: AppHandle, path: PathBuf, name: String) -> Result<(), String> {
    let c = letter(&path.to_string_lossy()).ok_or("This isn't a drive")?;
    let name = name.trim();
    if name.chars().count() > 32 || name.chars().any(|c| c.is_control() || r#"*?/\|<>":+,.;=[]"#.contains(c)) {
        return Err("A drive's name has up to 32 letters, and none of * ? / \\ | < > \" : + , . ; = [ ]".into());
    }
    let (_, z) = root(c as u8 - b'A');
    let n: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let r = unsafe { SetVolumeLabelW(PCWSTR(z.as_ptr()), PCWSTR(n.as_ptr())) };
    let r = match r {
        // Built-in drives may only be named by an administrator. Windows asks.
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            let args = format!("-NoProfile -WindowStyle Hidden -Command \"Set-Volume -DriveLetter {c} -NewFileSystemLabel '{}'\"", name.replace('\'', "''"));
            ops::execute(std::path::Path::new("powershell.exe"), "runas", &args, None)
        }
        r => r.map_err(|e| e.message()),
    };
    std::thread::spawn(move || {
        for wait in [100, 1500, 3000] {
            std::thread::sleep(Duration::from_millis(wait));
            let _ = app.emit("drives", ());
        }
    });
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_system_drive() {
        let c = std::env::var("SystemDrive").unwrap();
        let d = probe(c.as_bytes()[0].to_ascii_uppercase() - b'A').unwrap();
        assert!(d.total > d.free && d.free > 0 && d.state.is_empty());
        assert!(!d.removable, "{d:?}");
        assert_eq!(letter(r"\\server\c"), None);
        assert_eq!(letter("d:"), Some('D'));
    }

    /// Finds the device behind the system disk, but only looks.
    #[test]
    fn finds_the_device_of_a_disk() {
        let c = std::env::var("SystemDrive").unwrap().chars().next().unwrap();
        let h = volume(c, 0).unwrap();
        let n = number_of(h).unwrap();
        unsafe {
            let _ = CloseHandle(h);
            assert!(disk_node(n).is_some());
        }
    }
}
