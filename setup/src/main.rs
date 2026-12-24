#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Glide's installer and, built without `payload`, its uninstaller.
mod work;

use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, WebviewUrl, WebviewWindowBuilder};
use work::Res;

/// Name and contents of every file that is installed. Plain, so a virus scanner can look inside.
#[cfg(feature = "payload")]
const FILES: &[(&str, &[u8])] = &[
    ("glide.exe", include_bytes!("../../target/release/glide.exe")),
    ("uninstall.exe", include_bytes!("../../target/release/uninstall.exe")),
    #[cfg(target_env = "gnu")]
    ("WebView2Loader.dll", include_bytes!("../../target/release/WebView2Loader.dll")),
];
#[cfg(not(feature = "payload"))]
const FILES: &[(&str, &[u8])] = &[];
const REMOVES: bool = !cfg!(feature = "payload");

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    removes: bool,
    version: &'static str,
    old: Option<String>,
    dir: PathBuf,
    standard: bool,
    size: usize,
}
#[derive(Serialize, Clone)]
struct Step {
    text: &'static str,
    part: f64,
}

/// The uninstaller works from a copy, and is told where Glide is.
fn place() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    let told = args.iter().position(|a| a == "--from").and_then(|i| args.get(i + 1)).or_else(|| args.iter().find(|a| a.starts_with("/D="))).map(|s| PathBuf::from(s.trim_start_matches("/D=")));
    told.or_else(|| work::installed().map(|i| i.0)).unwrap_or_else(work::usual)
}

#[tauri::command]
fn info() -> Info {
    Info { removes: REMOVES, version: work::VERSION, old: work::installed().map(|i| i.1), dir: place(), standard: work::is_default().unwrap_or(true), size: FILES.iter().map(|f| f.1.len()).sum() }
}

fn put_all(dir: &Path, desktop: bool, standard: Option<bool>, step: &dyn Fn(&'static str, f64)) -> Res<bool> {
    if !dir.is_absolute() {
        return Err("Choose a folder for Glide".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("This folder can't be made: {e}"))?;
    step("Closing Glide if it is open", 0.0);
    let was = work::close(dir)?;
    let total: usize = FILES.iter().map(|f| f.1.len()).sum();
    let mut done = 0;
    for (name, bytes) in FILES {
        work::put(&dir.join(name), bytes, &mut |n| {
            done += n;
            step("Copying files", done as f64 / total.max(1) as f64 * 0.9);
        })?;
    }
    if cfg!(not(target_env = "gnu")) {
        // Earlier versions kept this beside them.
        let _ = std::fs::remove_file(dir.join("WebView2Loader.dll"));
    }
    step("Making shortcuts", 0.93);
    work::shortcuts(dir, desktop)?;
    if let Some(on) = standard {
        work::set_default(on)?;
    }
    work::register(dir, total as u64)?;
    work::tell_windows();
    step("Done", 1.0);
    Ok(was)
}

#[tauri::command(async)]
fn install(app: AppHandle, dir: PathBuf, desktop: bool, standard: bool) -> Res<()> {
    put_all(&dir, desktop, Some(standard), &|text, part| drop(app.emit("step", Step { text, part }))).map(|_| ())
}
#[tauri::command(async)]
fn uninstall(app: AppHandle, data: bool) -> Res<()> {
    let _ = app.emit("step", Step { text: "Closing Glide and cleaning up", part: 0.4 });
    work::remove(&place(), data)?;
    let _ = app.emit("step", Step { text: "Done", part: 1.0 });
    Ok(())
}
#[tauri::command]
fn launch(app: AppHandle, dir: PathBuf) -> Res<()> {
    std::process::Command::new(dir.join("glide.exe")).spawn().map_err(|e| format!("Glide could not be opened: {e}"))?;
    app.exit(0);
    Ok(())
}

/// The folders inside one, or the drives. For choosing where Glide goes.
#[tauri::command(async)]
fn folders(dir: Option<std::path::PathBuf>) -> Vec<(String, std::path::PathBuf)> {
    use std::os::windows::fs::MetadataExt;
    let Some(dir) = dir else {
        return ('A'..='Z').map(|c| format!("{c}:\\")).filter(|d| Path::new(d).is_dir()).map(|d| (d.clone(), d.into())).collect();
    };
    let Ok(all) = std::fs::read_dir(dir) else { return Vec::new() };
    // Hidden and system folders stay out.
    let mut l: Vec<_> = all.flatten().filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && m.file_attributes() & 6 == 0)).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    l.sort_by_key(|(n, _)| n.to_lowercase());
    l
}

/// A running program can't delete itself, so a copy in the temporary folder does it.
fn move_away(silent: bool) -> std::io::Result<()> {
    let me = std::env::current_exe()?;
    let to = std::env::temp_dir().join(format!("Glide uninstall {}", std::process::id()));
    std::fs::create_dir_all(&to)?;
    let exe = to.join("uninstall.exe");
    std::fs::copy(&me, &exe)?;
    let _ = std::fs::copy(me.with_file_name("WebView2Loader.dll"), to.join("WebView2Loader.dll"));
    let mut c = std::process::Command::new(exe);
    c.current_dir(&to).arg("--from").arg(me.parent().unwrap_or(Path::new("")));
    if silent {
        c.arg("/S");
    }
    c.spawn().map(|_| ())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a == "/S");
    if REMOVES && !args.iter().any(|a| a == "--from") && move_away(silent).is_ok() {
        return;
    }
    if silent {
        let r = if REMOVES { work::remove(&place(), false).map(|_| false) } else { put_all(&place(), false, None, &|_, _| {}) };
        match r {
            Ok(true) => drop(std::process::Command::new(place().join("glide.exe")).arg("--hidden").spawn()),
            Ok(false) => {}
            Err(_) => std::process::exit(1),
        }
        return;
    }
    let r = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![info, folders, install, uninstall, launch])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "setup", WebviewUrl::App("index.html".into()))
                .title(if REMOVES { "Remove Glide" } else { "Glide Setup" })
                .inner_size(720.0, 460.0)
                .resizable(false)
                .decorations(false)
                .shadow(true)
                .center()
                .data_directory(std::env::temp_dir().join("Glide setup"))
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(e) = r {
        use windows::{core::HSTRING, Win32::UI::WindowsAndMessaging::*};
        let text = format!("Glide needs Microsoft Edge WebView2, which is part of Windows 11. You can get it from microsoft.com.\n\n{e}");
        unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Glide Setup"), MB_ICONWARNING) };
    }
}