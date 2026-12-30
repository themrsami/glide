//! Search inside files. Plain text is read directly, modern Office files are
//! unpacked here, and Windows' own text filters read PDF and older formats.
use crate::App;
use glide_engine::index::Hit;
use regex::bytes::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

const PLAIN: &str = "txt md markdown log csv tsv json jsonc xml yaml yml toml ini cfg conf env html htm css scss less js mjs cjs ts tsx jsx vue svelte py rb php java kt c h cpp hpp cc cs go rs swift lua r pl sh bash ps1 psm1 bat cmd sql tex bib srt vtt ics vcf eml reg gradle cmake dart asm url nfo rst adoc";
const ZIPPED: &str = "docx docm pptx pptm xlsx xlsm odt ods odp epub";
/// Read by filters that come with Windows.
const FILTERED: &str = "pdf doc xls ppt rtf";
const MOST: usize = 500;

fn ext(name: &[u8]) -> &[u8] {
    name.iter().rposition(|&c| c == b'.').map_or(&[], |i| &name[i + 1..])
}
fn is(list: &str, e: &[u8]) -> bool {
    list.split(' ').any(|x| x.as_bytes() == e)
}

/* Getting the words out */

/// Text between tags. Ends of paragraphs, rows and cells become line breaks.
fn strip(xml: &str, out: &mut String) {
    let mut rest = xml;
    while let Some(a) = rest.find('<') {
        unescape(&rest[..a], out);
        let Some(b) = rest[a..].find('>') else { return };
        let tag = &rest[a + 1..a + b];
        // Some programs write every spreadsheet tag with this prefix.
        let plain = tag.strip_prefix("/x:");
        if plain.is_some_and(|t| matches!(t, "si" | "is" | "v" | "f")) || matches!(tag, "/f" | "/w:p" | "/a:p" | "/si" | "/is" | "/v" | "/text:p" | "/text:h" | "/p" | "/h1" | "/h2" | "/h3" | "/li" | "/div" | "/title") || tag.starts_with("w:br") {
            out.push('\n');
        } else if tag.starts_with("w:tab") {
            out.push(' ');
        }
        rest = &rest[a + b + 1..];
    }
}
fn unescape(s: &str, out: &mut String) {
    if !s.contains('&') {
        return out.push_str(s);
    }
    out.push_str(&s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"));
}

fn unzip_text(path: &Path, e: &[u8]) -> Option<String> {
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path).ok()?)).ok()?;
    let parts = ["document", "header", "footer", "footnotes", "endnotes", "comments"];
    let wanted = |n: &str| match e {
        b"docx" | b"docm" => n.ends_with(".xml") && n.strip_prefix("word/").is_some_and(|r| parts.iter().any(|k| r.starts_with(k))),
        b"pptx" | b"pptm" => (n.starts_with("ppt/slides/slide") || n.starts_with("ppt/notesSlides/notes")) && n.ends_with(".xml"),
        b"xlsx" | b"xlsm" => n == "xl/sharedStrings.xml" || (n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml")),
        b"epub" => n.ends_with("html") || n.ends_with(".htm"),
        _ => n == "content.xml",
    };
    let mut names = Vec::new();
    for i in 0..z.len() {
        if let Some(Ok(n)) = z.name_for_index(i) {
            if wanted(&n) {
                names.push((n.len(), n.to_string(), i));
            }
        }
    }
    names.sort();
    let mut out = String::new();
    for (_, _, i) in names {
        let mut s = String::new();
        if z.by_index(i).ok()?.take(48 << 20).read_to_string(&mut s).is_ok() {
            strip(&s, &mut out);
        }
        if out.len() > 32 << 20 {
            break;
        }
    }
    Some(out)
}

/// The PDF filter that comes with Windows takes a stream only, so it can't be had by path.
fn from_stream(path: &Path) -> Option<windows::Win32::Storage::IndexServer::IFilter> {
    use windows::core::{Interface, GUID, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, STGM_READ, STGM_SHARE_DENY_NONE};
    use windows::Win32::UI::Shell::{PropertiesSystem::IInitializeWithStream, SHCreateStreamOnFileEx};
    const PDF: GUID = GUID::from_u128(0x6C337B26_3E38_4F98_813B_FBA18BAB64F5);
    if !path.extension()?.eq_ignore_ascii_case("pdf") {
        return None;
    }
    let z = crate::ops::z(path);
    unsafe {
        let mode = STGM_READ | STGM_SHARE_DENY_NONE;
        let stream = SHCreateStreamOnFileEx(PCWSTR(z.as_ptr()), mode.0, 0, false, None).ok()?;
        let i: IInitializeWithStream = CoCreateInstance(&PDF, None, CLSCTX_INPROC_SERVER).ok()?;
        i.Initialize(&stream, mode.0).ok()?;
        i.cast().ok()
    }
}

/// PDF and old Office files, through the filter Windows Search uses.
fn filter_text(path: &Path) -> Option<String> {
    use windows::core::{IUnknown, Interface, PCWSTR, PWSTR};
    use windows::Win32::Storage::IndexServer::*;
    const TEXT: i32 = 1;
    const END: i32 = 0x80041700u32 as i32;
    const NO_MORE: i32 = 0x80041701u32 as i32;
    const LAST: i32 = 0x00041709;
    const EMBEDDED: i32 = 0x80041707u32 as i32;
    const LINKED: i32 = 0x80041708u32 as i32;
    unsafe {
        let z = crate::ops::z(path);
        let mut raw = std::ptr::null_mut();
        let f = match LoadIFilter(PCWSTR(z.as_ptr()), None::<&IUnknown>, &mut raw) {
            Ok(()) if !raw.is_null() => IFilter::from_raw(raw),
            _ => from_stream(path)?,
        };
        let mut flags = 0u32;
        // Paragraphs, line breaks and hyphens in plain form, and the properties too.
        if f.Init(1 | 2 | 4 | 8 | 16, &[], &mut flags) < 0 {
            return None;
        }
        let started = Instant::now();
        let mut out = String::new();
        let mut buf = vec![0u16; 8192];
        loop {
            let mut c = STAT_CHUNK::default();
            let r = f.GetChunk(&mut c);
            if r == EMBEDDED || r == LINKED {
                continue;
            }
            if r == END || r < 0 || started.elapsed() > Duration::from_secs(20) || out.len() > 16 << 20 {
                break;
            }
            if c.flags.0 as i32 & TEXT == 0 {
                continue;
            }
            if c.breakType.0 >= 2 && !out.is_empty() {
                out.push('\n');
            }
            loop {
                let mut n = buf.len() as u32 - 1;
                let r = f.GetText(&mut n, PWSTR(buf.as_mut_ptr()));
                if r == NO_MORE || r < 0 {
                    break;
                }
                out.push_str(&String::from_utf16_lossy(&buf[..n as usize]));
                if r == LAST {
                    break;
                }
            }
        }
        Some(out)
    }
}

/// The words of a PDF or Office file, or None for other kinds.
pub fn doc_text(p: &Path) -> Option<String> {
    let n = p.to_string_lossy().to_lowercase();
    let e = ext(n.as_bytes());
    if is(ZIPPED, e) {
        return unzip_text(p, e);
    }
    let q = p.to_path_buf();
    is(FILTERED, e).then(|| crate::ops::sta(move || filter_text(&q))).flatten()
}

/// Words taken out of documents are kept for the next search: (path, date) to text.
type Kept = (HashMap<(String, i64), Arc<String>>, usize);
static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();

fn document(h: &Hit, e: &[u8]) -> Arc<String> {
    let kept = KEPT.get_or_init(Default::default);
    let key = (h.path.clone(), h.mtime);
    if let Some(t) = kept.lock().unwrap().0.get(&key) {
        return t.clone();
    }
    let p = Path::new(&h.path);
    let t = Arc::new(if is(ZIPPED, e) { unzip_text(p, e) } else { filter_text(p) }.unwrap_or_default());
    let mut k = kept.lock().unwrap();
    if k.1 + t.len() > 96 << 20 {
        *k = Default::default();
    }
    k.1 += t.len();
    k.0.insert(key, t.clone());
    t
}

/* Searching */

/// Everything must appear somewhere in the file. Quotes keep words together.
pub fn parse(q: &str) -> Vec<Regex> {
    q.split('"')
        .enumerate()
        .flat_map(|(i, s)| if i % 2 == 1 { vec![s.to_string()] } else { s.split_whitespace().map(String::from).collect() })
        .filter(|w| !w.trim().is_empty())
        .filter_map(|w| Regex::new(&format!("(?i){}", regex::escape(&w))).ok())
        .collect()
}

#[derive(Serialize, Clone)]
pub struct Line {
    pub path: String,
    pub size: u64,
    pub time: i64,
    /// Around the first match: before, the match, after.
    pub snip: (String, String, String),
    pub line: usize,
}
#[derive(Serialize, Clone)]
pub struct News {
    id: u32,
    rows: Vec<Line>,
    searched: usize,
    total: usize,
    done: bool,
    ms: u64,
    /// There is more than the list can hold.
    full: bool,
    skipped: usize,
}

pub fn look(text: &[u8], words: &[Regex]) -> Option<((String, String, String), usize)> {
    let m = words[0].find(text)?;
    if !words[1..].iter().all(|w| w.is_match(text)) {
        return None;
    }
    let from = text[..m.start()].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1).max(m.start().saturating_sub(600));
    let to = text[m.end()..].iter().position(|&c| c == b'\n').map_or(text.len(), |i| m.end() + i).min(m.end() + 900);
    let s = |b: &[u8]| String::from_utf8_lossy(b).split_whitespace().collect::<Vec<_>>().join(" ");
    let gap = |b: Option<&u8>| if b.is_some_and(|c| c.is_ascii_whitespace()) { " " } else { "" };
    let mut before = s(&text[from..m.start()]);
    let n = before.chars().count();
    if n > 26 {
        before = format!("…{}", before.chars().skip(n - 26).collect::<String>());
    }
    before += gap(text[from..m.start()].last());
    let after: String = s(&text[m.end()..to]).chars().take(160).collect();
    let after = format!("{}{after}", gap(text[m.end()..to].first()));
    Some(((before, s(m.as_bytes()), after), text[..m.start()].iter().filter(|&&c| c == b'\n').count() + 1))
}

/// Opening a file for the first time makes the virus scanner read it, which takes far
/// longer than searching it. So folders that only programs fill are left out, unless
/// the search starts inside one.
pub fn made_by_programs(below: &str) -> bool {
    const FOLDERS: &str = "site-packages __pycache__ dist build out vendor bower_components coverage venv env obj";
    let mut parts: Vec<&str> = below.split('\\').filter(|p| !p.is_empty()).collect();
    parts.pop();
    parts.iter().any(|p| p.starts_with('.') || is(FOLDERS, p.to_ascii_lowercase().as_bytes()))
}
fn rank(e: &[u8]) -> u8 {
    if is(ZIPPED, e) || is("txt md markdown csv tsv tex ics vcf eml srt vtt", e) {
        0
    } else if is(FILTERED, e) {
        1
    } else if is("html htm json jsonc xml js mjs cjs css scss less yaml yml log svg", e) {
        3
    } else {
        2
    }
}

/// Walks a place the index doesn't cover, such as a network folder.
fn walk(scope: &str, stop: &dyn Fn() -> bool) -> Vec<Hit> {
    use std::os::windows::fs::MetadataExt;
    let mut out = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(scope)];
    while let Some(d) = dirs.pop() {
        if stop() || out.len() > 200_000 {
            break;
        }
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                dirs.push(e.path());
            } else {
                out.push(Hit { path: e.path().display().to_string(), size: m.file_size(), mtime: m.last_write_time() as i64, flags: 0 });
            }
        }
    }
    out
}

/// The search each window is busy with. Starting another ends it.
static ROUNDS: OnceLock<Mutex<HashMap<String, Arc<AtomicU64>>>> = OnceLock::new();

#[tauri::command(async)]
pub fn grep(app: AppHandle, win: WebviewWindow, id: u32, query: String, scope: Option<String>) {
    let round = ROUNDS.get_or_init(Default::default).lock().unwrap().entry(win.label().into()).or_default().clone();
    let me = round.fetch_add(1, SeqCst) + 1;
    let stale = move || round.load(SeqCst) != me;
    let words = parse(&query);
    if words.is_empty() {
        return;
    }
    let start = Instant::now();
    let want = |n: &[u8]| {
        let e = ext(n);
        (is(PLAIN, e) || is(ZIPPED, e) || is(FILTERED, e)) && !n.starts_with(b"~$")
    };
    let mut files = match app.state::<App>().index.files(scope.as_deref(), want) {
        Some(f) => f,
        None => {
            let mut v = walk(scope.as_deref().unwrap_or_default(), &stale);
            v.retain(|h| want(h.path.to_lowercase().as_bytes()));
            v
        }
    };
    let root = scope.as_deref().map_or(0, |s| s.trim_end_matches('\\').len());
    files.retain(|h| !made_by_programs(h.path.get(root..).unwrap_or_default()));
    // What people write comes before code, and code before generated data. Newest first within each.
    files.sort_by_cached_key(|h| rank(ext(h.path.to_ascii_lowercase().as_bytes())));
    let total = files.len();
    let (next, searched, found, skipped) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let full = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel::<Line>();
    let news = |rows: Vec<Line>, done: bool| News { id, rows, searched: searched.load(SeqCst), total, done, ms: start.elapsed().as_millis() as u64, full: full.load(SeqCst), skipped: skipped.load(SeqCst) };
    // Words in photos were read before, so these are there at once.
    for l in crate::photos::with_words(&words, scope.as_deref(), 100) {
        found.fetch_add(1, SeqCst);
        let _ = tx.send(l);
    }
    std::thread::scope(|s| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        for _ in 0..cores.saturating_sub(2).clamp(2, 12) {
            let tx = tx.clone();
            let (files, words, stale, next, searched, found, skipped, full) = (&files, &words, &stale, &next, &searched, &found, &skipped, &full);
            s.spawn(move || {
                let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
                let mut buf = Vec::new();
                while !stale() && !full.load(SeqCst) {
                    let Some(h) = files.get(next.fetch_add(1, SeqCst)) else { break };
                    // Looking inside would download it.
                    if crate::photos::away(Path::new(&h.path)) {
                        skipped.fetch_add(1, SeqCst);
                        searched.fetch_add(1, SeqCst);
                        continue;
                    }
                    let low = h.path.to_ascii_lowercase();
                    let e = ext(low.as_bytes());
                    let hit = if is(PLAIN, e) {
                        buf.clear();
                        let read = h.size <= 64 << 20 && std::fs::File::open(&h.path).and_then(|f| f.take(64 << 20).read_to_end(&mut buf)).is_ok();
                        if !read {
                            skipped.fetch_add(1, SeqCst);
                        }
                        if let Some(r) = buf.strip_prefix(&[0xFF, 0xFE]) {
                            let w: Vec<u16> = r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                            look(String::from_utf16_lossy(&w).as_bytes(), words)
                        } else {
                            look(&buf, words)
                        }
                    } else if h.size <= 256 << 20 {
                        look(document(h, e).as_bytes(), words)
                    } else {
                        skipped.fetch_add(1, SeqCst);
                        None
                    };
                    searched.fetch_add(1, SeqCst);
                    if let Some((snip, line)) = hit {
                        if found.fetch_add(1, SeqCst) >= MOST {
                            full.store(true, SeqCst);
                            break;
                        }
                        let line = if is(PLAIN, e) { line } else { 0 };
                        let _ = tx.send(Line { path: h.path.clone(), size: h.size, time: crate::files::ms(h.mtime), snip, line });
                    }
                }
                unsafe { windows::Win32::System::Ole::OleUninitialize() };
            });
        }
        drop(tx);
        // Results go out in small batches.
        let mut rows = Vec::new();
        let mut sent = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(60)) {
                Ok(l) => rows.push(l),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {}
            }
            if sent.elapsed() > Duration::from_millis(70) && !stale() {
                let _ = win.emit_to(win.label(), "grep", news(std::mem::take(&mut rows), false));
                sent = Instant::now();
            }
        }
        if !stale() {
            let _ = win.emit_to(win.label(), "grep", news(rows, true));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words() {
        let t = "first line\nThe Blue invoice for März\nlast".as_bytes();
        let (s, line) = look(t, &parse("INVOICE")).unwrap();
        assert_eq!((s.0.as_str(), s.1.as_str(), s.2.as_str(), line), ("The Blue ", "invoice", " for März", 2));
        assert!(look(t, &parse("last MÄRZ")).is_some());
        assert!(look(t, &parse("\"blue invoice\"")).is_some());
        assert!(look(t, &parse("\"invoice blue\"")).is_none());
        assert!(look(t, &parse("invoice absent")).is_none());
    }
    /// Only where a PDF is named: `PROBE=file.pdf cargo test`.
    #[test]
    fn reads_pdf() {
        let Some(p) = std::env::var_os("PROBE") else { return };
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let t = filter_text(Path::new(&p)).unwrap();
        println!("{t:?}");
        assert!(!t.trim().is_empty());
    }
    #[test]
    fn leaves_generated_folders() {
        assert!(made_by_programs("\\app\\.next\\server\\a.html") && made_by_programs("\\p\\Build\\a.js"));
        assert!(!made_by_programs("\\notes\\.env") && !made_by_programs("\\my build\\a.txt"));
        assert!(rank(b"docx") < rank(b"pdf") && rank(b"pdf") < rank(b"rs") && rank(b"rs") < rank(b"json"));
    }
    #[test]
    fn strips_tags() {
        let mut s = String::new();
        strip("<w:p><w:r><w:t>Tom &amp; </w:t></w:r><w:r><w:t>Ann</w:t></w:r></w:p><w:p><w:t>2</w:t></w:p>", &mut s);
        assert_eq!(s, "Tom & Ann\n2\n");
        s.clear();
        strip("<x:c><x:v>one</x:v></x:c><x:c><x:v>two</x:v></x:c>", &mut s);
        assert_eq!(s, "one\ntwo\n");
    }
}
