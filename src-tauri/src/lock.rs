//! Files with a password, and the two archive kinds Windows can't open with one.
//! Passwords stay in memory until Glide closes. They are never written anywhere.
use crate::pack::{chosen, clean, kept, Inner};
use glide_engine::Job;
use sevenz_rust2::{Archive as Seven, ArchiveReader, EntryDecision, Error as SevenError, Password};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use rars::{password_check::{PasswordProbe, PasswordVerdict}, Archive as Rar, ArchiveReadOptions, ArchiveReader as RarReader, ErrorKind, ExtractionDecision};
use std::io::Write;

type Res<T> = Result<T, String>;

static KEYS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
fn keys() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    KEYS.get_or_init(Default::default).lock().unwrap()
}
fn low(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}
pub fn key(p: &Path) -> Option<String> {
    keys().get(&low(p)).cloned()
}
/// The page asks for a password when it sees this, then tries again.
pub fn ask(p: &Path) -> String {
    keys().remove(&low(p));
    format!("LOCKED|{}", p.display())
}
/// Once no window is open any more, passwords and readable copies go.
pub fn forget() {
    keys().clear();
    crate::pack::forget();
    crate::ssh::forget();
}
pub fn has_ext(p: &Path, e: &str) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e))
}

/// The PDF viewer opens files itself, so it takes a password given before and
/// hands over the one it was given. Both only for as long as a window is open.
#[tauri::command]
pub fn key_of(path: PathBuf) -> Option<String> {
    key(&path)
}
#[tauri::command]
pub fn key_keep(path: PathBuf, password: String) {
    keys().insert(low(&path), password);
}

const WRONG: &str = "That password isn't right";

/// Tries a password and keeps it for this session if it fits.
#[tauri::command(async)]
pub fn unlock(path: PathBuf, password: String) -> Res<()> {
    let fits = if has_ext(&path, "pdf") {
        lopdf::Document::load_with_password(&path, &password).is_ok_and(|d| !d.get_pages().is_empty())
    } else if has_ext(&path, "7z") {
        seven_fits(&path, &password)
    } else if has_ext(&path, "rar") {
        rar_fits(&path, &password)
    } else if office_locked(&path) {
        office_bytes(&path, &password).is_some()
    } else {
        crate::pack::zip_fits(&path, &password)
    };
    if !fits {
        return Err(WRONG.into());
    }
    keys().insert(low(&path), password);
    Ok(())
}

/* 7z */

fn word(k: Option<&str>) -> Password {
    k.map_or_else(Password::empty, Password::new)
}
/// Contents or names are encrypted.
pub fn seven_locked(p: &Path) -> bool {
    match Seven::open(p) {
        Ok(a) => (0..a.files.len()).any(|i| a.is_file_encrypted(i)),
        Err(e) => matches!(e, SevenError::PasswordRequired | SevenError::MaybeBadPassword(_)),
    }
}
fn seven_fits(p: &Path, k: &str) -> bool {
    let Ok(mut r) = ArchiveReader::open(p, word(Some(k))) else { return false };
    let mut fits = true;
    let done = r.for_each_entries_with_decision(|e, data| {
        if !e.has_stream() || e.size() == 0 {
            return Ok(EntryDecision::Continue);
        }
        // The check at the end of a file proves the password. Very large ones fail early if it is wrong.
        fits = std::io::copy(&mut data.take(256 << 20), &mut std::io::sink()).is_ok();
        Ok(EntryDecision::Stop)
    });
    fits && done.is_ok()
}
fn seven_error(p: &Path, e: SevenError) -> String {
    match e {
        SevenError::PasswordRequired | SevenError::MaybeBadPassword(_) => ask(p),
        e => format!("This archive can't be read: {e}"),
    }
}
pub fn seven_list(p: &Path) -> Res<Vec<Inner>> {
    let a = Seven::open_with_password(p, &word(key(p).as_deref())).map_err(|e| seven_error(p, e))?;
    Ok(a.files
        .iter()
        .filter_map(|f| {
            let time = std::time::SystemTime::from(f.last_modified_date());
            Some(Inner { name: clean(f.name())?, size: f.size(), time: crate::pack::local_text(time), dir: f.is_directory() })
        })
        .collect())
}
pub fn seven_unpack(p: &Path, names: &[String], dest: &Path, job: Option<&Job>) -> Res<()> {
    let mut r = ArchiveReader::open(p, word(key(p).as_deref())).map_err(|e| seven_error(p, e))?;
    let mut left = r.archive().files.iter().filter(|f| clean(f.name()).is_some_and(|n| chosen(&n, names))).count();
    let mut bad = None;
    let out = r.for_each_entries_with_decision(|f, data| {
        if left == 0 || job.is_some_and(|j| j.stopping()) {
            return Ok(EntryDecision::Stop);
        }
        let Some(name) = clean(f.name()).filter(|n| chosen(n, names)) else { return Ok(EntryDecision::Continue) };
        left -= 1;
        let to = dest.join(kept(&name, names));
        let r = (|| -> std::io::Result<()> {
            if f.is_directory() {
                return std::fs::create_dir_all(&to);
            }
            std::fs::create_dir_all(to.parent().unwrap())?;
            let mut o = std::fs::File::create(&to)?;
            std::io::copy(data, &mut o)?;
            let _ = o.set_modified(f.last_modified_date().into());
            Ok(())
        })();
        match (r, job) {
            (Ok(()), Some(j)) => {
                j.step(!f.is_directory() as u64, &name);
            }
            (Err(e), Some(j)) => j.report(&to, &e.to_string()),
            (Err(e), None) => {
                bad = Some(e.to_string());
                return Ok(EntryDecision::Stop);
            }
            _ => {}
        }
        Ok(EntryDecision::Continue)
    });
    bad.map_or(Ok(()), Err)?;
    out.map_err(|e| seven_error(p, e))
}

/* RAR */

fn rar_error(p: &Path, e: rars::Error) -> String {
    match e.kind() {
        ErrorKind::PasswordRequired | ErrorKind::BadPassword => ask(p),
        _ => format!("This archive can't be read: {e}"),
    }
}
/// All parts of an archive, starting with the first.
fn rar_open(p: &Path, k: Option<&str>) -> rars::Result<Vec<Rar>> {
    let read = |p: &Path| RarReader::read_path_with_options(p, ArchiveReadOptions::with_optional_password(k.map(str::as_bytes)));
    let first = rars::volume_name::part_width(p).and_then(|w| {
        // "x.part3.rar" leads to "x.part1.rar".
        (w > 0).then(|| p.file_name()?.to_str()?.to_lowercase().rfind(".part").map(|at| p.with_file_name(format!("{}.part{:0w$}.rar", &p.file_name().unwrap().to_str().unwrap()[..at], 1)))).flatten()
    });
    let first = first.filter(|f| f.exists()).unwrap_or_else(|| p.to_path_buf());
    let mut v = vec![read(&first)?];
    while v[0].is_volume() {
        match v[0].volume_path(&first, v.len()).filter(|n| n.exists()) {
            Some(n) => v.push(read(&n)?),
            None => break,
        }
    }
    Ok(v)
}
pub fn rar_locked(p: &Path) -> bool {
    PasswordProbe::read_path(p, ArchiveReadOptions::new()).is_ok_and(|p| p.needs_password())
}
fn rar_fits(p: &Path, k: &str) -> bool {
    let run = || -> rars::Result<bool> {
        let probe = PasswordProbe::read_path(p, ArchiveReadOptions::new())?;
        match probe.check(k.as_bytes(), ArchiveReadOptions::new())? {
            PasswordVerdict::Correct => return Ok(true),
            PasswordVerdict::Wrong => return Ok(false),
            PasswordVerdict::Undetermined => {}
        }
        // Older archives say nothing about the password, so the smallest file is tried.
        let all = rar_open(p, Some(k))?;
        let list = rars::volume_members(&all)?;
        let Some(m) = list.iter().filter(|m| !m.meta.is_directory && m.meta.unpacked_size > 0).min_by_key(|m| m.meta.unpacked_size) else { return Ok(true) };
        rar_each(&all, Some(k), |n| Ok((n == m.meta.name).then(|| Box::new(std::io::sink()) as Box<dyn Write>)), || false)?;
        Ok(true)
    };
    run().unwrap_or(false)
}
/// Gives every wanted file to a writer. `open` answers `None` for the others.
fn rar_each(all: &[Rar], k: Option<&str>, mut open: impl FnMut(&[u8]) -> std::io::Result<Option<Box<dyn Write>>>, stop: impl Fn() -> bool) -> rars::Result<()> {
    let options = || ArchiveReadOptions::with_optional_password(k.map(str::as_bytes));
    if let [one] = all {
        // In a solid archive every file builds on those before it, so they have to be read as well.
        let solid = one.has_solid_flag() || one.members().any(|m| m.is_solid());
        let next = |m: &rars::ArchiveMember| {
            if stop() {
                return Ok(ExtractionDecision::Stop);
            }
            Ok(match open(&m.meta.name)? {
                Some(w) => ExtractionDecision::Extract(w),
                None if solid => ExtractionDecision::Extract(Box::new(std::io::sink())),
                None => ExtractionDecision::Skip,
            })
        };
        return one.extract_with_control(options(), next).map(|_| ());
    }
    rars::extract_volumes_to_with_options(all, options(), |m| {
        if stop() {
            return Err(std::io::Error::other("stopped").into());
        }
        Ok(open(&m.name)?.unwrap_or_else(|| Box::new(std::io::sink())))
    })
}
pub fn rar_list(p: &Path) -> Res<Vec<Inner>> {
    let all = rar_open(p, key(p).as_deref()).map_err(|e| rar_error(p, e))?;
    let list = rars::volume_members(&all).map_err(|e| rar_error(p, e))?;
    Ok(list
        .iter()
        .filter_map(|m| {
            let time = m.meta.modification_time().and_then(|t| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(t.unix_seconds().max(0) as u64)));
            Some(Inner { name: clean(&m.meta.name_lossy())?, size: m.meta.unpacked_size, time: time.map(crate::pack::local_text).unwrap_or_default(), dir: m.meta.is_directory })
        })
        .collect())
}
pub fn rar_unpack(p: &Path, names: &[String], dest: &Path, job: Option<&Job>) -> Res<()> {
    let k = key(p);
    let all = rar_open(p, k.as_deref()).map_err(|e| rar_error(p, e))?;
    let list = rars::volume_members(&all).map_err(|e| rar_error(p, e))?;
    let mut wanted = HashMap::new();
    let mut times = Vec::new();
    for m in &list {
        let Some(name) = clean(&m.meta.name_lossy()).filter(|n| chosen(n, names)) else { continue };
        let to = dest.join(kept(&name, names));
        // Links could lead out of the folder, so they are left out.
        if m.readable_redirection().is_some() {
            continue;
        }
        let made = if m.meta.is_directory { Some(to.as_path()) } else { to.parent() };
        std::fs::create_dir_all(made.unwrap()).map_err(|e| e.to_string())?;
        if !m.meta.is_directory {
            if let Some(t) = m.meta.modification_time() {
                times.push((to.clone(), t.unix_seconds().max(0) as u64));
            }
            wanted.insert(m.meta.name.clone(), (to, name));
        }
    }
    let stopping = || job.is_some_and(|j| j.stopping());
    let mut left = wanted.len();
    let r = rar_each(
        &all,
        k.as_deref(),
        |n| {
            let Some((to, name)) = wanted.get(n) else { return Ok(None) };
            left -= 1;
            if let Some(j) = job {
                j.step(1, name);
            }
            Ok(Some(Box::new(std::io::BufWriter::new(std::fs::File::create(to)?)) as Box<dyn Write>))
        },
        stopping,
    );
    for (to, t) in times {
        if let Ok(f) = std::fs::File::options().write(true).open(to) {
            let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(t));
        }
    }
    match r {
        Err(_) if stopping() => Ok(()),
        Err(e) => Err(rar_error(p, e)),
        Ok(()) if left > 0 && !stopping() => Err("A part of this archive is missing".into()),
        Ok(()) => Ok(()),
    }
}

/* Word, Excel and PowerPoint */

/// A protected document is a different kind of file inside than a normal one.
pub fn office_locked(p: &Path) -> bool {
    if !["docx", "docm", "xlsx", "xlsm", "xlsb", "pptx", "pptm"].iter().any(|e| has_ext(p, e)) {
        return false;
    }
    let mut b = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b == [0xD0, 0xCF, 0x11, 0xE0]
}
pub fn office_bytes(p: &Path, k: &str) -> Option<Vec<u8>> {
    let (p, k) = (p.to_path_buf(), k.to_string());
    // A damaged file must not take the app down.
    let b = std::thread::spawn(move || office_crypto::decrypt_from_file(p, &k).ok()).join().ok()??;
    // With a wrong password the result isn't a document.
    zip::ZipArchive::new(std::io::Cursor::new(&b)).is_ok().then_some(b)
}
/// Where the viewer can read this file: the file itself, or an open copy of a protected one.
#[tauri::command(async)]
pub fn readable(path: PathBuf) -> Res<PathBuf> {
    if !office_locked(&path) {
        return Ok(path);
    }
    let Some(k) = key(&path) else { return Err(ask(&path)) };
    let to = crate::pack::held(&path)?;
    if !to.exists() {
        let b = office_bytes(&path, &k).ok_or_else(|| ask(&path))?;
        std::fs::write(&to, b).map_err(|e| e.to_string())?;
    }
    Ok(to)
}

/* Copies with and without a password */

/// Makes a copy next to the original that opens without a password.
#[tauri::command(async)]
pub fn without_password(app: tauri::AppHandle, path: PathBuf) -> Res<String> {
    let pdf = has_ext(&path, "pdf");
    let k = match key(&path) {
        Some(k) => k,
        // Some PDFs open freely and only forbid printing or copying.
        None if pdf => String::new(),
        None => return Err(ask(&path)),
    };
    let (dir, stem) = (path.parent().unwrap_or(Path::new("")), path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    let to = crate::tools::free(dir, &format!("{stem} without password"), &format!(".{}", path.extension().unwrap_or_default().to_string_lossy()));
    if pdf {
        crate::media::load(&path)?.save(&to).map_err(|e| e.to_string())?;
    } else {
        std::fs::write(&to, office_bytes(&path, &k).ok_or_else(|| ask(&path))?).map_err(|e| e.to_string())?;
    }
    crate::remember(&app, crate::Undo::Create(vec![to.clone()]));
    Ok(to.file_name().unwrap_or_default().to_string_lossy().into_owned())
}
/// Makes a copy of a PDF that asks for this password (AES-256).
#[tauri::command(async)]
pub fn pdf_protect(app: tauri::AppHandle, path: PathBuf, password: String) -> Res<String> {
    let mut d = crate::media::load(&path)?;
    pdf_lock(&mut d, &password)?;
    let to = crate::tools::free(path.parent().unwrap_or(Path::new("")), &format!("{} protected", path.file_stem().unwrap_or_default().to_string_lossy()), ".pdf");
    d.save(&to).map_err(|e| e.to_string())?;
    crate::remember(&app, crate::Undo::Create(vec![to.clone()]));
    Ok(to.file_name().unwrap_or_default().to_string_lossy().into_owned())
}
pub fn pdf_lock(d: &mut lopdf::Document, password: &str) -> Res<()> {
    use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut key = [0u8; 32];
    unsafe { BCryptGenRandom(None, &mut key, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(|e| e.message())?;
    let aes: std::sync::Arc<dyn CryptFilter> = std::sync::Arc::new(Aes256CryptFilter);
    let how = EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: std::collections::BTreeMap::from([(b"StdCF".to_vec(), aes)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: password,
        user_password: password,
        permissions: Permissions::all(),
    };
    let state = EncryptionState::try_from(how).map_err(|e| e.to_string())?;
    d.encrypt(&state).map_err(|e| e.to_string())
}
/// Whether opening this needs a password.
#[tauri::command(async)]
pub fn is_locked(path: PathBuf) -> bool {
    office_locked(&path) || (has_ext(&path, "pdf") && lopdf::Document::load(&path).map_or_else(|e| matches!(e, lopdf::Error::InvalidPassword), |d| d.is_encrypted()))
}

/// A ZIP whose contents can only be read with the password (AES-256).
#[tauri::command(async)]
pub fn zip_locked(app: tauri::AppHandle, paths: Vec<PathBuf>, password: String) -> Res<()> {
    let first = paths.first().ok_or("Nothing selected")?.clone();
    if password.is_empty() {
        return Err("Type a password".into());
    }
    if !password.is_ascii() {
        return Err("Use plain letters, digits and signs. Other programs read accented letters differently and could not open the ZIP".into());
    }
    let dir = first.parent().ok_or("Nothing to do here")?.to_path_buf();
    let stem = if first.is_dir() { first.file_name() } else { first.file_stem() }.unwrap_or_default().to_string_lossy().into_owned();
    let out = crate::tools::free(&dir, &stem, ".zip");
    let title = out.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut all = Vec::new();
    let mut stack = paths;
    while let Some(p) = stack.pop() {
        let m = p.symlink_metadata().map_err(|e| e.to_string())?;
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_dir() {
            stack.extend(std::fs::read_dir(&p).map_err(|e| e.to_string())?.flatten().map(|e| e.path()));
        }
        all.push((p, m));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let count = all.iter().filter(|a| !a.1.is_dir()).count() as u64;
    let (a, base, at) = (app.clone(), dir.clone(), out.clone());
    let job = Job::custom(glide_engine::Op::Archive, count, move |job| {
        let write = || -> Result<bool, Box<dyn std::error::Error>> {
            let mut z = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&out)?));
            for (p, m) in &all {
                let name = p.strip_prefix(&base)?.to_string_lossy().replace('\\', "/");
                let mut o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(m.len() >= u32::MAX as u64);
                if let Some(t) = m.modified().ok().and_then(crate::pack::zip_time) {
                    o = o.last_modified_time(t);
                }
                if m.is_dir() {
                    z.add_directory(name, o)?;
                    continue;
                }
                if !job.step(0, &name) {
                    return Ok(false);
                }
                z.start_file(name.as_str(), o.with_aes_encryption(zip::AesMode::Aes256, &password))?;
                let mut f = std::fs::File::open(p).map_err(|e| format!("{name}: {e}"))?;
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    if job.stopping() {
                        return Ok(false);
                    }
                    z.write_all(&buf[..n])?;
                }
                job.step(1, &name);
            }
            z.finish()?.flush()?;
            Ok(true)
        };
        match write() {
            Ok(true) => drop(crate::remember(&a, crate::Undo::Create(vec![out]))),
            r => {
                if let Err(e) = r {
                    job.report(&out, &e.to_string());
                }
                // Only the unfinished archive made above.
                let _ = std::fs::remove_file(&out);
            }
        }
    });
    crate::track(&app, job, title, at.parent().unwrap_or(&dir).to_path_buf());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `LOCKS` is a folder of protected files, each named after its password: `x.secret.7z`.
    #[test]
    fn opens_protected_files() {
        let Some(dir) = std::env::var_os("LOCKS") else { return };
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let word = name.split('.').nth(1).unwrap().to_string();
            assert_eq!(unlock(p.clone(), "not it".into()), Err(WRONG.into()), "{name}");
            if name.ends_with("x") {
                assert_eq!(unlock(p.clone(), word), Ok(()), "{name}");
                let c = readable(p.clone()).unwrap();
                println!("{name}: copy of {} bytes", std::fs::metadata(&c).unwrap().len());
                continue;
            }
            if !name.ends_with("pdf") {
                assert!(crate::pack::locked(&p), "{name}");
                assert!(crate::pack::pack_take(p.clone(), vec!["inner".into()]).unwrap_err().starts_with("LOCKED|"), "{name}");
            }
            assert_eq!(unlock(p.clone(), word), Ok(()), "{name}");
            if !name.ends_with("pdf") {
                let l = crate::pack::pack_list(p.clone()).unwrap();
                let first = l.iter().find(|i| !i.dir()).unwrap_or_else(|| panic!("{name}")).name().to_string();
                let got = crate::pack::pack_take(p.clone(), vec![first.clone()]).unwrap();
                println!("{name}: {} items, {first}: {:?}", l.len(), std::fs::read(&got[0]).map(|b| b.len()));
                assert!(got[0].to_string_lossy().contains("locked-"));
            }
        }
        crate::pack::forget();
    }
    #[test]
    fn opens_plain_rar() {
        let Some(dir) = std::env::var_os("RARS") else { return };
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let l = crate::pack::pack_list(p.clone()).unwrap();
            let names: Vec<String> = l.iter().filter(|i| !i.dir()).map(|i| i.name().to_string()).collect();
            let out = std::env::temp_dir().join(format!("glide-rar-{}", std::process::id()));
            for n in &names {
                std::fs::create_dir_all(&out).unwrap();
                let r = if has_ext(&p, "rar") { rar_unpack(&p, std::slice::from_ref(n), &out, None) } else { Ok(()) };
                println!("{:?}: {n}: {r:?} {:?}", e.file_name(), std::fs::metadata(out.join(Path::new(n).file_name().unwrap())).map(|m| m.len()).ok());
                std::fs::remove_dir_all(&out).unwrap();
            }
        }
    }
}
