//! Text from pictures, video copies and PDF pages. Windows recognises the text
//! and encodes the video, on the graphics card where it can.
use crate::{remember, thumbs, tools, track, Undo};
use glide_engine::{Job, Op};
use lopdf::{dictionary, Document, Object, ObjectId};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::Arc;
use tauri::AppHandle;
use windows::core::HSTRING;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

type Res<T> = Result<T, String>;

/// Runs on a thread of its own that may wait for Windows' newer interfaces.
fn mta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let r = f();
        CoUninitialize();
        r
    })
    .join()
    .map_err(|_| "Something went wrong while reading this file".into())
}

/* Text in pictures */

/// A word and where it is, as parts of the width and height of the picture.
#[derive(serde::Serialize)]
pub struct Word {
    t: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
fn words(path: &Path) -> windows::core::Result<Vec<Vec<Word>>> {
    words_at(path, 6000, true)
}
/// Plain text, quicker and a little less exact. The calling thread must be set up for it.
pub fn quick_words(path: &Path) -> windows::core::Result<String> {
    let l = words_at(path, 2000, false)?;
    Ok(l.iter().map(|l| l.iter().map(|w| w.t.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n"))
}
fn words_at(path: &Path, most: u32, grow: bool) -> windows::core::Result<Vec<Vec<Word>>> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    let mut p = thumbs::decode(path, OcrEngine::MaxImageDimension()?.min(most))?;
    // Small print is recognised far better at twice the size.
    if p.w.max(p.h) <= if grow { 2200 } else { 1000 } {
        p = twice(&p);
    }
    let w = DataWriter::new()?;
    w.WriteBytes(&p.px)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&w.DetachBuffer()?, BitmapPixelFormat::Bgra8, p.w as i32, p.h as i32)?;
    let r = OcrEngine::TryCreateFromUserProfileLanguages()?.RecognizeAsync(&bmp)?.get()?;
    let (w, h) = (p.w as f32, p.h as f32);
    let mut lines = Vec::new();
    for l in r.Lines()? {
        let mut line = Vec::new();
        for o in l.Words()? {
            let b = o.BoundingRect()?;
            line.push(Word { t: o.Text()?.to_string(), x: b.X / w, y: b.Y / h, w: b.Width / w, h: b.Height / h });
        }
        lines.push(line);
    }
    Ok(lines)
}
fn twice(p: &thumbs::Pixels) -> thumbs::Pixels {
    let (w, h) = (p.w as usize, p.h as usize);
    let mut px = vec![0u8; w * h * 16];
    for y in 0..h * 2 {
        let (y0, y1) = (y / 2, (y / 2 + y % 2).min(h - 1));
        for x in 0..w * 2 {
            let (x0, x1) = (x / 2, (x / 2 + x % 2).min(w - 1));
            for c in 0..4 {
                let at = |x: usize, y: usize| p.px[(y * w + x) * 4 + c] as u32;
                px[(y * w * 2 + x) * 4 + c] = ((at(x0, y0) + at(x1, y0) + at(x0, y1) + at(x1, y1) + 2) / 4) as u8;
            }
        }
    }
    thumbs::Pixels { w: p.w * 2, h: p.h * 2, px }
}
#[tauri::command(async)]
pub fn read_text(path: PathBuf) -> Res<String> {
    let lines = read_lines(path)?;
    Ok(lines.iter().map(|l| l.iter().map(|w| w.t.as_str()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\r\n"))
}
fn read_lines(path: PathBuf) -> Res<Vec<Vec<Word>>> {
    mta(move || words(&path))?.map_err(|e| if e.code().is_ok() { "Windows has no text recognition for your language installed".into() } else { format!("The text can't be read: {}", e.message()) })
}

/* Video */

fn bitrate(h: u32, fps: f64) -> u32 {
    let b = match h {
        0..=480 => 1_400_000,
        481..=720 => 2_800_000,
        721..=1080 => 5_500_000,
        1081..=1440 => 10_000_000,
        _ => 20_000_000,
    };
    if fps > 35.0 { b / 2 * 3 } else { b }
}

/// `height` 0 keeps the picture as it is, which also avoids encoding it again.
fn make(job: &Job, path: &Path, span: Option<(f64, f64)>, height: u32) -> windows::core::Result<Result<PathBuf, &'static str>> {
    use windows::Foundation::TimeSpan;
    use windows_future::{AsyncActionProgressHandler, AsyncStatus};
    use windows::Media::MediaProperties::{MediaEncodingProfile, VideoEncodingQuality};
    use windows::Media::Transcoding::{MediaTranscoder, TranscodeFailureReason};
    use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let src = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.get()?;
    let own = MediaEncodingProfile::CreateFromFileAsync(&src)?.get()?;
    let video = own.Video()?;
    let (w, h) = (video.Width()?.max(2), video.Height()?.max(2));
    let fps = video.FrameRate().and_then(|f| Ok(f.Numerator()? as f64 / f.Denominator()?.max(1) as f64)).ok().filter(|f| *f > 1.0).unwrap_or(30.0);
    // The short side is what people mean by 1080p, also for upright video.
    let short = w.min(h);
    let mp4 = path.extension().is_some_and(|e| ["mp4", "m4v", "mov"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let profile = if height == 0 && mp4 {
        // Sound that is cut without encoding it again starts with a broken piece.
        if own.Audio().is_ok_and(|a| a.SampleRate().is_ok_and(|r| r > 0)) {
            own.SetAudio(&MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?.Audio()?)?;
        }
        own
    } else {
        let p = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?;
        let v = p.Video()?;
        let k = if height == 0 || height >= short { 1.0 } else { height as f64 / short as f64 };
        let even = |n: u32| ((n as f64 * k / 2.0).round() as u32 * 2).max(2);
        v.SetWidth(even(w))?;
        v.SetHeight(even(h))?;
        v.FrameRate()?.SetNumerator((fps * 1000.0).round() as u32)?;
        v.FrameRate()?.SetDenominator(1000)?;
        let most = bitrate(even(short), fps);
        let was = video.Bitrate().unwrap_or(0);
        // Never larger than the original, whatever it was made with.
        v.SetBitrate(if was > 0 && height > 0 { most.min((was as f64 * 0.75) as u32).max(200_000) } else { most })?;
        p
    };
    let t = MediaTranscoder::new()?;
    t.SetHardwareAccelerationEnabled(true)?;
    if let Some((a, b)) = span {
        t.SetTrimStartTime(TimeSpan { Duration: (a * 1e7) as i64 })?;
        t.SetTrimStopTime(TimeSpan { Duration: (b * 1e7) as i64 })?;
    }
    let tag = if span.is_some() { " trimmed" } else { "" };
    let tag = if height > 0 { format!("{tag} {height}p") } else { tag.into() };
    let ext = if mp4 && height == 0 { path.extension().unwrap_or_default().to_string_lossy().into_owned() } else { "mp4".into() };
    let name = tools::free(dir, &format!("{stem}{tag}"), &format!(".{ext}"));
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir))?.get()?;
    let out = folder.CreateFileAsync(&HSTRING::from(name.file_name().unwrap_or_default()), CreationCollisionOption::GenerateUniqueName)?.get()?;
    let made = PathBuf::from(out.Path()?.to_os_string());
    let run = || -> windows::core::Result<Result<(), &'static str>> {
        let ready = t.PrepareFileTranscodeAsync(&src, &out, &profile)?.get()?;
        if !ready.CanTranscode()? {
            return Ok(Err(if ready.FailureReason()? == TranscodeFailureReason::CodecNotFound { "Windows has no decoder for this video" } else { "This kind of video can't be converted" }));
        }
        let op = ready.TranscodeAsync()?;
        let at = Arc::new(AtomicU32::new(0));
        let p = at.clone();
        op.SetProgress(&AsyncActionProgressHandler::new(move |_, v| {
            p.store(*v as u32, SeqCst);
            Ok(())
        }))?;
        let label = made.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut told = 0;
        while op.Status()? == AsyncStatus::Started {
            if job.stopping() {
                op.Cancel()?;
                return Ok(Err(""));
            }
            let now = at.load(SeqCst).min(99);
            job.step(now.saturating_sub(told) as u64, &label);
            told = told.max(now);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        op.GetResults()?;
        job.step((100 - told) as u64, &label);
        Ok(Ok(()))
    };
    let r = run();
    if !matches!(r, Ok(Ok(()))) {
        // Only the unfinished file made above. Windows may still be letting go of it.
        for _ in 0..40 {
            if std::fs::remove_file(&made).is_ok() || !made.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    r.map(|r| r.map(|()| made))
}

#[tauri::command(async)]
pub fn video_make(app: AppHandle, paths: Vec<PathBuf>, span: Option<(f64, f64)>, height: u32) -> Res<()> {
    let dest = paths.first().and_then(|p| p.parent()).ok_or("Nothing selected")?.to_path_buf();
    let title = crate::name_of(&paths);
    let a = app.clone();
    let job = Job::custom(Op::Archive, paths.len() as u64 * 100, move |job| {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut made = Vec::new();
        // One after another: the encoder is a single piece of hardware.
        for p in paths {
            if job.stopping() {
                break;
            }
            match make(job, &p, span, height) {
                Ok(Ok(out)) => made.push(out),
                Ok(Err("")) => {}
                Ok(Err(why)) => job.report(&p, why),
                Err(e) if e.code().0 as u32 == 0x8007_0005 => job.report(&p, "Access denied"),
                Err(e) if e.code().0 as u32 == 0x8007_0070 => job.report(&p, "The drive is full"),
                Err(_) => job.report(&p, "Windows can't read this video. It may be damaged or of a kind it doesn't know"),
            }
        }
        if !made.is_empty() {
            remember(&a, Undo::Create(made));
        }
    });
    track(&app, job, title, dest);
    Ok(())
}

/* PDF */

pub fn load(p: &Path) -> Res<Document> {
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let key = crate::lock::key(p);
    let d = match &key {
        Some(k) => Document::load_with_password(p, k),
        None => match Document::load(p) {
            // Restricted but not locked: the empty password opens it.
            Ok(d) if d.is_encrypted() || d.trailer.has(b"Encrypt") => Document::load_with_password(p, "").map(|mut d| {
                d.trailer.remove(b"Encrypt");
                d.encryption_state = None;
                d
            }),
            d => d,
        },
    };
    let d = match d {
        Err(lopdf::Error::InvalidPassword) => return Err(crate::lock::ask(p)),
        d => d.map_err(|e| format!("{name} can't be read: {e}"))?,
    };
    if d.is_encrypted() || d.trailer.has(b"Encrypt") {
        return Err(crate::lock::ask(p));
    }
    if d.get_pages().is_empty() { Err(format!("{name} has no pages")) } else { Ok(d) }
}

/// What a page takes over from the tree above it moves into the page itself.
pub fn inherit(d: &mut Document, id: ObjectId) {
    for key in [&b"Resources"[..], b"MediaBox", b"CropBox", b"Rotate"] {
        let mut at = id;
        let mut value = None;
        for _ in 0..50 {
            let Ok(o) = d.get_dictionary(at) else { break };
            if let Ok(v) = o.get(key) {
                value = Some(v.clone());
                break;
            }
            match o.get(b"Parent").and_then(Object::as_reference) {
                Ok(p) => at = p,
                Err(_) => break,
            }
        }
        if let (Some(v), Ok(page)) = (value, d.get_object_mut(id).and_then(Object::as_dict_mut)) {
            page.set(key, v);
        }
    }
}

/// One page of the new order: which file it is from (0 is the document itself),
/// its number there, and how far it was turned.
#[derive(serde::Deserialize)]
pub struct Leaf {
    from: usize,
    page: u32,
    turn: i64,
}
/// Puts the pages into a new order. The document stays the same one, so its
/// contents, forms and links are kept.
fn arrange(mut d: Document, others: Vec<Document>, order: &[Leaf]) -> Res<Document> {
    let mut files = vec![d.get_pages()];
    for mut o in others {
        o.renumber_objects_with(d.max_id + 1);
        let pages = o.get_pages();
        for &id in pages.values() {
            inherit(&mut o, id);
        }
        d.max_id = d.max_id.max(o.max_id);
        d.objects.extend(o.objects);
        files.push(pages);
    }
    for id in files[0].values().copied().collect::<Vec<_>>() {
        inherit(&mut d, id);
    }
    let root = d.trailer.get(b"Root").and_then(Object::as_reference).map_err(|e| e.to_string())?;
    let tree = d.new_object_id();
    let mut kids = Vec::new();
    for l in order {
        let id = *files.get(l.from).and_then(|f| f.get(&l.page)).ok_or("No such page")?;
        if kids.contains(&Object::Reference(id)) {
            return Err("A page can't be there twice".into());
        }
        let p = d.get_object_mut(id).and_then(Object::as_dict_mut).map_err(|e| e.to_string())?;
        let was = p.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0);
        p.set("Rotate", (was + l.turn).rem_euclid(360));
        p.set("Parent", tree);
        kids.push(Object::Reference(id));
    }
    if kids.is_empty() {
        return Err("At least one page has to stay".into());
    }
    d.objects.insert(tree, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }.into());
    d.get_object_mut(root).and_then(Object::as_dict_mut).map_err(|e| e.to_string())?.set("Pages", tree);
    // Pages that were taken out must not stay hidden in the file.
    let kept: HashSet<ObjectId> = order.iter().map(|l| files[l.from][&l.page]).collect();
    for id in files.iter().flat_map(|f| f.values()).filter(|i| !kept.contains(i)) {
        d.objects.remove(id);
    }
    d.prune_objects();
    Ok(d)
}

/// Saves a new page order, as a copy or in place. The old version goes to the Recycle Bin.
#[tauri::command(async)]
pub fn pdf_arrange(app: AppHandle, path: PathBuf, others: Vec<PathBuf>, order: Vec<Leaf>, copy: bool) -> Res<String> {
    let d = load(&path)?;
    let more = others.iter().map(|p| load(p)).collect::<Res<Vec<_>>>()?;
    let d = arrange(d, more, &order)?;
    keep(&app, &path, d, copy, "pages")
}

/// Saves a changed document, as a copy or in place. A protected one stays protected.
pub fn keep(app: &AppHandle, path: &Path, mut d: Document, copy: bool, tag: &str) -> Res<String> {
    if let Some(k) = crate::lock::key(path) {
        crate::lock::pdf_lock(&mut d, &k)?;
    }
    let mut data = Vec::new();
    d.save_to(&mut data).map_err(|e| e.to_string())?;
    if copy {
        let at = tools::free(path.parent().unwrap_or(Path::new("")), &format!("{} {tag}", path.file_stem().unwrap_or_default().to_string_lossy()), ".pdf");
        std::fs::write(&at, data).map_err(crate::files::err)?;
        remember(app, Undo::Create(vec![at.clone()]));
        if let Some(k) = crate::lock::key(path) {
            crate::lock::key_keep(at.clone(), k);
        }
        return Ok(at.file_name().unwrap_or_default().to_string_lossy().into_owned());
    }
    crate::edit::swap(app, path, &data)?;
    Ok(path.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/// The lines of words in a picture, with where each word is.
#[tauri::command(async)]
pub fn picture_words(path: PathBuf) -> Res<Vec<Vec<Word>>> {
    read_lines(path)
}

/// The lines of words in a picture the page drew, such as a scanned page.
#[tauri::command(async)]
pub fn read_picture(request: tauri::ipc::Request<'_>) -> Res<Vec<Vec<Word>>> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let tauri::ipc::InvokeBody::Raw(b) = request.body() else { return Err("No picture".into()) };
    let p = std::env::temp_dir().join(format!("glide-page-{}-{}", std::process::id(), NEXT.fetch_add(1, SeqCst)));
    std::fs::write(&p, b).map_err(crate::files::err)?;
    let r = read_lines(p.clone());
    let _ = std::fs::remove_file(&p);
    r
}

/// Builds one document out of pages of others, in the order given.
pub fn assemble(parts: Vec<(Document, Option<Vec<u32>>)>) -> Res<Document> {
    let mut out = Document::with_version("1.7");
    let mut kids: Vec<ObjectId> = Vec::new();
    let mut next = 1;
    for (mut d, want) in parts {
        d.renumber_objects_with(next);
        next = d.max_id + 1;
        let pages = d.get_pages();
        let order: Vec<ObjectId> = match want {
            Some(w) => w.iter().filter_map(|n| pages.get(n).copied()).collect(),
            None => pages.values().copied().collect(),
        };
        let keep: HashSet<ObjectId> = order.iter().copied().collect();
        for &id in &keep {
            inherit(&mut d, id);
        }
        for id in pages.values().filter(|i| !keep.contains(i)) {
            d.objects.remove(id);
        }
        out.objects.extend(d.objects);
        kids.extend(order);
    }
    if kids.is_empty() {
        return Err("No such pages".into());
    }
    out.max_id = next;
    let tree = out.new_object_id();
    for id in &kids {
        if let Ok(p) = out.get_object_mut(*id).and_then(Object::as_dict_mut) {
            p.set("Parent", tree);
            p.remove(b"StructParents");
        }
    }
    let count = kids.len() as i64;
    out.objects.insert(tree, dictionary! { "Type" => "Pages", "Count" => count, "Kids" => kids.into_iter().map(Object::Reference).collect::<Vec<_>>() }.into());
    let root = out.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    out.trailer.set("Root", root);
    out.prune_objects();
    out.renumber_objects();
    Ok(out)
}

/// Reads "1-3, 5, 8-" as page numbers.
fn pages(s: &str, last: u32) -> Res<Vec<u32>> {
    let mut v = Vec::new();
    for part in s.split([',', ';', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        let bad = || format!("\"{part}\" isn't a page between 1 and {last}");
        let n = |t: &str, or: u32| if t.is_empty() { Ok(or) } else { t.parse::<u32>().map_err(|_| bad()) };
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (n(a, 1)?, n(b, last)?),
            None => (n(part, 0)?, n(part, 0)?),
        };
        // The same page twice would need a copy of it.
        if a < 1 || b > last || a > b || (a..=b).any(|p| v.contains(&p)) {
            return Err(bad());
        }
        v.extend(a..=b);
    }
    if v.is_empty() { Err("Type the pages you want, such as 1-3, 5".into()) } else { Ok(v) }
}

#[tauri::command(async)]
pub fn pdf_pages(path: PathBuf) -> Res<usize> {
    Ok(load(&path)?.get_pages().len())
}

fn save(app: &AppHandle, mut d: Document, at: PathBuf) -> Res<String> {
    d.save(&at).map_err(|e| e.to_string())?;
    remember(app, Undo::Create(vec![at.clone()]));
    Ok(at.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

#[tauri::command(async)]
pub fn pdf_merge(app: AppHandle, paths: Vec<PathBuf>) -> Res<String> {
    let first = paths.first().ok_or("Nothing selected")?;
    let at = tools::free(first.parent().unwrap_or(Path::new("")), &format!("{} merged", first.file_stem().unwrap_or_default().to_string_lossy()), ".pdf");
    let parts = paths.iter().map(|p| Ok((load(p)?, None))).collect::<Res<Vec<_>>>()?;
    save(&app, assemble(parts)?, at)
}

/// Some pages as one new file, or with no pages named, every page as its own.
#[tauri::command(async)]
pub fn pdf_split(app: AppHandle, path: PathBuf, wanted: String) -> Res<String> {
    let d = load(&path)?;
    let last = d.get_pages().len() as u32;
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    if !wanted.trim().is_empty() {
        let list = pages(&wanted, last)?;
        let tag: String = wanted.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
        return save(&app, assemble(vec![(d, Some(list))])?, tools::free(dir, &format!("{stem} pages {}", tag.trim()), ".pdf"));
    }
    let to = tools::free(dir, &format!("{stem} pages"), "");
    std::fs::create_dir(&to).map_err(|e| e.to_string())?;
    let digits = last.to_string().len();
    let (a, dest, made) = (app.clone(), dir.to_path_buf(), to.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let job = Job::custom(Op::Archive, last as u64, move |job| {
        for n in 1..=last {
            let name = format!("{stem} {n:0digits$}.pdf");
            if !job.step(0, &name) {
                break;
            }
            let at = to.join(&name);
            if let Err(e) = assemble(vec![(d.clone(), Some(vec![n]))]).and_then(|mut d| d.save(&at).map(|_| ()).map_err(|e| e.to_string())) {
                job.report(&at, &e);
            }
            job.step(1, &name);
        }
        remember(&a, Undo::Create(vec![to]));
    });
    track(&app, job, crate::name_of(&[path]), dest);
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_page_lists() {
        assert_eq!(pages("1-3, 5", 9).unwrap(), [1, 2, 3, 5]);
        assert_eq!(pages("8-, 1", 9).unwrap(), [8, 9, 1]);
        for bad in ["", "0", "10", "3-1", "x", "1, 1"] {
            assert!(pages(bad, 9).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod arrange_tests {
    use super::*;
    fn doc(n: u32) -> Document {
        let mut d = Document::with_version("1.7");
        let tree = d.new_object_id();
        let kids: Vec<Object> = (0..n).map(|k| d.add_object(dictionary! { "Type" => "Page", "Parent" => tree, "Mark" => k as i64 + 1 }).into()).collect();
        d.objects.insert(tree, dictionary! { "Type" => "Pages", "Count" => n as i64, "Kids" => kids, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 200.into()], "Rotate" => 90 }.into());
        let root = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree, "Keep" => "me" });
        d.trailer.set("Root", root);
        d
    }
    #[test]
    fn new_order() {
        let l = |from, page, turn| Leaf { from, page, turn };
        let d = arrange(doc(3), vec![doc(2)], &[l(0, 3, 0), l(1, 2, 90), l(0, 1, -90)]).unwrap();
        let got: Vec<(i64, i64, usize)> = d.get_pages().values().map(|&id| { let p = d.get_dictionary(id).unwrap(); (p.get(b"Mark").unwrap().as_i64().unwrap(), p.get(b"Rotate").unwrap().as_i64().unwrap(), p.get(b"MediaBox").unwrap().as_array().unwrap().len()) }).collect();
        assert_eq!(got, [(3, 90, 4), (2, 180, 4), (1, 0, 4)]);
        assert!(d.catalog().unwrap().has(b"Keep"));
        assert_eq!(d.objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.has(b"Mark"))).count(), 3, "taken out pages are gone");
        assert!(arrange(doc(2), vec![], &[]).is_err());
        assert!(arrange(doc(2), vec![], &[l(0, 1, 0), l(0, 1, 0)]).is_err());
    }
}
