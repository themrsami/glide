//! Why the disk is full. Once a day the sizes of the larger folders are noted,
//! and compared with a week later. Only names and sizes are kept, on this PC.
use crate::{files::ms, App};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Manager};

type Res<T> = Result<T, String>;
type Sizes = HashMap<String, u64>;

const DAY: i64 = 86_400_000;
/// Smaller folders are counted in the one above.
const SMALL: u64 = 20 << 20;
static ROOT: OnceLock<PathBuf> = OnceLock::new();

fn today() -> i64 {
    ms(glide_engine::now()) / DAY
}
fn note(root: &Path, drive: char, day: i64) -> PathBuf {
    root.join(format!("{drive}-{day}.json"))
}
/// Days for which there is a note of a drive, oldest first.
fn days(root: &Path, drive: char) -> Vec<i64> {
    let mut v: Vec<i64> = std::fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().strip_prefix(drive)?.strip_prefix('-')?.strip_suffix(".json")?.parse().ok()).collect();
    v.sort();
    v
}

pub fn start(app: &AppHandle, root: PathBuf) {
    let _ = ROOT.set(root.clone());
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(if std::env::var_os("GLIDE_LOOPBACK").is_some() { 3 } else { 120 }));
        loop {
            let ix = &app.state::<App>().index;
            if !ix.scanning() {
                let day = today();
                for c in 'A'..='Z' {
                    let f = note(&root, c, day);
                    if f.exists() {
                        continue;
                    }
                    let Some(s) = ix.dir_sizes(&format!("{c}:\\"), 0, SMALL).filter(|s| !s.is_empty()) else { continue };
                    let _ = std::fs::create_dir_all(&root);
                    let tmp = f.with_extension("tmp");
                    if std::fs::write(&tmp, serde_json::to_vec(&s).unwrap()).is_ok() {
                        let _ = std::fs::rename(&tmp, &f);
                    }
                    for old in days(&root, c).into_iter().filter(|d| day - d > 35) {
                        let _ = std::fs::remove_file(note(&root, c, old));
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(1800));
        }
    });
}

/// The folders in which the growth happened: each amount is counted once, as deep
/// down as it can be pinned to a folder.
fn places(grown: &HashMap<String, i64>, least: i64) -> Vec<(String, i64)> {
    let mut inside: HashMap<&str, i64> = HashMap::new();
    for (p, g) in grown {
        if let Some(up) = Path::new(p).parent().and_then(Path::to_str) {
            *inside.entry(up).or_default() += (*g).max(0);
        }
    }
    let mut v: Vec<(String, i64)> = grown.iter().map(|(p, g)| (p.clone(), g - inside.get(p.as_str()).unwrap_or(&0))).filter(|x| x.1 >= least).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(200);
    v
}

#[derive(Serialize)]
pub struct Growth {
    /// Days back, and whether notes from then exist. Without them, files changed since are counted.
    days: i64,
    noted: bool,
    /// More or less on the whole drive.
    total: i64,
    rows: Vec<(String, i64)>,
}

#[tauri::command(async)]
pub fn growth(app: AppHandle, drive: String) -> Res<Growth> {
    let ix = &app.state::<App>().index;
    let c = drive.chars().next().unwrap_or('C').to_ascii_uppercase();
    let top = format!("{c}:\\");
    let none = || if ix.scanning() { "Your drives are still being read. Try again in a moment" } else { "This drive isn't indexed, so its folders can't be compared" };
    let day = today();
    let root = ROOT.get().cloned().unwrap_or_default();
    let known = days(&root, c);
    // The note from a week ago, or else the oldest after that.
    let old = known.iter().rev().find(|d| day - **d >= 7).or(known.first()).filter(|d| **d < day);
    let before = old.and_then(|d| std::fs::read(note(&root, c, *d)).ok()).and_then(|b| serde_json::from_slice::<Sizes>(&b).ok());
    let (Some(was), Some(old)) = (before, old) else {
        let since = glide_engine::now() - 7 * DAY * 10_000;
        let new = ix.dir_sizes(&top, since, 1 << 20).ok_or_else(none)?;
        let grown: HashMap<String, i64> = new.into_iter().map(|(p, s)| (p, s as i64)).collect();
        return Ok(Growth { days: 7, noted: false, total: grown.get(&top).copied().unwrap_or(0), rows: places(&grown, 10 << 20) });
    };
    let now = ix.dir_sizes(&top, 0, SMALL).ok_or_else(none)?;
    let total = *now.get(&top).unwrap_or(&0) as i64 - *was.get(&top).unwrap_or(&0) as i64;
    let grown: HashMap<String, i64> = now.into_iter().map(|(p, s)| { let w = *was.get(&p).unwrap_or(&0) as i64; (p, s as i64 - w) }).filter(|x| x.1 > 0).collect();
    Ok(Growth { days: day - old, noted: true, total, rows: places(&grown, 10 << 20) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_growth_to_a_folder() {
        let g: HashMap<String, i64> = [("C:\\", 1000), ("C:\\a", 900), ("C:\\a\\b", 880), ("C:\\a\\b\\x", 300), ("C:\\a\\b\\y", 560), ("C:\\c", 60)].map(|(p, n)| (p.to_string(), n)).into();
        let v: Vec<(String, i64)> = places(&g, 30);
        assert_eq!(v.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(), [("C:\\a\\b\\y", 560), ("C:\\a\\b\\x", 300), ("C:\\c", 60), ("C:\\", 40)]);
    }
}
