//! Thumbnails.
//!
//! Photos are decoded with Windows' imaging component at reduced size, so a 4K
//! JPEG is never fully unpacked. Everything else (video, PDF, icons) comes from
//! the shell. Results are kept on disk, and the rest of an open folder is
//! prepared in the background so scrolling finds them ready.
use crate::ops;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, OnceLock};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::OleInitialize;

pub type Reply = Box<dyn FnOnce(Option<Vec<u8>>) + Send>;

struct Want {
    path: String,
    size: i32,
    icon: bool,
    reply: Reply,
}

#[derive(Default)]
struct Queue {
    /// On screen now; newest first.
    front: Vec<Want>,
    /// Prepared ahead for the open folder.
    warm: VecDeque<(String, i32, u64)>,
    warming: usize,
}
#[derive(Default)]
struct Pool {
    q: Mutex<Queue>,
    cv: Condvar,
}
struct Pools {
    photo: Pool,
    shell: Pool,
}
static POOLS: OnceLock<Pools> = OnceLock::new();
static ROUND: AtomicU64 = AtomicU64::new(0);
static CACHE: OnceLock<PathBuf> = OnceLock::new();

const PHOTO: [&str; 11] = ["jpg", "jpeg", "jfif", "png", "webp", "bmp", "gif", "tif", "tiff", "heic", "avif"];

pub fn is_photo(p: &str) -> bool {
    p.rsplit_once('.').is_some_and(|(_, e)| PHOTO.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn init(cache: PathBuf) {
    let _ = CACHE.set(cache.clone());
    std::thread::spawn(move || prune(&cache));
}

fn pools() -> &'static Pools {
    let mut first = false;
    let p = POOLS.get_or_init(|| {
        first = true;
        Pools { photo: Pool::default(), shell: Pool::default() }
    });
    if first {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        for _ in 0..cores.saturating_sub(2).clamp(3, 14) {
            std::thread::spawn(move || work(&pools().photo, cores / 2));
        }
        for _ in 0..(cores / 3).clamp(2, 5) {
            std::thread::spawn(|| work(&pools().shell, 2));
        }
    }
    p
}

/// `max_warm` keeps some workers free for what is on screen.
fn work(pool: &'static Pool, max_warm: usize) {
    let _ = unsafe { OleInitialize(None) };
    loop {
        let mut g = pool.q.lock().unwrap();
        let (want, ahead) = loop {
            if let Some(w) = g.front.pop() {
                break (Some(w), None);
            }
            if g.warming < max_warm.max(1) {
                let now = ROUND.load(SeqCst);
                if let Some(a) = g.warm.pop_front() {
                    if a.2 != now {
                        continue; // that folder is no longer open
                    }
                    g.warming += 1;
                    break (None, Some(a));
                }
            }
            g = pool.cv.wait(g).unwrap();
        };
        drop(g);
        if let Some(w) = want {
            (w.reply)(get(&w.path, w.size, w.icon));
        }
        if let Some((p, s, _)) = ahead {
            if !key(&p, s).is_some_and(|k| k.exists()) {
                get(&p, s, false);
            }
            pool.q.lock().unwrap().warming -= 1;
            pool.cv.notify_one();
        }
    }
}

pub fn request(path: String, size: i32, icon: bool, reply: Reply) {
    let p = if !icon && is_photo(&path) { &pools().photo } else { &pools().shell };
    p.q.lock().unwrap().front.push(Want { path, size, icon, reply });
    p.cv.notify_one();
}

/// Replaces the background work with these files.
pub fn warm(paths: Vec<String>, size: i32) {
    let round = ROUND.fetch_add(1, SeqCst) + 1;
    let (a, b): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| is_photo(p));
    for (pool, list) in [(&pools().photo, a), (&pools().shell, b)] {
        let mut q = pool.q.lock().unwrap();
        q.warm = list.into_iter().map(|p| (p, size, round)).collect();
        drop(q);
        pool.cv.notify_all();
    }
}

/// Cache file for this exact version of a file.
fn key(path: &str, size: i32) -> Option<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    if size > 512 {
        return None;
    }
    let m = std::fs::metadata(path).ok()?;
    let part = |salt: u8| {
        let mut h = std::hash::DefaultHasher::new();
        (salt, path.to_lowercase(), m.last_write_time(), m.file_size(), size).hash(&mut h);
        h.finish()
    };
    let (a, b) = (part(3), part(4));
    Some(CACHE.get()?.join(format!("{:02x}", a >> 56)).join(format!("{a:016x}{b:016x}")))
}

fn get(path: &str, size: i32, icon: bool) -> Option<Vec<u8>> {
    if icon && Path::new(path).is_dir() {
        // Asked only for folders that were given an icon.
        return ops::render(path, size, true);
    }
    if icon {
        // Only a logo of its own counts. For the rest Glide draws the icon.
        return if ops::has_logo(path) { ops::render(path, size, true) } else { None };
    }
    let file = key(path, size);
    if let Some(b) = file.as_ref().and_then(|f| std::fs::read(f).ok()) {
        return Some(b);
    }
    // Reading a file that is only in the cloud would download all of it. Windows may still have its picture.
    if crate::photos::away(Path::new(path)) {
        return ops::render_kept(path, size);
    }
    let out = if is_photo(path) { decode(Path::new(path), size as u32).ok().and_then(|p| p.encode(82)) } else { None };
    let out = out.or_else(|| ops::render(path, size, false))?;
    if let Some(f) = file {
        // Rename last, so a half-written file is never read back.
        let tmp = f.with_extension("tmp");
        let _ = std::fs::create_dir_all(f.parent()?);
        if std::fs::write(&tmp, &out).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    }
    Some(out)
}

/// Keeps the cache below 600 MB by dropping the oldest entries.
fn prune(dir: &Path) {
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .filter_map(|f| f.metadata().ok().map(|m| (m.modified().ok(), m.len(), f.path())))
        .collect();
    let mut total: u64 = all.iter().map(|a| a.1).sum();
    if total < 600 << 20 {
        return;
    }
    all.sort();
    for (_, len, p) in all {
        if total < 400 << 20 {
            break;
        }
        let _ = std::fs::remove_file(p);
        total -= len;
    }
}

pub struct Pixels {
    pub w: u32,
    pub h: u32,
    /// BGRA.
    pub px: Vec<u8>,
}

impl Pixels {
    pub fn opaque(&self) -> bool {
        self.px.chunks_exact(4).all(|p| p[3] == 255)
    }
    /// JPEG when nothing is transparent, otherwise PNG.
    pub fn encode(&self, quality: u8) -> Option<Vec<u8>> {
        if self.opaque() { self.jpeg(quality) } else { self.png() }
    }
    pub fn jpeg(&self, quality: u8) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let e = jpeg_encoder::Encoder::new(&mut out, quality);
        e.encode(&self.px, self.w.try_into().ok()?, self.h.try_into().ok()?, jpeg_encoder::ColorType::Bgra).ok()?;
        Some(out)
    }
    pub fn png(&self) -> Option<Vec<u8>> {
        let mut px = self.px.clone();
        px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, self.w, self.h);
        e.set_color(png::ColorType::Rgba);
        e.set_compression(png::Compression::Fast);
        e.write_header().ok()?.write_image_data(&px).ok()?;
        Some(out)
    }
}

thread_local!(static WIC: RefCell<Option<IWICImagingFactory>> = const { RefCell::new(None) });

/// Decodes a picture so that its longer side is at most `max`, upright.
pub fn decode(path: &Path, max: u32) -> Result<Pixels> {
    study(path, max).map(|s| s.0)
}

/// The same, with the full width and height and when it was taken (in seconds, or 0).
pub fn study(path: &Path, max: u32) -> Result<(Pixels, u32, u32, i64)> {
    unsafe {
        let f = WIC.with(|c| -> Result<IWICImagingFactory> {
            if let Some(f) = &*c.borrow() {
                return Ok(f.clone());
            }
            let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            *c.borrow_mut() = Some(f.clone());
            Ok(f)
        })?;
        let z = ops::z(path);
        let dec = f.CreateDecoderFromFilename(PCWSTR(z.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let k = (max as f64 / w.max(h).max(1) as f64).min(1.0);
        let (tw, th) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        let mut src: IWICBitmapSource = frame.clone().into();
        if k < 1.0 {
            // On JPEG this scales while decoding, which skips most of the work.
            let s = f.CreateBitmapScaler()?;
            s.Initialize(&src, tw, th, WICBitmapInterpolationModeFant)?;
            src = s.into();
        }
        let c = f.CreateFormatConverter()?;
        c.Initialize(&src, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut px = vec![0u8; tw as usize * th as usize * 4];
        c.CopyPixels(std::ptr::null(), tw * 4, &mut px)?;
        let turn = orientation(&frame).unwrap_or(1);
        let (w, h) = if turn >= 5 { (h, w) } else { (w, h) };
        Ok((upright(Pixels { w: tw, h: th, px }, turn), w, h, taken(&frame).unwrap_or(0)))
    }
}

/// "2025:06:01 10:20:30" as seconds. Only differences matter, so any calendar will do.
unsafe fn taken(f: &IWICBitmapFrameDecode) -> Option<i64> {
    let q = f.GetMetadataQueryReader().ok()?;
    let mut v = PROPVARIANT::default();
    q.GetMetadataByName(w!("/app1/ifd/exif/{ushort=36867}"), &mut v).ok()?;
    let s = windows::core::BSTR::try_from(&v).ok().map(|s| s.to_string());
    let _ = PropVariantClear(&mut v);
    let n: Vec<i64> = s?.split([':', ' ']).filter_map(|x| x.trim_matches('\0').parse().ok()).collect();
    let [y, mo, d, h, m, s] = n[..] else { return None };
    (y > 1900).then(|| ((((y * 12 + mo) * 31 + d) * 24 + h) * 60 + m) * 60 + s)
}

unsafe fn orientation(f: &IWICBitmapFrameDecode) -> Option<u16> {
    let q = f.GetMetadataQueryReader().ok()?;
    let mut v = PROPVARIANT::default();
    q.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut v).ok()?;
    let r = u16::try_from(&v).ok();
    let _ = PropVariantClear(&mut v);
    r
}

/// Applies the camera's orientation flag.
fn upright(p: Pixels, o: u16) -> Pixels {
    if !(2..=8).contains(&o) {
        return p;
    }
    let (w, h) = (p.w as usize, p.h as usize);
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; p.px.len()];
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let (a, b) = ((y * nw + x) * 4, (sy * w + sx) * 4);
            out[a..a + 4].copy_from_slice(&p.px[b..b + 4]);
        }
    }
    Pixels { w: nw as u32, h: nh as u32, px: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orientation_six_turns_clockwise() {
        // Two pixels side by side become a column, left pixel on top.
        let p = Pixels { w: 2, h: 1, px: vec![1, 1, 1, 255, 2, 2, 2, 255] };
        let r = upright(p, 6);
        assert_eq!((r.w, r.h, r.px[0], r.px[4]), (1, 2, 1, 2));
        let p = Pixels { w: 2, h: 1, px: vec![1, 1, 1, 255, 2, 2, 2, 255] };
        let r = upright(p, 8);
        assert_eq!((r.w, r.h, r.px[0], r.px[4]), (1, 2, 2, 1));
    }
}
