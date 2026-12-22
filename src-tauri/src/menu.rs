//! The Windows context menu as data, so Glide can draw it in its own style.
//!
//! A menu belongs to the thread that built it. Each session keeps that thread
//! alive until something is chosen or the menu closes.
use crate::ops;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, PCSTR, PSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(serde::Serialize, Default, Debug)]
pub struct Entry {
    /// Empty for a separator.
    label: String,
    id: u32,
    verb: String,
    icon: Option<String>,
    off: bool,
    /// Handle of a submenu, read when it is opened.
    sub: i64,
}

enum Ask {
    Sub(i64, Sender<Vec<Entry>>),
    Run(u32),
    Close,
}
static CURRENT: Mutex<Option<Sender<Ask>>> = Mutex::new(None);

thread_local!(static MENU: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) });

unsafe extern "system" fn menu_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        if let Some(c) = MENU.with(|c| c.borrow().clone()) {
            let _ = c.HandleMenuMsg(m, wp, lp);
            return LRESULT(0);
        }
    }
    DefWindowProcW(h, m, wp, lp)
}

/// Builds the menu for some items, or for the background of a folder.
pub fn open(paths: Vec<PathBuf>, folder: Option<PathBuf>) -> Vec<Entry> {
    close();
    let (tx, rx) = channel();
    let (out, first) = channel();
    *CURRENT.lock().unwrap() = Some(tx);
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _ = session(paths, folder, out, rx);
        MENU.with(|c| *c.borrow_mut() = None);
        windows::Win32::System::Ole::OleUninitialize();
    });
    // A hanging shell extension must not hang Glide.
    first.recv_timeout(Duration::from_secs(8)).unwrap_or_default()
}

/// Loads other programs' menu extensions, so the first real menu is quick too.
pub fn warm(folder: PathBuf) {
    std::thread::spawn(move || unsafe {
        std::thread::sleep(Duration::from_secs(2));
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        for (paths, dir) in [(vec![folder.clone()], None), (vec![], Some(folder))] {
            // Nobody listens, so each session ends as soon as it is built.
            let (_, rx) = channel();
            let _ = session(paths, dir, channel().0, rx);
        }
        // This thread stays, because leaving would unload the extensions again.
        loop {
            std::thread::park();
        }
    });
}

fn ask(a: Ask) {
    if let Some(t) = &*CURRENT.lock().unwrap() {
        let _ = t.send(a);
    }
}
pub fn close() {
    ask(Ask::Close);
}
pub fn run(id: u32) {
    ask(Ask::Run(id));
}
pub fn sub(handle: i64) -> Vec<Entry> {
    let (tx, rx) = channel();
    ask(Ask::Sub(handle, tx));
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
}

unsafe fn pump() {
    let mut m = MSG::default();
    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}

unsafe fn session(paths: Vec<PathBuf>, folder: Option<PathBuf>, out: Sender<Vec<Entry>>, rx: Receiver<Ask>) -> Result<()> {
    let module = HINSTANCE(GetModuleHandleW(None)?.0);
    let class = WNDCLASSW { lpfnWndProc: Some(menu_proc), hInstance: module, lpszClassName: w!("GlideMenu"), ..Default::default() };
    RegisterClassW(&class);
    let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GlideMenu"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None)?;
    let menu: IContextMenu = match &folder {
        Some(f) => ops::item(f)?.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject)?.CreateViewObject(hwnd)?,
        None => ops::array(&paths)?.BindToHandler(None, &BHID_SFUIObject)?,
    };
    let pop = CreatePopupMenu()?;
    let mut flags = CMF_NORMAL | CMF_CANRENAME;
    if GetAsyncKeyState(0x10) < 0 {
        flags |= CMF_EXTENDEDVERBS;
    }
    menu.QueryContextMenu(pop, 0, 1, 0x7FFF, flags).ok()?;
    MENU.with(|c| *c.borrow_mut() = menu.cast().ok());
    let _ = out.send(read(&menu, pop));
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Ask::Sub(h, tx)) => {
                let sub = HMENU(h as *mut _);
                // Extensions such as "Send to" only fill a submenu when told it is opening.
                let at = (0..GetMenuItemCount(Some(pop)).max(0)).find(|&i| GetSubMenu(pop, i) == sub).unwrap_or(0);
                if let Some(c) = MENU.with(|c| c.borrow().clone()) {
                    let _ = c.HandleMenuMsg(WM_INITMENUPOPUP, WPARAM(h as usize), LPARAM(at as isize));
                }
                pump();
                let _ = tx.send(read(&menu, sub));
            }
            Ok(Ask::Run(id)) => {
                let _ = SetForegroundWindow(hwnd);
                let dir: Option<PathBuf> = folder.clone().or_else(|| paths.first()?.parent().map(|p| p.into()));
                let (dw, da) = (dir.as_deref().map(ops::z), dir.map(|d| std::ffi::CString::new(d.to_string_lossy().as_bytes()).unwrap_or_default()));
                let i = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: 0x4000, // CMIC_MASK_UNICODE
                    hwnd,
                    lpVerb: PCSTR((id as usize - 1) as *const u8),
                    lpVerbW: windows::core::PCWSTR((id as usize - 1) as *const u16),
                    lpDirectory: da.as_ref().map_or(PCSTR::null(), |d| PCSTR(d.as_ptr() as *const u8)),
                    lpDirectoryW: dw.as_ref().map_or(windows::core::PCWSTR::null(), |d| windows::core::PCWSTR(d.as_ptr())),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                let _ = menu.InvokeCommand(&i as *const _ as *const CMINVOKECOMMANDINFO);
                // Dialogs opened by extensions may still live on this thread.
                let end = Instant::now() + Duration::from_secs(20);
                while Instant::now() < end {
                    pump();
                    std::thread::sleep(Duration::from_millis(10));
                }
                break;
            }
            Ok(Ask::Close) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => pump(),
        }
    }
    let _ = DestroyMenu(pop);
    let _ = DestroyWindow(hwnd);
    Ok(())
}

unsafe fn read(menu: &IContextMenu, h: HMENU) -> Vec<Entry> {
    use base64::Engine;
    let mut v: Vec<Entry> = Vec::new();
    for i in 0..GetMenuItemCount(Some(h)).max(0) as u32 {
        let mut text = [0u16; 260];
        let mut m = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_SUBMENU | MIIM_BITMAP,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            cch: 259,
            ..Default::default()
        };
        if GetMenuItemInfoW(h, i, true, &mut m).is_err() {
            continue;
        }
        if m.fType.0 & MFT_SEPARATOR.0 != 0 {
            if v.last().is_some_and(|e| !e.label.is_empty()) {
                v.push(Entry::default());
            }
            continue;
        }
        let raw = String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(0)]);
        let label = raw.split('\t').next().unwrap_or("").replace("&&", "\u{1}").replace('&', "").replace('\u{1}', "&").trim().to_string();
        if label.is_empty() {
            continue;
        }
        let mut verb = String::new();
        if m.hSubMenu.is_invalid() && (1..0x8000).contains(&m.wID) {
            let mut b = [0u8; 128];
            // Some extensions misbehave here, so only a clean answer counts.
            if menu.GetCommandString(m.wID as usize - 1, GCS_VERBA, None, PSTR(b.as_mut_ptr()), 127).is_ok() {
                verb = String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
            }
        }
        // Small values and -1 are system placeholders. Real handles may look negative.
        let bmp = m.hbmpItem;
        let icon = (bmp.0 as isize > 16 || (bmp.0 as isize) < -1).then(|| ops::bitmap(HBITMAP(bmp.0))).flatten();
        v.push(Entry {
            label,
            id: m.wID,
            verb,
            icon: icon.map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))),
            off: m.fState.0 & MFS_DISABLED.0 != 0,
            sub: m.hSubMenu.0 as i64,
        });
    }
    while v.last().is_some_and(|e| e.label.is_empty()) {
        v.pop();
    }
    v
}
