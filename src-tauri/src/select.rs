//! "Show in folder" of other programs. Windows opens the folder first and then
//! asks the window that shows it to select the file. Glide's window says it is
//! the one that shows the folder, and passes the file on.
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_core::IUnknownImpl;
use windows::core::{implement, Interface, IUnknown, BOOL, BSTR, GUID, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::{IOleWindow_Impl, OLEMENUGROUPWIDTHS};
use windows::Win32::System::Variant::{InitVariantFromBuffer, VARIANT};
use windows::Win32::UI::Controls::{LPFNSVADDPROPSHEETPAGE, TBBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

type Out<T> = windows::core::Result<T>;
fn no<T>() -> Out<T> {
    Err(E_NOTIMPL.into())
}

/// Answers as the window of a folder, but only knows how to select.
#[implement(IWebBrowserApp, IServiceProvider, IShellBrowser, IShellView)]
struct Shown {
    dir: PathBuf,
    hwnd: isize,
    told: Sender<PathBuf>,
    /// Windows has found this one.
    asked: Arc<AtomicBool>,
}

impl IDispatch_Impl for Shown_Impl {
    fn GetTypeInfoCount(&self) -> Out<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Out<ITypeInfo> {
        no()
    }
    fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> Out<()> {
        no()
    }
    fn Invoke(&self, _: i32, _: *const GUID, _: u32, _: DISPATCH_FLAGS, _: *const DISPPARAMS, _: *mut VARIANT, _: *mut EXCEPINFO, _: *mut u32) -> Out<()> {
        no()
    }
}
// Windows only talks to a window that could also be a browser. All it asks is which window.
impl IWebBrowser_Impl for Shown_Impl {
    fn GoBack(&self) -> Out<()> {
        no()
    }
    fn GoForward(&self) -> Out<()> {
        no()
    }
    fn GoHome(&self) -> Out<()> {
        no()
    }
    fn GoSearch(&self) -> Out<()> {
        no()
    }
    fn Navigate(&self, _: &BSTR, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT) -> Out<()> {
        no()
    }
    fn Refresh(&self) -> Out<()> {
        no()
    }
    fn Refresh2(&self, _: *const VARIANT) -> Out<()> {
        no()
    }
    fn Stop(&self) -> Out<()> {
        no()
    }
    fn Application(&self) -> Out<IDispatch> {
        no()
    }
    fn Parent(&self) -> Out<IDispatch> {
        no()
    }
    fn Container(&self) -> Out<IDispatch> {
        no()
    }
    fn Document(&self) -> Out<IDispatch> {
        self.to_interface::<IWebBrowserApp>().cast()
    }
    fn TopLevelContainer(&self) -> Out<VARIANT_BOOL> {
        no()
    }
    fn Type(&self) -> Out<BSTR> {
        no()
    }
    fn Left(&self) -> Out<i32> {
        no()
    }
    fn SetLeft(&self, _: i32) -> Out<()> {
        no()
    }
    fn Top(&self) -> Out<i32> {
        no()
    }
    fn SetTop(&self, _: i32) -> Out<()> {
        no()
    }
    fn Width(&self) -> Out<i32> {
        no()
    }
    fn SetWidth(&self, _: i32) -> Out<()> {
        no()
    }
    fn Height(&self) -> Out<i32> {
        no()
    }
    fn SetHeight(&self, _: i32) -> Out<()> {
        no()
    }
    fn LocationName(&self) -> Out<BSTR> {
        no()
    }
    fn LocationURL(&self) -> Out<BSTR> {
        no()
    }
    fn Busy(&self) -> Out<VARIANT_BOOL> {
        no()
    }
}
impl IWebBrowserApp_Impl for Shown_Impl {
    fn Quit(&self) -> Out<()> {
        no()
    }
    fn ClientToWindow(&self, _: *mut i32, _: *mut i32) -> Out<()> {
        no()
    }
    fn PutProperty(&self, _: &BSTR, _: &VARIANT) -> Out<()> {
        no()
    }
    fn GetProperty(&self, _: &BSTR) -> Out<VARIANT> {
        no()
    }
    fn Name(&self) -> Out<BSTR> {
        no()
    }
    fn HWND(&self) -> Out<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(self.hwnd))
    }
    fn FullName(&self) -> Out<BSTR> {
        no()
    }
    fn Path(&self) -> Out<BSTR> {
        no()
    }
    fn Visible(&self) -> Out<VARIANT_BOOL> {
        no()
    }
    fn SetVisible(&self, _: VARIANT_BOOL) -> Out<()> {
        no()
    }
    fn StatusBar(&self) -> Out<VARIANT_BOOL> {
        no()
    }
    fn SetStatusBar(&self, _: VARIANT_BOOL) -> Out<()> {
        no()
    }
    fn StatusText(&self) -> Out<BSTR> {
        no()
    }
    fn SetStatusText(&self, _: &BSTR) -> Out<()> {
        no()
    }
    fn ToolBar(&self) -> Out<i32> {
        no()
    }
    fn SetToolBar(&self, _: i32) -> Out<()> {
        no()
    }
    fn MenuBar(&self) -> Out<VARIANT_BOOL> {
        no()
    }
    fn SetMenuBar(&self, _: VARIANT_BOOL) -> Out<()> {
        no()
    }
    fn FullScreen(&self) -> Out<VARIANT_BOOL> {
        no()
    }
    fn SetFullScreen(&self, _: VARIANT_BOOL) -> Out<()> {
        no()
    }
}
impl IServiceProvider_Impl for Shown_Impl {
    fn QueryService(&self, _: *const GUID, riid: *const GUID, out: *mut *mut c_void) -> Out<()> {
        unsafe {
            let me: IUnknown = self.to_interface();
            me.query(riid, out).ok()
        }
    }
}
impl IOleWindow_Impl for Shown_Impl {
    fn GetWindow(&self) -> Out<HWND> {
        Ok(HWND(self.hwnd as *mut c_void))
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Out<()> {
        no()
    }
}
impl IShellBrowser_Impl for Shown_Impl {
    fn InsertMenusSB(&self, _: HMENU, _: *mut OLEMENUGROUPWIDTHS) -> Out<()> {
        no()
    }
    fn SetMenuSB(&self, _: HMENU, _: isize, _: HWND) -> Out<()> {
        no()
    }
    fn RemoveMenusSB(&self, _: HMENU) -> Out<()> {
        no()
    }
    fn SetStatusTextSB(&self, _: &PCWSTR) -> Out<()> {
        Ok(())
    }
    fn EnableModelessSB(&self, _: BOOL) -> Out<()> {
        Ok(())
    }
    fn TranslateAcceleratorSB(&self, _: *const MSG, _: u16) -> Out<()> {
        no()
    }
    fn BrowseObject(&self, _: *const ITEMIDLIST, _: u32) -> Out<()> {
        no()
    }
    fn GetViewStateStream(&self, _: u32) -> Out<IStream> {
        no()
    }
    fn GetControlWindow(&self, _: u32) -> Out<HWND> {
        no()
    }
    fn SendControlMsg(&self, _: u32, _: u32, _: WPARAM, _: LPARAM, _: *mut LRESULT) -> Out<()> {
        no()
    }
    fn QueryActiveShellView(&self) -> Out<IShellView> {
        Ok(self.to_interface())
    }
    fn OnViewWindowActive(&self, _: windows::core::Ref<'_, IShellView>) -> Out<()> {
        Ok(())
    }
    fn SetToolbarItems(&self, _: *const TBBUTTON, _: u32, _: u32) -> Out<()> {
        no()
    }
}
impl IShellView_Impl for Shown_Impl {
    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        E_NOTIMPL
    }
    fn EnableModeless(&self, _: BOOL) -> Out<()> {
        Ok(())
    }
    fn UIActivate(&self, _: u32) -> Out<()> {
        Ok(())
    }
    fn Refresh(&self) -> Out<()> {
        Ok(())
    }
    fn CreateViewWindow(&self, _: windows::core::Ref<'_, IShellView>, _: *const FOLDERSETTINGS, _: windows::core::Ref<'_, IShellBrowser>, _: *const RECT) -> Out<HWND> {
        no()
    }
    fn DestroyViewWindow(&self) -> Out<()> {
        no()
    }
    fn GetCurrentInfo(&self) -> Out<FOLDERSETTINGS> {
        no()
    }
    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Out<()> {
        no()
    }
    fn SaveViewState(&self) -> Out<()> {
        Ok(())
    }
    fn SelectItem(&self, item: *const ITEMIDLIST, _: u32) -> Out<()> {
        self.asked.store(true, SeqCst);
        if item.is_null() {
            return Ok(());
        }
        unsafe {
            // The item comes as a name inside the folder.
            let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(self.dir.as_path()), None)?;
            let folder: IShellFolder = folder.BindToHandler(None, &BHID_SFObject)?;
            let full: IShellItem = SHCreateItemWithParent(None, &folder, item)?;
            let n = full.GetDisplayName(SIGDN_FILESYSPATH)?;
            let p = n.to_string().map(PathBuf::from);
            CoTaskMemFree(Some(n.0 as *const c_void));
            if let Ok(p) = p {
                let _ = self.told.send(p);
            }
        }
        Ok(())
    }
    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut c_void) -> Out<()> {
        no()
    }
}

/// For a few seconds after `dir` was opened, waits to hear what to select there.
pub fn listen(dir: &Path, hwnd: isize, found: impl Fn(PathBuf) + Send + 'static) {
    let dir = dir.to_path_buf();
    let (tx, rx) = channel::<PathBuf>();
    std::thread::spawn(move || rx.into_iter().for_each(found));
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = run(&dir, hwnd, tx);
        CoUninitialize();
    });
}
unsafe fn run(dir: &Path, hwnd: isize, tx: Sender<PathBuf>) -> Out<()> {
    let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    let id = ILCreateFromPathW(&HSTRING::from(dir));
    if id.is_null() {
        return no();
    }
    let place = InitVariantFromBuffer(id as *const c_void, ILGetSize(Some(id)));
    ILFree(Some(id));
    let place = place?;
    let asked = Arc::new(AtomicBool::new(false));
    let me: IWebBrowserApp = Shown { dir: dir.to_path_buf(), hwnd, told: tx, asked: asked.clone() }.into();
    let cookie = all.Register(&me, hwnd as i32, SWC_BROWSER)?;
    let r = all.OnNavigate(cookie, &place);
    let start = Instant::now();
    let mut m = MSG::default();
    // Windows looks for the folder only at the moment a window is registered, and at
    // that moment this one had no folder yet. Without another one the program that
    // asked hangs for 20 seconds, and nothing is selected. It may also start to look
    // a little later than this, so it is told a few times.
    let mut nudges = [0u64, 40, 90, 160, 260, 400, 650, 1000, 1600, 2500, 4000].into_iter().peekable();
    while r.is_ok() && start.elapsed() < Duration::from_secs(8) {
        if nudges.next_if(|n| start.elapsed() >= Duration::from_millis(*n)).is_some() && !asked.load(SeqCst) {
            if let Ok(again) = all.Register(&me, hwnd as i32, SWC_BROWSER) {
                let _ = all.Revoke(again);
            }
        }
        let wait = nudges.peek().map_or(200, |n| n.saturating_sub(start.elapsed().as_millis() as u64).min(200) as u32);
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        MsgWaitForMultipleObjects(None, false, wait, QS_ALLINPUT);
    }
    let _ = all.Revoke(cookie);
    r
}
