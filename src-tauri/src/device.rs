//! Phones and cameras on a USB cable. They have no drive letter, so Windows' shell reads
//! and writes them. Also Windows' own Share window.
use crate::ops;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, WebviewWindow};
use windows::core::{Interface, Result as Win, HSTRING, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::*;

type Res<T> = Result<T, String>;

unsafe fn text(s: Win<PWSTR>) -> Option<String> {
    let s = s.ok()?;
    let r = s.to_string().ok();
    CoTaskMemFree(Some(s.0 as *const _));
    r
}
unsafe fn children(of: &IShellItem) -> Win<Vec<IShellItem>> {
    let e: IEnumShellItems = of.BindToHandler(None, &BHID_EnumItems)?;
    let mut v = Vec::new();
    loop {
        let mut some = [const { None }; 64];
        let mut n = 0;
        let _ = e.Next(&mut some, Some(&mut n));
        if n == 0 {
            return Ok(v);
        }
        v.extend(some.into_iter().flatten());
    }
}

/// Where the address of the device itself ends, when `p` lies on one.
fn device_end(p: &str) -> Option<usize> {
    if !p.starts_with("::{") {
        return None;
    }
    let from = p.find(r"\\?\")? + 4;
    Some(p[from..].find('\\').map_or(p.len(), |i| from + i))
}
/// The item at an address. Windows gives out addresses of what is on a phone, but takes
/// only that of the phone itself, so the way from there is gone step by step.
unsafe fn item(p: &Path) -> Win<IShellItem> {
    let Some((whole, end)) = p.to_str().and_then(|s| Some((s, device_end(s)?))) else { return ops::item(p) };
    let mut at = ops::item(Path::new(&whole[..end]))?;
    for (k, name) in whole[end..].split('\\').filter(|n| !n.is_empty()).enumerate() {
        at = match SHCreateItemFromRelativeName(&at, &HSTRING::from(name), None) {
            Ok(i) => i,
            // A storage is not found by its name either, only by looking at all of them.
            Err(e) if k > 0 => return Err(e),
            Err(e) => children(&at)?.into_iter().find(|i| text(i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)).is_some_and(|n| n == name)).ok_or(e)?,
        };
    }
    Ok(at)
}

/// Phones and cameras that are connected: name and address.
#[tauri::command(async)]
pub fn devices() -> Vec<(String, String)> {
    ops::sta(|| unsafe {
        let look = || -> Win<Vec<(String, String)>> {
            let pc: IShellItem = SHGetKnownFolderItem(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None)?;
            Ok(children(&pc)?
                .into_iter()
                .filter_map(|i| {
                    let path = text(i.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))?;
                    // Drives have a path of their own; what is left is a device or a place of a program.
                    let folder = i.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
                    (folder && path.contains(r"\\?\")).then_some((text(i.GetDisplayName(SIGDN_NORMALDISPLAY))?, path))
                })
                .collect())
        };
        look().unwrap_or_default()
    })
}

#[derive(serde::Serialize, Default)]
pub struct Listed {
    names: Vec<String>,
    paths: Vec<String>,
    sizes: Vec<u64>,
    times: Vec<i64>,
    flags: Vec<u8>,
}

#[tauri::command(async)]
pub fn device_list(path: PathBuf) -> Res<Listed> {
    ops::sta(move || unsafe {
        let mut l = Listed::default();
        let (mut size, mut date, mut file) = Default::default();
        let _ = PSGetPropertyKeyFromName(&HSTRING::from("System.FileName"), &mut file);
        let _ = PSGetPropertyKeyFromName(&HSTRING::from("System.Size"), &mut size);
        let _ = PSGetPropertyKeyFromName(&HSTRING::from("System.DateModified"), &mut date);
        for i in item(&path).and_then(|i| children(&i))? {
            let (Some(name), Some(path)) = (text(i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)), text(i.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))) else { continue };
            // On a phone the parsing name is a code, and the name people see is the other one.
            let more = i.cast::<IShellItem2>().ok();
            let own = more.as_ref().and_then(|m| text(m.GetString(&file))).filter(|n| !n.is_empty());
            let shown = own.or_else(|| text(i.GetDisplayName(SIGDN_PARENTRELATIVEEDITING))).unwrap_or(name);
            let a = i.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM).map_or(0, |a| a.0);
            // A ZIP counts as a folder too, but it can be read as a file.
            let dir = a & SFGAO_FOLDER.0 != 0 && a & SFGAO_STREAM.0 == 0;
            l.sizes.push(more.as_ref().filter(|_| !dir).and_then(|m| m.GetUInt64(&size).ok()).unwrap_or(0));
            l.times.push(more.and_then(|m| m.GetFileTime(&date).ok()).map_or(0, |t| crate::files::ms(((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64)));
            l.flags.push(dir as u8);
            l.names.push(shown);
            l.paths.push(path);
        }
        Ok(l)
    })
    .map_err(|e: windows::core::Error| match e.code().0 as u32 {
        0x8007_0002 | 0x8007_001F | 0x8007_048F => "This is not there any more. Check that the device is connected".into(),
        0x8007_0005 => "The device doesn't allow this. Unlock it and allow it to share files".into(),
        _ => format!("This could not be read from the device: {}", e.message()),
    })
}

/// Copies between a device and a folder here, either way, or deletes on the device.
/// Windows shows the progress and asks about names that are taken.
fn run(what: &'static str, paths: Vec<PathBuf>, dest: PathBuf, owner: isize) -> Res<()> {
    ops::sta(move || unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOperationFlags(FOF_NOCONFIRMMKDIR | if what == "delete" { FOF_NOCONFIRMATION } else { Default::default() })?;
        if owner != 0 {
            op.SetOwnerWindow(HWND(owner as *mut _))?;
        } else {
            op.SetOperationFlags(FOF_NOCONFIRMMKDIR | FOF_NOCONFIRMATION | FOF_SILENT)?;
        }
        let to = if what == "delete" { None } else { Some(item(&dest)?) };
        for p in &paths {
            let i = item(p)?;
            match &to {
                Some(d) => op.CopyItem(&i, d, None, None)?,
                None => op.DeleteItem(&i, None)?,
            }
        }
        op.PerformOperations()?;
        Ok(op.GetAnyOperationsAborted()?.as_bool())
    })
    .map_err(|e: windows::core::Error| e.message())
    .and_then(|stopped| if stopped { Err("Stopped before everything was done".into()) } else { Ok(()) })
}
#[tauri::command(async)]
pub fn device_copy(win: WebviewWindow, paths: Vec<PathBuf>, dest: PathBuf) -> Res<()> {
    run("copy", paths, dest, win.hwnd().map_or(0, |h| h.0 as isize))
}
#[tauri::command(async)]
pub fn device_delete(win: WebviewWindow, paths: Vec<PathBuf>) -> Res<()> {
    run("delete", paths, PathBuf::new(), win.hwnd().map_or(0, |h| h.0 as isize))
}

/// Brings files to a temporary folder, to open or drag them, and gives their paths.
#[tauri::command(async)]
pub fn device_take(win: WebviewWindow, paths: Vec<PathBuf>) -> Res<Vec<PathBuf>> {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    static TURN: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join("Glide device").join(format!("{}-{}", std::process::id(), TURN.fetch_add(1, SeqCst)));
    std::fs::create_dir_all(&dir).map_err(crate::files::err)?;
    run("copy", paths, dir.clone(), win.hwnd().map_or(0, |h| h.0 as isize))?;
    Ok(std::fs::read_dir(&dir).map_err(crate::files::err)?.flatten().map(|e| e.path()).collect())
}
/// What was brought here before is not needed after a restart.
pub fn tidy() {
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("Glide device"));
}

/* Windows' Share window */

/// Opens the Share window of Windows, with mail, nearby PCs and the apps that take files.
#[tauri::command(async)]
pub fn share_windows(app: AppHandle, win: WebviewWindow, paths: Vec<PathBuf>) -> Res<()> {
    use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
    static BEFORE: Mutex<Option<i64>> = Mutex::new(None);
    /// Files and folders of Windows may be used from any thread.
    struct Items(Vec<Option<IStorageItem>>);
    unsafe impl Send for Items {}
    unsafe impl Sync for Items {}
    impl Items {
        fn all(&self) -> windows_collections::IIterable<IStorageItem> {
            self.0.clone().into()
        }
    }
    let mut items = Items(Vec::new());
    for p in &paths {
        let h = HSTRING::from(p.as_os_str());
        let i = if p.is_dir() { StorageFolder::GetFolderFromPathAsync(&h).and_then(|f| f.get()).and_then(|f| f.cast()) } else { StorageFile::GetFileFromPathAsync(&h).and_then(|f| f.get()).and_then(|f| f.cast()) };
        items.0.push(Some(i.map_err(|e| e.message())?));
    }
    let title = if paths.len() == 1 { paths[0].file_name().unwrap_or_default().to_string_lossy().into_owned() } else { format!("{} items", paths.len()) };
    let hwnd = win.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let show = || -> Win<()> {
            let h = HWND(hwnd as *mut _);
            let by = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
            unsafe {
                let m: DataTransferManager = by.GetForWindow(h)?;
                let mut before = BEFORE.lock().unwrap();
                if let Some(t) = before.take() {
                    let _ = m.RemoveDataRequested(t);
                }
                let on = TypedEventHandler::new(move |_: windows::core::Ref<DataTransferManager>, a: windows::core::Ref<DataRequestedEventArgs>| {
                    let d = a.ok()?.Request()?.Data()?;
                    d.Properties()?.SetTitle(&HSTRING::from(title.as_str()))?;
                    d.SetStorageItemsReadOnly(&items.all())
                });
                *before = Some(m.DataRequested(&on)?);
                by.ShowShareUIForWindow(h)
            }
        };
        let _ = tx.send(show().map_err(|e| e.message()));
    })
    .map_err(|e| e.to_string())?;
    rx.recv().unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder here has an address of the same kind as one on a phone.
    #[test]
    fn lists_and_copies_through_the_shell() {
        let d = std::env::temp_dir().join(format!("glide-device-{}", std::process::id()));
        let (a, b) = (d.join("a"), d.join("b"));
        std::fs::create_dir_all(a.join("inner")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("photo.jpg"), [7u8; 321]).unwrap();
        std::fs::write(a.join("pack.zip"), b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let l = device_list(a.clone()).unwrap();
        let at = |n: &str| l.names.iter().position(|x| x.to_lowercase().starts_with(n)).unwrap();
        assert_eq!((l.names.len(), l.flags[at("inner")], l.flags[at("pack")], l.sizes[at("photo")]), (3, 1, 0, 321));
        assert!(l.times[at("photo")] > 1_600_000_000_000);
        run("copy", vec![PathBuf::from(&l.paths[at("photo")])], b.clone(), 0).unwrap();
        assert_eq!(std::fs::read(b.join("photo.jpg")).unwrap().len(), 321);
        run("delete", vec![b.join("photo.jpg")], PathBuf::new(), 0).unwrap();
        assert!(!b.join("photo.jpg").exists());
        assert!(device_list(d.join("gone")).is_err());
        // What Windows says a phone, its storage and a folder there are called.
        let phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8&pid_6860#1#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
        for more in ["", r"\SID-{10001,,246014803968}", r"\SID-{10001,,246014803968}\{00000000-0000-0000-0000-000000000001}"] {
            assert_eq!(device_end(&format!("{phone}{more}")), Some(phone.len()));
        }
        assert_eq!((device_end(r"\\?\C:\a"), device_end(r"C:\a")), (None, None));
        let _ = devices();
        std::fs::remove_dir_all(d).unwrap();
    }
}
