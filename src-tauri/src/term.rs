//! Terminals inside Glide's window: a shell behind a Windows pseudo console.
use crate::files::err;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use tauri::ipc::{Channel, Response};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Console::{ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::*;

type Res<T> = Result<T, String>;

struct Term {
    window: String,
    /// `None` once closed.
    con: Mutex<Option<HPCON>>,
    input: Mutex<std::fs::File>,
}
unsafe impl Send for Term {}
unsafe impl Sync for Term {}
impl Term {
    fn close(&self) {
        // Ends the shell and everything it started in this terminal.
        if let Some(c) = self.con.lock().unwrap().take() {
            unsafe { ClosePseudoConsole(c) };
        }
    }
}

static ALL: Mutex<Option<HashMap<u32, Arc<Term>>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn get(id: u32) -> Option<Arc<Term>> {
    ALL.lock().unwrap().as_ref()?.get(&id).cloned()
}

fn on_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_absolute() && p.is_file())
}

/// Name, program and kind of the shells on this PC, the best one first.
fn shells() -> Vec<(&'static str, PathBuf, &'static str)> {
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32");
    let mut v = Vec::new();
    if let Some(p) = on_path("pwsh.exe") {
        v.push(("PowerShell", p, "ps"));
    }
    let old = system.join("WindowsPowerShell\\v1.0\\powershell.exe");
    if old.exists() {
        v.push((if v.is_empty() { "PowerShell" } else { "Windows PowerShell" }, old, "ps"));
    }
    v.push(("Command Prompt", system.join("cmd.exe"), "cmd"));
    let programs = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_default();
    let bash = programs.join("Git\\bin\\bash.exe");
    if bash.exists() {
        v.push(("Git Bash", bash, "sh"));
    }
    v
}

#[tauri::command(async)]
pub fn term_shells() -> Vec<(&'static str, &'static str)> {
    shells().into_iter().map(|s| (s.0, s.2)).collect()
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}

/// Starts `exe` in `dir`. Returns the console, its two ends and the process.
fn launch(exe: &Path, args: &str, dir: &Path, cols: i16, rows: i16) -> windows::core::Result<(HPCON, std::fs::File, std::fs::File, PROCESS_INFORMATION)> {
    unsafe {
        let (mut in_r, mut in_w, mut out_r, mut out_w) = (HANDLE::default(), HANDLE::default(), HANDLE::default(), HANDLE::default());
        CreatePipe(&mut in_r, &mut in_w, None, 0)?;
        let input = std::fs::File::from(OwnedHandle::from_raw_handle(in_w.0));
        CreatePipe(&mut out_r, &mut out_w, None, 0)?;
        let output = std::fs::File::from(OwnedHandle::from_raw_handle(out_r.0));
        let con = CreatePseudoConsole(COORD { X: cols.max(2), Y: rows.max(1) }, in_r, out_w, 0);
        let _ = CloseHandle(in_r);
        let _ = CloseHandle(out_w);
        let con = con?;

        let mut bytes = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut bytes);
        let mut room = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr().cast());
        let mut pi = PROCESS_INFORMATION::default();
        let made = InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes).and_then(|_| {
            let r = UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, Some(con.0 as *const _), size_of::<HPCON>(), None, None).and_then(|_| {
                let mut si = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() };
                si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                // Empty handles on purpose: the shell must not get Glide's own.
                si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                let program = wide(exe.as_os_str());
                let mut line = wide(format!("\"{}\" {args}", exe.display()).as_ref());
                let at = wide(dir.as_os_str());
                CreateProcessW(PCWSTR(program.as_ptr()), Some(PWSTR(line.as_mut_ptr())), None, None, false, EXTENDED_STARTUPINFO_PRESENT, None, PCWSTR(at.as_ptr()), &si.StartupInfo, &mut pi)
            });
            DeleteProcThreadAttributeList(list);
            r
        });
        if let Err(e) = made {
            ClosePseudoConsole(con);
            return Err(e);
        }
        Ok((con, input, output, pi))
    }
}

/// What the shell writes goes to `out`. An empty message means that it ended.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn term_open(window: tauri::Window, dir: PathBuf, host: Option<String>, shell: usize, cols: i16, rows: i16, out: Channel<Response>) -> Res<u32> {
    let all = shells();
    let (_, exe, kind) = all.get(shell).or(all.first()).ok_or("No shell was found on this PC")?;
    let args = match *kind {
        "ps" => "-NoLogo",
        "sh" => "--login -i",
        _ => "",
    };
    let (exe, args, dir) = match host {
        // A shell on a server; `dir` is a folder there.
        Some(h) => {
            let (p, a) = crate::ssh::shell(&h, &dir.to_string_lossy())?;
            (p, a, std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default())
        }
        None => (exe.clone(), args.to_string(), dir),
    };
    let (con, input, mut output, pi) = launch(&exe, &args, &dir, cols, rows).map_err(|e| format!("The shell did not start: {}", e.message()))?;
    let id = NEXT.fetch_add(1, SeqCst);
    let term = Arc::new(Term { window: window.label().to_string(), con: Mutex::new(Some(con)), input: Mutex::new(input) });
    ALL.lock().unwrap().get_or_insert_default().insert(id, term.clone());
    std::thread::spawn(move || {
        let mut b = vec![0u8; 64 << 10];
        while let Ok(n) = output.read(&mut b) {
            if n == 0 || out.send(Response::new(b[..n].to_vec())).is_err() {
                break;
            }
        }
        let _ = out.send(Response::new(Vec::new()));
        // Windows may wait for the rest to be read before it closes the console.
        while output.read(&mut b).is_ok_and(|n| n > 0) {}
    });
    let process = pi.hProcess.0 as usize;
    unsafe {
        let _ = CloseHandle(pi.hThread);
    }
    std::thread::spawn(move || {
        let h = HANDLE(process as *mut _);
        unsafe {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
        term.close();
        ALL.lock().unwrap().as_mut().map(|a| a.remove(&id));
    });
    Ok(id)
}

#[tauri::command(async)]
pub fn term_write(id: u32, text: String) -> Res<()> {
    let t = get(id).ok_or("This terminal has ended")?;
    let r = t.input.lock().unwrap().write_all(text.as_bytes()).map_err(err);
    r
}

#[tauri::command(async)]
pub fn term_size(id: u32, cols: i16, rows: i16) {
    if let Some(t) = get(id) {
        if let Some(c) = *t.con.lock().unwrap() {
            let _ = unsafe { ResizePseudoConsole(c, COORD { X: cols.max(2), Y: rows.max(1) }) };
        }
    }
}

#[tauri::command(async)]
pub fn term_close(id: u32) {
    if let Some(t) = get(id) {
        t.close();
    }
}

/// A window was closed, or its page loaded again.
pub fn leave(window: &str) {
    let mine: Vec<Arc<Term>> = ALL.lock().unwrap().iter().flat_map(|a| a.values()).filter(|t| t.window == window).cloned().collect();
    std::thread::spawn(move || mine.iter().for_each(|t| t.close()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_a_shell() {
        let (_, exe, _) = shells().into_iter().find(|s| s.2 == "cmd").unwrap();
        let (con, mut input, mut output, pi) = launch(&exe, "/q", &std::env::temp_dir(), 100, 30).unwrap();
        input.write_all(b"set /a 1200+34\r\nexit\r\n").unwrap();
        let reader = std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = output.read_to_end(&mut all);
            String::from_utf8_lossy(&all).into_owned()
        });
        unsafe {
            assert_eq!(WaitForSingleObject(pi.hProcess, 20_000).0, 0);
            ResizePseudoConsole(con, COORD { X: 80, Y: 20 }).unwrap();
            ClosePseudoConsole(con);
        }
        let t = reader.join().unwrap();
        assert!(t.contains("1234"), "{t}");
    }
}
