//! What the installer and the uninstaller do on the PC. No window code in here,
//! nothing outside the user's own folders and registry, no administrator rights.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{IShellLinkW, SHChangeNotify, ShellLink, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glide";
const HOME: &str = "https://github.com/themrsami/glide";

pub type Res<T> = Result<T, String>;
fn say(what: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}
fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}
fn env(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_default())
}

/// Where Glide is, and which version, when it is installed.
pub fn installed() -> Option<(PathBuf, String)> {
    let k = hkcu().open_subkey(UNINSTALL).ok()?;
    let dir: String = k.get_value("InstallLocation").ok()?;
    let dir = PathBuf::from(dir.trim_matches('"'));
    dir.join("glide.exe").is_file().then(|| (dir, k.get_value("DisplayVersion").unwrap_or_default()))
}
pub fn usual() -> PathBuf {
    env("LOCALAPPDATA").join("Glide")
}

/// A program that runs can't be opened for writing.
fn running(exe: &Path) -> bool {
    exe.is_file() && std::fs::OpenOptions::new().write(true).open(exe).is_err()
}
/// Asks a running Glide to leave. It finishes copies in progress first.
pub fn close(dir: &Path) -> Res<bool> {
    let exe = dir.join("glide.exe");
    if !running(&exe) {
        return Ok(false);
    }
    std::process::Command::new(&exe).arg("--quit").spawn().map_err(say("Glide could not be asked to close"))?;
    let end = Instant::now() + Duration::from_secs(600);
    while running(&exe) {
        if Instant::now() > end {
            return Err("Glide is still working on your files. Try again when it is done".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(true)
}

/// Written beside the old file first, so a full drive never leaves half a program.
pub fn put(to: &Path, bytes: &[u8], done: &mut dyn FnMut(usize)) -> Res<()> {
    let new = to.with_extension("new");
    let mut f = std::fs::File::create(&new).map_err(say("This folder can't be written to"))?;
    for part in bytes.chunks(1 << 20) {
        f.write_all(part).map_err(say("The file could not be written"))?;
        done(part.len());
    }
    f.sync_all().map_err(say("The file could not be written"))?;
    drop(f);
    std::fs::rename(&new, to).map_err(say("The old version could not be replaced"))
}

fn shortcut(at: &Path, exe: &Path, args: &str) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetArguments(&HSTRING::from(args))?;
        l.SetIconLocation(&HSTRING::from(exe), 0)?;
        l.SetDescription(&HSTRING::from("A fast file manager"))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
    }
}
fn desktop() -> PathBuf {
    // The desktop may live in OneDrive.
    hkcu().open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders").and_then(|k| k.get_value::<String, _>("Desktop")).map_or_else(|_| env("USERPROFILE").join("Desktop"), PathBuf::from)
}
fn menu(part: &str) -> PathBuf {
    env("APPDATA").join(r"Microsoft\Windows").join(part).join("Glide.lnk")
}

pub fn shortcuts(dir: &Path, on_desktop: bool) -> Res<()> {
    let exe = dir.join("glide.exe");
    let e = |e: windows::core::Error| format!("The shortcut could not be made: {}", e.message());
    shortcut(&menu(r"Start Menu\Programs"), &exe, "").map_err(e)?;
    shortcut(&menu("SendTo"), &exe, "--send").map_err(e)?;
    if on_desktop {
        shortcut(&desktop().join("Glide.lnk"), &exe, "").map_err(e)?;
    }
    Ok(())
}

pub fn register(dir: &Path, bytes: u64) -> Res<()> {
    let go = || -> std::io::Result<()> {
        let (k, _) = hkcu().create_subkey(UNINSTALL)?;
        let un = dir.join("uninstall.exe");
        for (n, v) in [("DisplayName", "Glide".to_string()), ("DisplayVersion", VERSION.into()), ("Publisher", "Usama".into()), ("DisplayIcon", dir.join("glide.exe").display().to_string()), ("InstallLocation", dir.display().to_string()), ("UninstallString", format!("\"{}\"", un.display())), ("QuietUninstallString", format!("\"{}\" /S", un.display())), ("URLInfoAbout", HOME.into())] {
            k.set_value(n, &v)?;
        }
        k.set_value("NoModify", &1u32)?;
        k.set_value("NoRepair", &1u32)?;
        k.set_value("EstimatedSize", &((bytes / 1024) as u32))
    };
    go().map_err(say("Windows would not list Glide among its programs"))
}
fn config() -> PathBuf {
    env("APPDATA").join("app.glide.copier")
}
/// Whether folders open in Glide now. None before Glide was ever used.
pub fn is_default() -> Option<bool> {
    let b = std::fs::read(config().join("settings.json")).ok()?;
    serde_json::from_slice::<serde_json::Value>(&b).ok()?["openFolders"].as_bool()
}
/// Glide reads this when it starts, and then tells Windows itself.
pub fn set_default(on: bool) -> Res<()> {
    if is_default() == Some(on) {
        return Ok(());
    }
    let file = config().join("settings.json");
    let mut v = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    v["openFolders"] = on.into();
    v["isDefault"] = on.into();
    std::fs::create_dir_all(config()).and_then(|_| std::fs::write(&file, serde_json::to_vec_pretty(&v).unwrap())).map_err(say("The settings could not be saved"))?;
    if !on {
        leave_windows(None);
    }
    Ok(())
}

/// Takes Glide out of File Explorer again. Entries of other programs are left alone.
fn leave_windows(dir: Option<&Path>) {
    let k = hkcu();
    for f in [r"Software\Classes\Directory\shell", r"Software\Classes\Drive\shell"] {
        if let Ok(s) = k.open_subkey_with_flags(f, winreg::enums::KEY_ALL_ACCESS) {
            if s.get_value::<String, _>("").is_ok_and(|v| v == "GlideOpen") {
                let _ = s.delete_value("");
            }
            let _ = s.delete_subkey_all("GlideOpen");
            let _ = s.delete_subkey_all("Glide");
        }
    }
    let _ = k.delete_subkey_all(r"Software\Classes\Directory\Background\shell\Glide");
    const BUTTON: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
    let ours = k.open_subkey(format!(r"{BUTTON}\shell\opennewwindow\command")).and_then(|c| c.get_value::<String, _>("")).is_ok_and(|v| v.to_lowercase().contains(r"glide.exe"));
    if ours {
        let _ = k.delete_subkey_all(BUTTON);
    }
    if dir.is_some() {
        if let Ok(r) = k.open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", winreg::enums::KEY_ALL_ACCESS) {
            let _ = r.delete_value("Glide");
        }
    }
    tell_windows();
}
pub fn tell_windows() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Removes only what the installer put there. A folder with other files in it stays.
pub fn remove(dir: &Path, with_data: bool) -> Res<()> {
    close(dir)?;
    let exe = dir.join("glide.exe");
    if exe.exists() {
        std::fs::remove_file(&exe).map_err(say("Glide could not be removed"))?;
    }
    leave_windows(Some(dir));
    for l in [menu(r"Start Menu\Programs"), menu("SendTo"), desktop().join("Glide.lnk")] {
        let _ = std::fs::remove_file(l);
    }
    // The uninstaller that was started may need a moment to end.
    for f in ["WebView2Loader.dll", "uninstall.exe"] {
        let f = dir.join(f);
        for _ in 0..40 {
            if !f.exists() || std::fs::remove_file(&f).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = std::fs::remove_dir(dir);
    let _ = hkcu().delete_subkey_all(UNINSTALL);
    if with_data {
        let _ = std::fs::remove_dir_all(config());
        let _ = std::fs::remove_dir_all(env("LOCALAPPDATA").join("app.glide.copier"));
    }
    Ok(())
}