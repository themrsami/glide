//! Text files for the editor, and the closed-off place where web pages are shown.
use crate::edit::{self, Saved};
use crate::files::{err, Res};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Globalization::{MultiByteToWideChar, WideCharToMultiByte, CP_ACP, MB_ERR_INVALID_CHARS, WC_NO_BEST_FIT_CHARS};

#[derive(Serialize)]
pub struct Text {
    text: String,
    enc: &'static str,
    eol: &'static str,
    time: f64,
    readonly: bool,
    /// Came from the internet, as Windows notes on downloads.
    foreign: bool,
}

/// Larger files are only shown, not edited.
const MAX: u64 = 8 << 20;

pub fn decode(b: &[u8]) -> Option<(String, &'static str)> {
    let wide = |r: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16(&r.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>()).ok().filter(|_| r.len() % 2 == 0);
    if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        return wide(r, u16::from_le_bytes).map(|t| (t, "UTF-16 LE"));
    }
    if let Some(r) = b.strip_prefix(&[0xFE, 0xFF]) {
        return wide(r, u16::from_be_bytes).map(|t| (t, "UTF-16 BE"));
    }
    if b.contains(&0) {
        return None;
    }
    if let Some(r) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(r).ok().map(|t| (t.into(), "UTF-8 BOM"));
    }
    if let Ok(t) = std::str::from_utf8(b) {
        return Some((t.into(), "UTF-8"));
    }
    // Older programs write in the code page of the computer.
    let mut w = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS, b, Some(&mut w)) };
    (n > 0).then(|| (String::from_utf16_lossy(&w[..n as usize]), "ANSI"))
}
pub fn encode(t: &str, enc: &str) -> Res<Vec<u8>> {
    let wide = |bom: [u8; 2], f: fn(u16) -> [u8; 2]| bom.into_iter().chain(t.encode_utf16().flat_map(f)).collect();
    Ok(match enc {
        "UTF-16 LE" => wide([0xFF, 0xFE], u16::to_le_bytes),
        "UTF-16 BE" => wide([0xFE, 0xFF], u16::to_be_bytes),
        "UTF-8 BOM" => [&[0xEF, 0xBB, 0xBF], t.as_bytes()].concat(),
        "ANSI" if !t.is_empty() => {
            let w: Vec<u16> = t.encode_utf16().collect();
            let mut b = vec![0u8; w.len() * 4];
            let mut lost = windows::core::BOOL(0);
            let n = unsafe { WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, &w, Some(&mut b), None, Some(&mut lost)) };
            if n <= 0 || lost.as_bool() {
                return Err("ENCODING".into());
            }
            b.truncate(n as usize);
            b
        }
        _ => t.as_bytes().to_vec(),
    })
}

/// None for files that aren't text or are too large to edit.
#[tauri::command(async)]
pub fn text_open(path: PathBuf) -> Res<Option<Text>> {
    let m = path.metadata().map_err(err)?;
    if m.len() > MAX || !m.is_file() {
        return Ok(None);
    }
    let time = edit::file_time(path.clone());
    let b = std::fs::read(&path).map_err(err)?;
    let Some((text, enc)) = decode(&b) else { return Ok(None) };
    let crlf = text.matches("\r\n").count();
    let eol = if crlf * 2 > text.matches('\n').count() { "\r\n" } else { "\n" };
    let mut mark = path.clone().into_os_string();
    mark.push(":Zone.Identifier");
    let foreign = std::fs::read_to_string(PathBuf::from(mark)).is_ok_and(|z| z.contains("ZoneId=3") || z.contains("ZoneId=4"));
    Ok(Some(Text { text, enc, eol, time, readonly: m.permissions().readonly(), foreign }))
}

/// `time` 0 saves even if the file was changed meanwhile.
#[tauri::command(async)]
pub fn text_save(path: PathBuf, text: String, enc: String, eol: String, time: f64) -> Res<Saved> {
    if time > 0.0 && path.exists() && edit::file_time(path.clone()) != time {
        return Err("CHANGED".into());
    }
    let t = text.replace("\r\n", "\n");
    edit::replace(&path, &encode(&if eol == "\r\n" { t.replace('\n', "\r\n") } else { t }, &enc)?)?;
    Ok(edit::saved(path))
}

/* Web pages */

struct Page {
    root: PathBuf,
    name: String,
    text: String,
    scripts: bool,
}
static PAGES: OnceLock<Mutex<HashMap<String, Page>>> = OnceLock::new();
fn pages() -> std::sync::MutexGuard<'static, HashMap<String, Page>> {
    PAGES.get_or_init(Default::default).lock().unwrap()
}

/// Offers a page, as it is in the editor, to its closed-off frame. The page can
/// reach files of its own project and nothing else on this computer.
#[tauri::command(async)]
pub fn live_put(token: String, path: PathBuf, text: String, scripts: bool) -> Res<String> {
    if token.len() < 20 || !token.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Bad token".into());
    }
    let own = path.parent().ok_or("No folder")?.to_path_buf();
    let project = own.ancestors().take(4).find(|a| a.parent().is_some() && [".git", "package.json"].iter().any(|f| a.join(f).exists()));
    let root = std::fs::canonicalize(project.unwrap_or(&own)).map_err(err)?;
    let name = std::fs::canonicalize(&own).map_err(err)?.join(path.file_name().ok_or("No name")?).strip_prefix(&root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
    let mut p = pages();
    if p.len() > 30 {
        p.clear();
    }
    p.insert(token, Page { root, name: name.clone(), text, scripts });
    Ok(name)
}
#[tauri::command]
pub fn live_drop(token: String) {
    pages().remove(&token);
}

pub fn live(uri: &str) -> tauri::http::Response<Vec<u8>> {
    let reply = |code: u16, kind: &str, csp: String, body: Vec<u8>| {
        tauri::http::Response::builder()
            .status(code)
            .header("content-type", kind)
            .header("content-security-policy", csp)
            .header("access-control-allow-origin", "*")
            .header("cache-control", "no-store")
            .header("x-content-type-options", "nosniff")
            .header("referrer-policy", "no-referrer")
            .body(body)
            .unwrap()
    };
    let none = || reply(404, "text/plain", "default-src 'none'".into(), vec![]);
    let Ok(u) = tauri::Url::parse(uri) else { return none() };
    let path = edit::percent(u.path().trim_start_matches('/'));
    let Some((token, rel)) = path.split_once('/') else { return none() };
    let (root, own, scripts) = {
        let p = pages();
        let Some(p) = p.get(token) else { return none() };
        (p.root.clone(), (p.name == rel).then(|| p.text.clone()), p.scripts)
    };
    // Plain http reaches Glide's own addresses, so only https is open.
    let csp = format!(
        "sandbox{}; default-src http://live.localhost/{token}/ https: data: blob: 'unsafe-inline'{}",
        if scripts { " allow-scripts" } else { "" },
        if scripts { " 'unsafe-eval'" } else { "; script-src 'none'" }
    );
    if let Some(t) = own {
        // Glide shows no scroll bars. A page that styles its own keeps them.
        return reply(200, "text/html; charset=utf-8", csp, format!("{t}<style>:where(html) {{ scrollbar-width: none }}</style>").into_bytes());
    }
    let rel = Path::new(rel);
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) || rel.to_string_lossy().contains(':') {
        return none();
    }
    let mut at = root.join(rel);
    if at.is_dir() {
        at = at.join("index.html");
    }
    // Links inside the project must not lead out of it either.
    let Some(at) = std::fs::canonicalize(&at).ok().filter(|p| p.starts_with(&root)) else { return none() };
    // Secrets lie in such files, and no page needs them.
    if at.components().any(|c| c.as_os_str().to_string_lossy().starts_with(".env") || c.as_os_str() == ".git") || at.metadata().map_or(true, |m| m.len() > 200 << 20) {
        return none();
    }
    let kind = match at.extension().unwrap_or_default().to_string_lossy().to_lowercase().as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wasm" => "application/wasm",
        "txt" | "md" | "csv" => "text/plain",
        _ => "application/octet-stream",
    };
    match std::fs::read(&at) {
        Ok(b) => reply(200, kind, csp, b),
        Err(_) => none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letters_survive() {
        for enc in ["UTF-8", "UTF-8 BOM", "UTF-16 LE", "UTF-16 BE"] {
            let b = encode("ab اردو é\n", enc).unwrap();
            assert_eq!(decode(&b), Some(("ab اردو é\n".into(), enc)));
        }
        assert_eq!(decode(b"MZ\0\x01"), None);
    }
    #[test]
    fn pages_stay_inside() {
        let d = std::env::temp_dir().join(format!("glide-live-{}", std::process::id()));
        std::fs::create_dir_all(d.join("site")).unwrap();
        std::fs::write(d.join("secret.txt"), "no").unwrap();
        std::fs::write(d.join("site/a.css"), "x").unwrap();
        std::fs::write(d.join("site/.env"), "no").unwrap();
        let t = "abcdefghijklmnopqrstuvwxyz".to_string();
        assert_eq!(live_put(t.clone(), d.join("site/i n.html"), "hello".into(), false).unwrap(), "i n.html");
        let get = |p: &str| live(&format!("http://live.localhost/{t}/{p}"));
        assert!(get("i%20n.html").body().starts_with(b"hello"));
        assert!(get("i%20n.html").headers()["content-security-policy"].to_str().unwrap().contains("script-src 'none'"));
        assert_eq!(get("a.css").body(), b"x");
        for bad in ["../secret.txt", "%2e%2e/secret.txt", "..%5csecret.txt", "a.css:x", ".env", "C:/Windows/win.ini", "%5C%5Chost%5Cx"] {
            assert_eq!(get(bad).status(), 404, "{bad}");
        }
        assert_eq!(live("http://live.localhost/nope/a.css").status(), 404);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
