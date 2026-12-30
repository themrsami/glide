//! Shell-backed operations: Recycle Bin, thumbnails, the Windows context menu,
//! dragging to other programs, and work that needs administrator rights.
use glide_engine::{Job, Op};
use std::collections::HashSet;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::{implement, w, Interface, Ref, Result, BOOL, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn z(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).chain([0]).collect()
}

/// Runs `f` on a fresh thread set up for shell calls.
pub fn sta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(move || unsafe {
        let _ = OleInitialize(None);
        let r = f();
        OleUninitialize();
        r
    })
    .join()
    .expect("shell thread")
}

pub fn item(p: &Path) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(PCWSTR(z(p).as_ptr()), None) }
}

fn fs_path(i: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let s = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let r = PathBuf::from(OsString::from_wide(s.as_wide()));
        CoTaskMemFree(Some(s.0 as *const c_void));
        Some(r)
    }
}

pub fn array(paths: &[PathBuf]) -> Result<IShellItemArray> {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = paths.iter().map(|p| ILCreateFromPathW(PCWSTR(z(p).as_ptr())) as *const _).filter(|p: &*const ITEMIDLIST| !p.is_null()).collect();
        let r = SHCreateShellItemArrayFromIDLists(&ids);
        ids.iter().for_each(|i| ILFree(Some(*i)));
        r
    }
}

pub fn items_of(a: &IShellItemArray) -> Option<Vec<PathBuf>> {
    unsafe { (0..a.GetCount().ok()?).map(|i| a.GetItemAt(i).ok().and_then(|x| fs_path(&x))).collect() }
}

/* Recycle Bin */

pub type Binned = Arc<Mutex<Vec<(PathBuf, PathBuf)>>>;

#[implement(IFileOperationProgressSink)]
struct Sink {
    job: *const Job,
    out: Binned,
    /// Lower-cased paths already dealt with, whatever the outcome.
    seen: Arc<Mutex<HashSet<String>>>,
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PreDeleteItem(&self, flags: u32, i: Ref<'_, IShellItem>) -> Result<()> {
        let job = unsafe { &*self.job };
        let p = i.as_ref().and_then(fs_path).unwrap_or_default();
        if !job.step(0, &p.file_name().unwrap_or_default().to_string_lossy()) {
            return Err(E_ABORT.into());
        }
        // Without this check Windows would silently delete for good.
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.seen.lock().unwrap().insert(key(&p));
            job.report(&p, "Can't go to the Recycle Bin. It is too large, or this drive has no bin");
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, i: Ref<'_, IShellItem>, hr: HRESULT, new: Ref<'_, IShellItem>) -> Result<()> {
        let job = unsafe { &*self.job };
        let p = i.as_ref().and_then(fs_path).unwrap_or_default();
        self.seen.lock().unwrap().insert(key(&p));
        match new.as_ref().and_then(fs_path) {
            Some(b) if hr.is_ok() => {
                self.out.lock().unwrap().push((p, b));
                job.step(1, "");
            }
            _ if hr.is_err() => {
                let m = match hr.0 as u32 {
                    0x80270024 | 0x80070020 | 0x80070021 => "In use by another program".into(),
                    0x80270021 | 0x80070005 | 0x80270022 => "Access denied".into(),
                    _ => hr.message(),
                };
                job.report(&p, &m)
            }
            _ => {
                job.step(1, "");
            }
        }
        Ok(())
    }
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<'_, IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<'_, IShellItem>, _: Ref<'_, IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<'_, IShellItem>, _: Ref<'_, IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<'_, IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<'_, IShellItem>, _: Ref<'_, IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<'_, IShellItem>, _: Ref<'_, IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<'_, IShellItem>) -> Result<()> { Ok(()) }
    fn PreNewItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<'_, IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// Sends items to the Recycle Bin. `out` collects where each one went, for undo.
pub fn recycle(paths: Vec<PathBuf>, out: Binned) -> Arc<Job> {
    Job::custom(Op::Recycle, paths.len() as u64, move |job| unsafe {
        let _ = OleInitialize(None);
        let run = || -> Result<()> {
            let seen = Arc::new(Mutex::new(HashSet::new()));
            let mut left = paths.clone();
            // A refused item ends the whole operation, so go again with what is left.
            while !left.is_empty() && !job.stopping() {
                let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
                op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_RECYCLEONDELETE)?;
                let sink: IFileOperationProgressSink = Sink { job, out: out.clone(), seen: seen.clone() }.into();
                op.Advise(&sink)?;
                let (there, gone): (Vec<_>, Vec<_>) = left.drain(..).partition(|p| p.symlink_metadata().is_ok());
                gone.iter().for_each(|p| job.report(p, "No longer exists"));
                if there.is_empty() {
                    break;
                }
                let r = op.DeleteItems(&array(&there)?).and_then(|_| op.PerformOperations());
                let before = there.len();
                left = there.into_iter().filter(|p| !seen.lock().unwrap().contains(&key(p))).collect();
                if left.len() == before {
                    let m = r.err().map_or("Could not be deleted".into(), |e| e.message());
                    if !job.stopping() {
                        left.iter().for_each(|p| job.report(p, &m));
                    }
                    break;
                }
            }
            Ok(())
        };
        if let Err(e) = run() {
            job.report(&paths[0], &e.message());
        }
        OleUninitialize();
    })
}

/// Puts recycled items back. Returns those that could not be restored.
pub fn restore(items: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {
    let mut bad = Vec::new();
    for (orig, bin) in items {
        let name = bin.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(d) = orig.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if orig.exists() || std::fs::rename(bin, orig).is_err() {
            bad.push(orig.clone());
        } else if let Some(rest) = name.strip_prefix("$R") {
            let _ = std::fs::remove_file(bin.with_file_name(format!("$I{rest}")));
        }
    }
    bad
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BinItem {
    pub original: PathBuf,
    pub bin: PathBuf,
    pub size: u64,
    pub deleted: i64,
    pub dir: bool,
}

/// Reads this user's Recycle Bin on every drive.
pub fn bin_list() -> Vec<BinItem> {
    let mut v = Vec::new();
    for d in b'A'..=b'Z' {
        let Ok(users) = std::fs::read_dir(format!("{}:\\$Recycle.Bin", d as char)) else { continue };
        for u in users.flatten() {
            let Ok(files) = std::fs::read_dir(u.path()) else { continue };
            for f in files.flatten() {
                let n = f.file_name().to_string_lossy().into_owned();
                let Some(rest) = n.strip_prefix("$I") else { continue };
                let bin = f.path().with_file_name(format!("$R{rest}"));
                let (Ok(b), Ok(m)) = (std::fs::read(f.path()), std::fs::symlink_metadata(&bin)) else { continue };
                let int = |at: usize| b.get(at..at + 8).map(|x| i64::from_le_bytes(x.try_into().unwrap()));
                let (Some(ver), Some(size), Some(deleted)) = (int(0), int(8), int(16)) else { continue };
                // Version 2 stores the name length first; version 1 is a fixed field.
                let w: Vec<u16> = b[if ver == 2 { 28 } else { 24 }.min(b.len())..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                v.push(BinItem { original: OsString::from_wide(&w).into(), bin, size: size as u64, deleted, dir: m.is_dir() });
            }
        }
    }
    v
}

pub fn bin_empty() {
    sta(|| unsafe {
        let _ = SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND);
    });
}

/* Administrator fallback */

/// Lets Windows do the job, including its permission prompt.
pub fn elevated(kind: &str, paths: Vec<PathBuf>, dest: PathBuf, name: String, owner: isize) -> std::result::Result<(), String> {
    let kind = kind.to_string();
    sta(move || unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // Glide has asked already, so Windows only shows its permission prompt,
        // and a warning if something can't go to the Recycle Bin.
        let how = match kind.as_str() {
            "delete" => FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING,
            "erase" => FOF_NOCONFIRMATION,
            _ => FOF_ALLOWUNDO,
        };
        op.SetOperationFlags(how | FOF_NOCONFIRMMKDIR | FOFX_SHOWELEVATIONPROMPT)?;
        op.SetOwnerWindow(HWND(owner as *mut c_void))?;
        match kind.as_str() {
            "copy" => op.CopyItems(&array(&paths)?, &item(&dest)?)?,
            "move" => op.MoveItems(&array(&paths)?, &item(&dest)?)?,
            "delete" | "erase" => op.DeleteItems(&array(&paths)?)?,
            "rename" => op.RenameItem(&item(&paths[0])?, &HSTRING::from(name), None)?,
            _ => op.NewItem(&item(&dest)?, FILE_ATTRIBUTE_DIRECTORY_U32, &HSTRING::from(name), None, None)?,
        }
        op.PerformOperations()
    })
    .map_err(|e: windows::core::Error| e.message())
}
const FILE_ATTRIBUTE_DIRECTORY_U32: u32 = 0x10;

/* Opening */

pub fn execute(path: &Path, verb: &str, args: &str, dir: Option<&Path>) -> std::result::Result<(), String> {
    let (p, verb, args) = (z(path), HSTRING::from(verb), HSTRING::from(args));
    let d = dir.map(z);
    sta(move || unsafe {
        let mut i = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC,
            lpVerb: if verb.is_empty() { PCWSTR::null() } else { PCWSTR(verb.as_ptr()) },
            lpFile: PCWSTR(p.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: d.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        match ShellExecuteExW(&mut i) {
            // Cancelled by the person: nothing to report.
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
            r => r.map_err(|e| e.message()),
        }
    })
}

/// The dialogs of this process that are open.
fn dialogs() -> HashSet<isize> {
    unsafe extern "system" fn one(h: HWND, to: LPARAM) -> BOOL {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == windows::Win32::System::Threading::GetCurrentProcessId() && crate::shell::class(h) == "#32770" && IsWindowVisible(h).as_bool() {
            (*(to.0 as *mut HashSet<isize>)).insert(h.0 as isize);
        }
        true.into()
    }
    let mut all = HashSet::new();
    let _ = unsafe { EnumWindows(Some(one), LPARAM(&mut all as *mut _ as isize)) };
    all
}

/// The properties sheet lives on its own thread until it is closed.
pub fn properties(paths: Vec<PathBuf>) {
    std::thread::spawn(move || unsafe {
        let before = dialogs();
        let _ = OleInitialize(None);
        let show = || -> Result<()> {
            let data: IDataObject = array(&paths)?.BindToHandler(None, &BHID_DataObject)?;
            SHMultiFileProperties(&data, 0)
        };
        if show().is_ok() {
            // The sheet runs on a thread of its own inside the shell. This one waits until
            // it is closed, and no longer.
            let start = std::time::Instant::now();
            let mut mine = HashSet::new();
            let mut m = MSG::default();
            loop {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
                let now = dialogs();
                if mine.is_empty() {
                    mine = now.difference(&before).copied().collect();
                    if mine.is_empty() && start.elapsed().as_secs() > 60 {
                        break;
                    }
                } else if mine.is_disjoint(&now) {
                    break;
                }
            }
        }
        OleUninitialize();
    });
}

/// Target of a shortcut.
pub fn shortcut(p: &Path) -> Option<PathBuf> {
    let p = z(p);
    sta(move || unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(p.as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let n = b.iter().position(|&c| c == 0)?;
        (n > 0).then(|| OsString::from_wide(&b[..n]).into())
    })
}

pub fn make_shortcut(target: &Path, at: &Path) -> std::result::Result<(), String> {
    let (t, a) = (z(target), z(at));
    sta(move || unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
        l.SetPath(PCWSTR(t.as_ptr()))?;
        l.cast::<IPersistFile>()?.Save(PCWSTR(a.as_ptr()), true)
    })
    .map_err(|e: windows::core::Error| e.message())
}

/// Computers on the network, or the shared folders of one.
pub fn shell_children(path: Option<String>) -> Vec<(String, String)> {
    sta(move || unsafe {
        let run = || -> Result<Vec<(String, String)>> {
            let root: IShellItem = match &path {
                Some(p) => item(Path::new(p))?,
                None => SHGetKnownFolderItem(&FOLDERID_NetworkFolder, KF_FLAG_DEFAULT, None)?,
            };
            let e: IEnumShellItems = root.BindToHandler(None, &BHID_EnumItems)?;
            let mut v = Vec::new();
            loop {
                let mut one = [None];
                if e.Next(&mut one, None).is_err() {
                    break;
                }
                let Some(i) = one[0].take() else { break };
                let text = |k| -> Option<String> {
                    let s = i.GetDisplayName(k).ok()?;
                    let r = s.to_string().ok();
                    CoTaskMemFree(Some(s.0 as *const c_void));
                    r
                };
                if let (Some(n), Some(p)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_DESKTOPABSOLUTEPARSING)) {
                    if p.starts_with("\\\\") {
                        v.push((n, p));
                    }
                }
            }
            Ok(v)
        };
        run().unwrap_or_default()
    })
}

/* Dragging out */

/// What a drop in Glide would do now, as the number of the pointer in ole32.dll. 0 is not known.
pub static SAYS: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

#[implement(IDropSource)]
struct Source {
    right: bool,
}
#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        let (mine, other) = if self.right { (MK_RBUTTON.0, MK_LBUTTON.0) } else { (MK_LBUTTON.0, MK_RBUTTON.0) };
        // The other button calls it off, as in File Explorer.
        if esc.as_bool() || keys.0 & other != 0 {
            DRAGDROP_S_CANCEL
        } else if keys.0 & mine == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        // A page always answers "copy", also where Glide will move.
        let says = SAYS.load(std::sync::atomic::Ordering::SeqCst);
        unsafe {
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            let mut pid = 0;
            GetWindowThreadProcessId(GetAncestor(WindowFromPoint(at), GA_ROOT), Some(&mut pid));
            if says != 0 && pid == windows::Win32::System::Threading::GetCurrentProcessId() {
                let ole = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("ole32.dll")).unwrap_or_default();
                if let Ok(c) = LoadCursorW(Some(HINSTANCE(ole.0)), PCWSTR(says as usize as *const u16)) {
                    SetCursor(Some(c));
                    return S_OK;
                }
            }
        }
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Starts a system drag. Must run on the window's own thread; returns on drop.
pub fn drag(paths: &[PathBuf], right: bool) {
    SAYS.store(0, std::sync::atomic::Ordering::SeqCst);
    unsafe {
        let go = || -> Result<()> {
            let data: IDataObject = array(paths)?.BindToHandler(None, &BHID_DataObject)?;
            if let Ok(h) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_ALL) {
                let _ = h.InitializeFromWindow(None, None, &data);
            }
            let src: IDropSource = Source { right }.into();
            let mut e = DROPEFFECT_NONE;
            DoDragDrop(&data, &src, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &mut e).ok()
        };
        let _ = go();
    }
}

/* Icons and shell pictures */

/// The picture of a file, only if Windows has it already.
pub fn render_kept(path: &str, size: i32) -> Option<Vec<u8>> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(z(Path::new(path)).as_ptr()), None).ok()?;
        let bmp = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY).ok()?;
        let r = bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        r
    }
}

pub fn render(path: &str, size: i32, icon: bool) -> Option<Vec<u8>> {
    unsafe {
        let f: IShellItemImageFactory = if let Some(ext) = path.strip_prefix("*") {
            // By type alone: no file needs to exist.
            let fd = windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW { dwFileAttributes: 0x80, ..Default::default() };
            let bind: IBindCtx = CreateBindCtx(0).ok()?;
            let data: IFileSystemBindData = FindData(fd).into();
            bind.RegisterObjectParam(w!("File System Bind Data"), &data).ok()?;
            let p = z(Path::new(&format!("C:\\glide-type{ext}")));
            SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), &bind).ok()?
        } else {
            SHCreateItemFromParsingName(PCWSTR(z(Path::new(path)).as_ptr()), None).ok()?
        };
        let bmp = f.GetImage(SIZE { cx: size, cy: size }, if icon { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY }).ok()?;
        let r = bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        r
    }
}

/// Whether a program or shortcut shows something other than a stock Windows icon.
pub fn has_logo(path: &str) -> bool {
    use windows::Win32::System::Com::{IPersistFile, STGM_READ};
    let count = |p: &[u16]| unsafe { ExtractIconExW(PCWSTR(p.as_ptr()), -1, None, None, 0) } > 0;
    if !path.to_lowercase().ends_with(".lnk") {
        return count(&z(Path::new(path)));
    }
    let look = || -> windows::core::Result<bool> {
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
            l.cast::<IPersistFile>()?.Load(PCWSTR(z(Path::new(path)).as_ptr()), STGM_READ)?;
            let (mut b, mut at) = ([0u16; 1024], 0);
            let _ = l.GetIconLocation(&mut b, &mut at);
            if b[0] == 0 {
                l.GetPath(&mut b, std::ptr::null_mut(), 0)?;
            }
            let s = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
            // Store apps have neither, but Windows knows their logo.
            if s.is_empty() {
                return Ok(true);
            }
            let stock = ["shell32.dll", "imageres.dll", "explorer.exe", "ddores.dll"].iter().any(|d| s.ends_with(d));
            Ok(!stock && (s.ends_with(".ico") || s.ends_with(".exe") || s.ends_with(".dll")))
        }
    };
    look().unwrap_or(false)
}

/// A Windows bitmap as PNG.
pub fn bitmap(bmp: HBITMAP) -> Option<Vec<u8>> {
    unsafe {
        let mut b = BITMAP::default();
        GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut c_void));
        let (wd, ht) = (b.bmWidth, b.bmHeight);
        if wd <= 0 || ht <= 0 {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: wd, biHeight: -ht, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut px = vec![0u8; (wd * ht * 4) as usize];
        let dc = CreateCompatibleDC(None);
        GetDIBits(dc, bmp, 0, ht as u32, Some(px.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        let opaque = px.chunks_exact(4).all(|p| p[3] == 0);
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            if opaque {
                p[3] = 255;
            } else if p[3] != 0 && p[3] != 255 {
                let a = p[3] as u32;
                (0..3).for_each(|i| p[i] = (p[i] as u32 * 255 / a).min(255) as u8);
            }
        }
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, wd as u32, ht as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_compression(png::Compression::Fast);
        e.write_header().ok()?.write_image_data(&px).ok()?;
        Some(out)
    }
}

#[implement(IFileSystemBindData)]
struct FindData(windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW);
#[allow(non_snake_case)]
impl IFileSystemBindData_Impl for FindData_Impl {
    fn SetFindData(&self, _: *const windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW) -> Result<()> { Ok(()) }
    fn GetFindData(&self, p: *mut windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW) -> Result<()> {
        unsafe { *p = self.0 };
        Ok(())
    }
}
