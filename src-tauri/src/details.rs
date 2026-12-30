//! What Windows knows about files and folders beyond name, size and date: values for
//! extra columns, the picture of a folder, libraries, and which folders are in the cloud.
use crate::ops;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToDouble, PropVariantToFileTime};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::System::Variant::{PSTF_UTC, VT_EMPTY, VT_FILETIME};
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};

/// What each file says for each of these Windows properties: the text to show, and a
/// number to sort by (milliseconds since 1970 for dates).
#[tauri::command(async)]
pub fn columns(paths: Vec<PathBuf>, names: Vec<String>) -> Vec<Vec<(String, f64)>> {
    ops::sta(move || unsafe {
        let keys: Vec<_> = names
            .iter()
            .map(|n| {
                let mut k = Default::default();
                PSGetPropertyKeyFromName(&HSTRING::from(n.as_str()), &mut k).ok().map(|_| k)
            })
            .collect();
        paths
            .iter()
            .map(|p| {
                // Reading a file that is only in the cloud would download it.
                let how = if crate::photos::away(p) { GPS_FASTPROPERTIESONLY } else { GPS_DEFAULT };
                let z = ops::z(p);
                let store = SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(PCWSTR(z.as_ptr()), None::<&IBindCtx>, how);
                let Ok(s) = store else { return vec![Default::default(); keys.len()] };
                keys.iter()
                    .map(|k| {
                        let Some(k) = k else { return Default::default() };
                        let Ok(mut v) = s.GetValue(k) else { return Default::default() };
                        let vt = v.Anonymous.Anonymous.vt;
                        let r = if vt == VT_EMPTY {
                            Default::default()
                        } else {
                            let n = if vt == VT_FILETIME {
                                PropVariantToFileTime(&v, PSTF_UTC).map_or(0.0, |t| crate::files::ms(((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64) as f64)
                            } else {
                                PropVariantToDouble(&v).unwrap_or(0.0)
                            };
                            let text = PSFormatForDisplayAlloc(k, &v, PDFF_DEFAULT).map_or(String::new(), |t| {
                                let s = String::from_utf16_lossy(t.as_wide());
                                CoTaskMemFree(Some(t.0 as *const _));
                                // Windows marks the direction of numbers with signs nobody sees.
                                s.chars().filter(|c| !('\u{200e}'..='\u{200f}').contains(c) && !('\u{202a}'..='\u{202e}').contains(c)).collect()
                            });
                            (text, n)
                        };
                        let _ = PropVariantClear(&mut v);
                        r
                    })
                    .collect()
            })
            .collect()
    })
}

/* Folders */

fn ini(b: &[u8]) -> String {
    match b.strip_prefix(&[0xFF, 0xFE]) {
        Some(r) => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)).into_owned(),
    }
}
/// Whether a folder was given an icon of its own.
fn has_icon(text: &str) -> bool {
    let of = |l: &str, k: &str| l.split_once('=').is_some_and(|(a, v)| a.trim().eq_ignore_ascii_case(k) && !v.trim().trim_matches(',').is_empty());
    text.lines().any(|l| of(l, "IconResource") || of(l, "IconFile"))
}

/// The picture of a folder: whether it has an icon of its own, and otherwise the first
/// photos and videos in it, with their dates.
#[tauri::command(async)]
pub fn folder_face(path: PathBuf, icon: bool, inside: bool) -> (bool, Vec<(PathBuf, i64)>) {
    use std::os::windows::fs::MetadataExt;
    if icon && std::fs::metadata(path.join("desktop.ini")).is_ok_and(|m| m.len() < 64 << 10) && std::fs::read(path.join("desktop.ini")).is_ok_and(|b| has_icon(&ini(&b))) {
        return (true, vec![]);
    }
    if !inside || crate::photos::away(&path) {
        return (false, vec![]);
    }
    let film = |p: &str| p.rsplit_once('.').is_some_and(|(_, e)| ["mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v"].contains(&e.to_ascii_lowercase().as_str()));
    let mut all = Vec::new();
    for e in std::fs::read_dir(&path).into_iter().flatten().flatten().take(600) {
        let n = e.file_name().to_string_lossy().into_owned();
        if !crate::thumbs::is_photo(&n) && !film(&n) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        // Hidden ones, and those that would have to be downloaded, are left out.
        if m.is_dir() || m.file_attributes() & (2 | 0x1000 | 0x44_0000) != 0 {
            continue;
        }
        all.push((e.path(), crate::files::ms(m.last_write_time() as i64)));
        if all.len() == 3 {
            break;
        }
    }
    (false, all)
}

/* Libraries */

#[derive(serde::Serialize)]
pub struct Library {
    name: String,
    folders: Vec<PathBuf>,
}

fn known(id: &str) -> Option<PathBuf> {
    let hex: String = id.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let g = GUID::from_u128(u128::from_str_radix(&hex, 16).ok().filter(|_| hex.len() == 32)?);
    unsafe {
        let p = SHGetKnownFolderPath(&g, KF_FLAG_DEFAULT, None).ok()?;
        let r = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const _));
        r
    }
}
fn folders_of(xml: &str) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for l in xml.split("<simpleLocation>").skip(1) {
        let Some(url) = l.split_once("<url>").and_then(|r| r.1.split_once("</url>")).map(|r| r.0.trim()) else { continue };
        let url = url.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">");
        let p = match url.strip_prefix("knownfolder:") {
            Some(id) => known(id),
            None => Some(PathBuf::from(url)),
        };
        v.extend(p.filter(|p| p.is_absolute() && !v.contains(p)));
    }
    v
}
/// The libraries of Windows, each with its folders.
#[tauri::command(async)]
pub fn libraries() -> Vec<Library> {
    let dir = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Libraries");
    let mut v: Vec<Library> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("library-ms")) {
                return None;
            }
            let folders = folders_of(&ini(&std::fs::read(&p).ok()?));
            (!folders.is_empty()).then(|| Library { name: p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), folders })
        })
        .collect();
    v.sort_by_key(|l| l.name.to_lowercase());
    v
}

/* The cloud */

/// Folders that OneDrive and others keep in step with the cloud.
fn roots() -> Vec<String> {
    use winreg::enums::*;
    static KEPT: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap();
    if let Some((_, v)) = kept.as_ref().filter(|k| k.0.elapsed() < Duration::from_secs(60)) {
        return v.clone();
    }
    let mut v: Vec<String> = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(|n| std::env::var(n).ok()).collect();
    if let Ok(k) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager") {
        for id in k.enum_keys().flatten() {
            if let Ok(u) = k.open_subkey(format!(r"{id}\UserSyncRoots")) {
                v.extend(u.enum_values().flatten().filter_map(|(n, _)| u.get_value::<String, _>(n).ok()));
            }
        }
    }
    v.iter_mut().for_each(|p| *p = p.trim_end_matches('\\').to_lowercase());
    v.retain(|p| p.len() > 3);
    v.sort();
    v.dedup();
    *kept = Some((Instant::now(), v.clone()));
    v
}
pub fn in_cloud(p: &Path) -> bool {
    let p = p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    roots().iter().any(|r| p.strip_prefix(r.as_str()).is_some_and(|x| x.is_empty() || x.starts_with('\\')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_libraries_and_icons() {
        let x = r"<searchConnectorDescriptionList><searchConnectorDescription><simpleLocation><url>knownfolder:{FDD39AD0-238F-46AF-ADB4-6C85480369C7}</url></simpleLocation></searchConnectorDescription><searchConnectorDescription><simpleLocation><url>C:\R&amp;D</url></simpleLocation></searchConnectorDescription></searchConnectorDescriptionList>";
        let v = folders_of(x);
        assert_eq!(v.len(), 2, "{v:?}");
        assert_eq!(v[1], PathBuf::from(r"C:\R&D"));
        assert!(has_icon("[.ShellClassInfo]\r\nIconResource=C:\\a.ico,0\r\n"));
        assert!(!has_icon("[.ShellClassInfo]\r\nIconResource=\r\nInfoTip=x"));
        assert!(!has_icon("[ViewState]\r\nMode="));
    }

    #[test]
    fn reads_columns() {
        let me = std::env::current_exe().unwrap();
        let v = columns(vec![me], vec!["System.Size".into(), "System.DateCreated".into(), "No.Such.Thing".into()]);
        assert!(v[0][0].1 > 1000.0 && !v[0][0].0.is_empty(), "{v:?}");
        assert!(v[0][1].1 > 1.6e12);
        assert_eq!(v[0][2], (String::new(), 0.0));
    }
}
