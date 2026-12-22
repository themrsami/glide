//! What Glide knows about photos: which ones look alike, and the words in them.
//! Words are read in the background, slowly and only on mains power, and stay
//! on this PC.
use crate::{find, media, thumbs, App};
use glide_engine::index::Hit;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;

/// Kept in the cloud only: reading it would download it.
pub fn away(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL: u32 = 0x40_0000 | 0x4_0000;
    path.metadata().is_ok_and(|m| m.file_attributes() & (OFFLINE | RECALL) != 0)
}

/* Looking alike */

const SIDE: usize = 32;

struct Look {
    w: u32,
    h: u32,
    /// When it was taken, in seconds; 0 when the camera did not say.
    taken: i64,
    sharp: f32,
    mark: u64,
    colour: [u8; 3],
    grey: Vec<u8>,
}

fn look(p: &thumbs::Pixels, w: u32, h: u32, taken: i64) -> Option<Look> {
    let (pw, ph) = (p.w as usize, p.h as usize);
    if pw < 16 || ph < 16 {
        return None;
    }
    let grey: Vec<f32> = p.px.chunks_exact(4).map(|c| c[0] as f32 * 0.114 + c[1] as f32 * 0.587 + c[2] as f32 * 0.299).collect();
    let mut sharp = 0.0;
    for y in 1..ph - 1 {
        for x in 1..pw - 1 {
            let i = y * pw + x;
            let d = 4.0 * grey[i] - grey[i - 1] - grey[i + 1] - grey[i - pw] - grey[i + pw];
            sharp += d * d;
        }
    }
    sharp /= (pw * ph) as f32;
    // Averages over a 32 by 32 grid, so size and compression hardly matter.
    let mut small = vec![0f32; SIDE * SIDE];
    for gy in 0..SIDE {
        for gx in 0..SIDE {
            let (x0, x1) = (gx * pw / SIDE, ((gx + 1) * pw).div_ceil(SIDE));
            let (y0, y1) = (gy * ph / SIDE, ((gy + 1) * ph).div_ceil(SIDE));
            let mut s = 0.0;
            for y in y0..y1 {
                s += grey[y * pw + x0..y * pw + x1].iter().sum::<f32>();
            }
            small[gy * SIDE + gx] = s / ((x1 - x0) * (y1 - y0)) as f32;
        }
    }
    let mean = small.iter().sum::<f32>() / small.len() as f32;
    let spread = (small.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / small.len() as f32).sqrt();
    // An empty wall looks like every other empty wall.
    if spread < 4.0 {
        return None;
    }
    static WAVES: OnceLock<Vec<f32>> = OnceLock::new();
    let wave = WAVES.get_or_init(|| (0..9 * SIDE).map(|i| (std::f32::consts::PI * (i / SIDE) as f32 * ((i % SIDE) as f32 + 0.5) / SIDE as f32).cos()).collect());
    let mut low = [0f32; 64];
    for v in 0..8 {
        for u in 0..8 {
            let (u2, v2) = (u + 1, v + 1);
            low[v * 8 + u] = (0..SIDE).map(|y| wave[v2 * SIDE + y] * (0..SIDE).map(|x| wave[u2 * SIDE + x] * small[y * SIDE + x]).sum::<f32>()).sum();
        }
    }
    let mut sorted = low;
    sorted.sort_by(f32::total_cmp);
    let middle = sorted[32];
    let mark = low.iter().enumerate().fold(0u64, |m, (i, v)| m | ((*v > middle) as u64) << i);
    let sum = p.px.chunks_exact(4).fold([0u64; 3], |s, c| [s[0] + c[0] as u64, s[1] + c[1] as u64, s[2] + c[2] as u64]);
    let colour = sum.map(|v| (v / (pw * ph) as u64) as u8);
    Some(Look { w, h, taken, sharp, mark, colour, grey: small.iter().map(|v| *v as u8).collect() })
}

/// Average and largest difference of the small grids.
fn apart(a: &Look, b: &Look) -> (f32, u8) {
    let (mut sum, mut most) = (0u32, 0u8);
    for (x, y) in a.grey.iter().zip(&b.grey) {
        let d = x.abs_diff(*y);
        sum += d as u32;
        most = most.max(d);
    }
    (sum as f32 / a.grey.len() as f32, most)
}
fn shape(l: &Look) -> f32 {
    l.w as f32 / l.h as f32
}
/// The same photo, perhaps smaller or sent through a messenger.
fn same(a: &Look, b: &Look) -> bool {
    if (a.mark ^ b.mark).count_ones() > 10 || (shape(a) / shape(b) - 1.0).abs() > 0.025 || a.colour.iter().zip(&b.colour).any(|(x, y)| x.abs_diff(*y) > 10) {
        return false;
    }
    let (mean, most) = apart(a, b);
    mean < 4.5 && most < 36
}
/// Taken one after the other, of the same thing.
fn burst(a: &Look, b: &Look) -> bool {
    a.taken > 0 && (a.taken - b.taken).abs() <= 10 && (a.mark ^ b.mark).count_ones() <= 22 && (shape(a) / shape(b) - 1.0).abs() < 0.025 && apart(a, b).0 < 22.0
}

/// Numbers of photos that belong together, and whether as a burst.
fn gather(l: &[Look]) -> Vec<(bool, Vec<usize>)> {
    let mut up: Vec<usize> = (0..l.len()).collect();
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let next = AtomicUsize::new(0);
    let pairs = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(12) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, SeqCst);
                if i >= l.len() {
                    return;
                }
                let mine: Vec<_> = (i + 1..l.len()).filter(|&j| same(&l[i], &l[j])).map(|j| (i, j)).collect();
                if !mine.is_empty() {
                    pairs.lock().unwrap().extend(mine);
                }
            });
        }
    });
    for (i, j) in pairs.into_inner().unwrap() {
        let (a, b) = (root(&mut up, i), root(&mut up, j));
        up[a] = b;
    }
    let mut by_time: Vec<usize> = (0..l.len()).filter(|&i| l[i].taken > 0).collect();
    by_time.sort_by_key(|&i| l[i].taken);
    let mut bursts = Vec::new();
    for w in by_time.windows(2) {
        if burst(&l[w[0]], &l[w[1]]) {
            let (a, b) = (root(&mut up, w[0]), root(&mut up, w[1]));
            if a != b {
                up[a] = b;
                bursts.push(b);
            }
        }
    }
    let rows: std::collections::HashSet<usize> = bursts.into_iter().map(|i| root(&mut up, i)).collect();
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..l.len() {
        groups.entry(root(&mut up, i)).or_default().push(i);
    }
    groups.into_iter().filter(|g| g.1.len() > 1).map(|(r, g)| (rows.contains(&r), g)).collect()
}

#[derive(Serialize)]
pub struct Alike {
    path: String,
    size: u64,
    time: i64,
    w: u32,
    h: u32,
}

/// Looks already worked out, for as long as Glide runs: date and size to look.
type Looks = HashMap<String, (i64, u64, Option<std::sync::Arc<Look>>)>;
static LOOKS: OnceLock<Mutex<Looks>> = OnceLock::new();

/// Groups of photos that look alike. The best one of each comes first.
#[tauri::command(async)]
pub fn similar(app: AppHandle, scope: String) -> Res<Vec<(bool, Vec<Alike>)>> {
    let mut hits = app.state::<App>().index.files(Some(&scope), |n| std::str::from_utf8(n).is_ok_and(thumbs::is_photo)).ok_or("This drive isn't indexed, so it can't be searched for photos")?;
    hits.retain(|h| h.size > 4096);
    hits.truncate(40_000);
    let kept = LOOKS.get_or_init(Default::default);
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).clamp(2, 14) {
            s.spawn(|| {
                let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
                while let Some(h) = hits.get(next.fetch_add(1, SeqCst)) {
                    let had = kept.lock().unwrap().get(&h.path).filter(|k| k.0 == h.mtime && k.1 == h.size).map(|k| k.2.clone());
                    let l = had.unwrap_or_else(|| {
                        let p = Path::new(&h.path);
                        let l = if away(p) { None } else { thumbs::study(p, 256).ok().and_then(|(px, w, hh, t)| look(&px, w, hh, t)).map(std::sync::Arc::new) };
                        kept.lock().unwrap().insert(h.path.clone(), (h.mtime, h.size, l.clone()));
                        l
                    });
                    if let Some(l) = l {
                        found.lock().unwrap().push((h, l));
                    }
                }
                unsafe { windows::Win32::System::Ole::OleUninitialize() };
            });
        }
    });
    let found = found.into_inner().unwrap();
    let looks: Vec<Look> = found.iter().map(|f| Look { grey: f.1.grey.clone(), ..*f.1 }).collect();
    let mut out: Vec<(u64, (bool, Vec<Alike>))> = gather(&looks)
        .into_iter()
        .map(|(row, mut g)| {
            // Most detail first; of equals the sharpest, then the least compressed.
            let area = |i: usize| looks[i].w as u64 * looks[i].h as u64;
            g.sort_by(|&a, &b| area(b).cmp(&area(a)).then(if row { looks[b].sharp.total_cmp(&looks[a].sharp) } else { std::cmp::Ordering::Equal }).then(found[b].0.size.cmp(&found[a].0.size)).then(found[a].0.mtime.cmp(&found[b].0.mtime)));
            let spare = g[1..].iter().map(|&i| found[i].0.size).sum();
            let one = |i: usize| { let h: &Hit = found[i].0; Alike { path: h.path.clone(), size: h.size, time: crate::files::ms(h.mtime), w: looks[i].w, h: looks[i].h } };
            (spare, (row, g.into_iter().map(one).collect()))
        })
        .collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.0));
    out.truncate(600);
    Ok(out.into_iter().map(|g| g.1).collect())
}

/* Words in photos */

/// Path to size, date and words. Photos without any are kept too, so they are read once.
type Words = HashMap<String, (u64, i64, String)>;
static WORDS: OnceLock<Mutex<Words>> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(true);
/// Photos still to be read.
static LEFT: AtomicUsize = AtomicUsize::new(0);

pub fn set_on(on: bool) {
    ON.store(on, SeqCst);
    if !on {
        // Switching it off also forgets what was read.
        WORDS.get_or_init(Default::default).lock().unwrap().clear();
        if let Some(f) = FILE.get() {
            let _ = std::fs::remove_file(f);
        }
    }
}

static FILE: OnceLock<PathBuf> = OnceLock::new();

fn keep() {
    let Some(f) = FILE.get() else { return };
    let b = serde_json::to_vec(&*WORDS.get_or_init(Default::default).lock().unwrap()).unwrap();
    let tmp = f.with_extension("tmp");
    if ON.load(SeqCst) && std::fs::write(&tmp, b).is_ok() {
        let _ = std::fs::rename(tmp, f);
    }
}

fn mains() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_err() || s.ACLineStatus != 0
}

/// Reads photos one at a time for as long as Glide runs.
pub fn start(app: &AppHandle, file: PathBuf, on: bool) {
    ON.store(on, SeqCst);
    let _ = FILE.set(file.clone());
    let app = app.clone();
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        if let Some(w) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Words>(&b).ok()) {
            WORDS.get_or_init(Default::default).lock().unwrap().extend(w);
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
        let quick = only().is_some();
        let nap = |s: u64| std::thread::sleep(Duration::from_secs(if quick { s.min(2) } else { s }));
        nap(90);
        loop {
            let ix = &app.state::<App>().index;
            if ON.load(SeqCst) && !ix.scanning() && mains() && !round(&app) {
                return;
            }
            nap(180);
        }
    });
}

/// For trying this out: one folder only, and at full speed.
fn only() -> Option<String> {
    std::env::var("GLIDE_PHOTOS").ok()
}

/// False when Windows can't read text at all.
fn round(app: &AppHandle) -> bool {
    let home = app.path().home_dir().unwrap_or_default().to_string_lossy().to_lowercase();
    let system = std::env::var("SystemDrive").unwrap_or("C:".into()).to_lowercase();
    let test = only();
    let mut all = app.state::<App>().index.files(test.as_deref(), |n| std::str::from_utf8(n).is_ok_and(thumbs::is_photo)).unwrap_or_default();
    all.retain(|h| {
        let l = h.path.to_lowercase();
        let own = l.strip_prefix(&home).map_or(!l.starts_with(&system), |r| !r.starts_with("\\appdata"));
        (own || test.is_some()) && (8 << 10..40 << 20).contains(&h.size) && !find::made_by_programs(h.path.get(2..).unwrap_or_default())
    });
    let todo: Vec<Hit> = {
        let mut w = WORDS.get_or_init(Default::default).lock().unwrap();
        let there: std::collections::HashSet<&str> = all.iter().map(|h| h.path.as_str()).collect();
        // A drive that is unplugged now may come back.
        w.retain(|p, _| there.contains(p.as_str()) || !Path::new(p).ancestors().last().is_some_and(Path::exists));
        all.iter().filter(|h| w.get(&h.path).is_none_or(|k| k.0 != h.size || k.1 != h.mtime)).map(|h| Hit { path: h.path.clone(), ..*h }).collect()
    };
    LEFT.store(todo.len(), SeqCst);
    let mut new = 0;
    for h in todo {
        while ON.load(SeqCst) && !mains() {
            std::thread::sleep(Duration::from_secs(30));
        }
        if !ON.load(SeqCst) {
            break;
        }
        let t = Instant::now();
        let p = Path::new(&h.path);
        if !away(p) {
            let text = match media::quick_words(p) {
                Ok(t) => t,
                // Not this photo's fault: no language is installed.
                Err(e) if e.code().is_ok() => return false,
                Err(_) => String::new(),
            };
            WORDS.get_or_init(Default::default).lock().unwrap().insert(h.path, (h.size, h.mtime, text));
            new += 1;
            if new % 200 == 0 {
                keep();
            }
        }
        LEFT.fetch_sub(1, SeqCst);
        // Never more than a third of one core.
        std::thread::sleep(t.elapsed() * if test.is_some() { 0 } else { 2 });
    }
    LEFT.store(0, SeqCst);
    if new > 0 {
        keep();
    }
    true
}

/// Photos with these words, newest first.
pub fn with_words(words: &[regex::bytes::Regex], scope: Option<&str>, most: usize) -> Vec<find::Line> {
    let below = scope.map(|s| format!("{}\\", s.trim_end_matches('\\').to_lowercase()));
    let w = WORDS.get_or_init(Default::default).lock().unwrap();
    let mut v: Vec<_> = w
        .iter()
        .filter(|(p, k)| !k.2.is_empty() && below.as_ref().is_none_or(|b| p.to_lowercase().starts_with(b)))
        .filter_map(|(p, k)| Some((k.1, p, k.0, find::look(k.2.as_bytes(), words)?.0)))
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().filter(|x| Path::new(x.1).exists()).take(most).map(|(t, p, size, snip)| find::Line { path: p.clone(), size, time: crate::files::ms(t), snip, line: 0 }).collect()
}

/// For the ordinary search: photos whose text matches, after the names.
#[tauri::command(async)]
pub fn photo_words(query: String, scope: Option<String>) -> Vec<find::Line> {
    let words = find::parse(&query);
    if words.is_empty() { vec![] } else { with_words(&words, scope.as_deref(), 60) }
}

/// How many photos have been read, and how many are left.
#[tauri::command(async)]
pub fn photo_state() -> (usize, usize) {
    (WORDS.get_or_init(Default::default).lock().unwrap().len(), LEFT.load(SeqCst))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic(w: usize, h: usize, f: impl Fn(f32, f32) -> f32) -> thumbs::Pixels {
        let px = (0..w * h).flat_map(|i| { let v = f((i % w) as f32 / w as f32, (i / w) as f32 / h as f32) as u8; [v, v, v, 255] }).collect();
        thumbs::Pixels { w: w as u32, h: h as u32, px }
    }

    #[test]
    fn knows_the_same_photo() {
        let scene = |x: f32, y: f32| 128.0 + 60.0 * (x * 9.0).sin() * (y * 7.0).cos() + 40.0 * (x * y * 13.0).sin();
        let noisy = |x: f32, y: f32| scene(x, y) + ((x * 977.0 + y * 613.0).sin() * 6.0);
        let moved = |x: f32, y: f32| scene(x + 0.04, y);
        let other = |x: f32, y: f32| 128.0 + 90.0 * (x * 3.0 + y * 11.0).sin();
        let l = |p: thumbs::Pixels, k: u32, t| { let (w, h) = (p.w * k, p.h * k); look(&p, w, h, t).unwrap() };
        let all = [l(pic(256, 192, scene), 16, 1000), l(pic(200, 150, noisy), 8, 0), l(pic(256, 192, moved), 16, 1003), l(pic(256, 192, other), 16, 1005), l(pic(192, 256, scene), 16, 0)];
        assert!(same(&all[0], &all[1]));
        assert!(!same(&all[0], &all[3]) && !same(&all[0], &all[4]));
        let mut g = gather(&all);
        g[0].1.sort();
        assert_eq!(g, [(true, vec![0, 1, 2])]);
        assert!(look(&pic(64, 64, |_, _| 200.0), 64, 64, 0).is_none());
    }
}
