//! Files between this PC and a phone over the local network. The phone needs
//! only its browser: a QR code leads it to a page that Glide itself serves.
//!
//! Small files travel many to one request and large ones in pieces over several
//! connections, so neither the number of files nor a lost connection slows it down.
use crate::files::{err, Res};
use crate::{remember, thumbs, Undo};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::AppHandle;

struct Out {
    /// Place in the list of chosen items this file belongs to.
    top: usize,
    rel: String,
    path: PathBuf,
    size: u64,
    time: f64,
}
/// A large file that is still arriving.
struct Coming {
    file: File,
    tmp: PathBuf,
    want: PathBuf,
    size: u64,
    time: f64,
    have: HashMap<u64, u64>,
}
struct Share {
    token: String,
    port: u16,
    name: String,
    dir: PathBuf,
    tops: Vec<(String, bool)>,
    files: Mutex<Vec<Out>>,
    ready: AtomicBool,
    stop: AtomicBool,
    coming: Mutex<HashMap<String, Coming>>,
    /// Small files already written, so a request sent twice writes once.
    done: Mutex<HashSet<String>>,
    made: Mutex<BTreeSet<PathBuf>>,
    names: Mutex<()>,
    devices: Mutex<HashMap<IpAddr, String>>,
    got: AtomicU64,
    got_files: AtomicU32,
    sent: AtomicU64,
    sent_files: AtomicU32,
    open: AtomicU32,
    last: Mutex<String>,
    trouble: Mutex<String>,
}
static NOW: Mutex<Option<Arc<Share>>> = Mutex::new(None);
/// Pieces up to this size are held in memory; also the size of one read.
const BUF: usize = 1 << 20;

/* Addresses */

/// IPv4 addresses a phone could reach, the likeliest first.
fn addresses() -> Vec<(String, Ipv4Addr)> {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut v: Vec<(u32, String, Ipv4Addr)> = Vec::new();
    unsafe {
        let mut n = 32_768u32;
        for _ in 0..4 {
            let mut b = vec![0u64; n as usize / 8 + 1];
            let first = b.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let r = GetAdaptersAddresses(AF_INET.0 as u32, GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER, None, Some(first), &mut n);
            if r == 111 {
                continue;
            }
            let mut a = if r == 0 { first } else { std::ptr::null_mut() };
            while !a.is_null() {
                let i = &*a;
                a = i.Next;
                let name = i.FriendlyName.to_string().unwrap_or_default();
                let about = i.Description.to_string().unwrap_or_default().to_lowercase();
                if i.OperStatus != IfOperStatusUp || i.IfType == 24 || i.IfType == 131 {
                    continue;
                }
                let virt = ["virtual", "hyper-v", "vmware", "vpn", "tap-", "tunnel", "wireguard", "docker", "wsl"].iter().any(|w| about.contains(w) || name.to_lowercase().contains(w));
                // The PC's own hotspot is a virtual adapter too, and just what is wanted.
                let spot = about.contains("wi-fi direct");
                let mut u = i.FirstUnicastAddress;
                while !u.is_null() {
                    let s = (*u).Address.lpSockaddr as *const SOCKADDR_IN;
                    if !s.is_null() {
                        let ip = Ipv4Addr::from(u32::from_be((*s).sin_addr.S_un.S_addr));
                        let gate = !i.FirstGatewayAddress.is_null();
                        if !ip.is_loopback() && !ip.is_link_local() {
                            let rank = if spot { 1 } else if virt { 6 } else { (if i.IfType == 71 { 0 } else { 2 }) + if gate { 0 } else { 3 } };
                            v.push((rank, name.clone(), ip));
                        }
                    }
                    u = (*u).Next;
                }
            }
            break;
        }
    }
    v.sort_by_key(|x| x.0);
    // Networks of virtual machines lead no phone here, unless there is nothing else.
    if v.first().is_some_and(|x| x.0 < 6) {
        v.retain(|x| x.0 < 6);
    }
    v.into_iter().map(|x| (x.1, x.2)).collect()
}

/* HTTP */

struct Ask {
    method: String,
    path: String,
    query: HashMap<String, String>,
    head: HashMap<String, String>,
}
fn read_head(r: &mut impl Read) -> Option<Ask> {
    let mut b = Vec::with_capacity(1024);
    let mut one = [0u8; 1];
    while !b.ends_with(b"\r\n\r\n") {
        if b.len() > 32_768 || r.read(&mut one).ok()? == 0 {
            return None;
        }
        b.push(one[0]);
    }
    let t = String::from_utf8_lossy(&b).into_owned();
    let mut lines = t.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let head = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).collect();
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let query = q.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_string(), crate::edit::percent(v))).collect();
    Some(Ask { method, path: crate::edit::percent(path), query, head })
}
fn answer(w: &mut TcpStream, code: u16, kind: &str, more: &str, body: &[u8], only_head: bool) -> std::io::Result<()> {
    let word = match code {
        200 => "OK",
        206 => "Partial Content",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        507 => "Insufficient Storage",
        _ => "Error",
    };
    let h = format!("HTTP/1.1 {code} {word}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n{more}\r\n", body.len());
    let mut v = h.into_bytes();
    if !only_head {
        v.extend_from_slice(body);
    }
    w.write_all(&v)
}

fn serve(s: Arc<Share>, l: TcpListener) {
    use windows::Win32::System::Power::*;
    let _ = l.set_nonblocking(true);
    // The PC must not fall asleep while the phone sends. Ends with this thread.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
    while !s.stop.load(SeqCst) {
        match l.accept() {
            Ok((c, from)) => {
                // Browsers open a handful; more than this is something else.
                if s.open.load(SeqCst) > 64 {
                    continue;
                }
                let s = s.clone();
                s.open.fetch_add(1, SeqCst);
                std::thread::spawn(move || {
                    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
                    let _ = talk(&s, c, from.ip());
                    s.open.fetch_sub(1, SeqCst);
                });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(12)),
        }
    }
}
fn talk(s: &Arc<Share>, c: TcpStream, from: IpAddr) -> std::io::Result<()> {
    c.set_nonblocking(false)?;
    c.set_nodelay(true)?;
    c.set_read_timeout(Some(Duration::from_secs(30)))?;
    c.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut w = c.try_clone()?;
    let mut r = BufReader::with_capacity(256 << 10, c);
    while !s.stop.load(SeqCst) {
        let Some(a) = read_head(&mut r) else { break };
        let only_head = a.method == "HEAD";
        let Some(rest) = a.path.strip_prefix(&format!("/{}/", s.token)).map(String::from) else {
            answer(&mut w, 404, "text/plain", "Connection: close\r\n", b"This link is no longer open. Scan the code again.", only_head)?;
            break;
        };
        let agent = a.head.get("user-agent").cloned().unwrap_or_default();
        s.devices.lock().unwrap().entry(from).or_insert_with(|| device(&agent));
        let mut part = rest.splitn(3, '/');
        match (a.method.as_str(), part.next().unwrap_or("")) {
            ("GET" | "HEAD", "") => answer(&mut w, 200, "text/html; charset=utf-8", "Content-Security-Policy: default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src 'self' data: blob:\r\n", include_str!("phone.html").as_bytes(), only_head)?,
            ("GET", "list") => {
                let ready = s.ready.load(SeqCst);
                let f = s.files.lock().unwrap();
                let items: Vec<_> = s.tops.iter().enumerate().map(|(k, (name, dir))| {
                    let mine = f.iter().enumerate().filter(|(_, f)| f.top == k);
                    let (n, size) = mine.clone().fold((0u64, 0u64), |a, (_, f)| (a.0 + 1, a.1 + f.size));
                    let at = mine.map(|m| m.0).next();
                    serde_json::json!({ "name": name, "dir": dir, "count": n, "size": size, "at": at, "picture": !dir && picture(name) })
                }).collect();
                let b = serde_json::json!({ "pc": s.name, "folder": s.dir.file_name().map_or(s.dir.to_string_lossy(), |n| n.to_string_lossy()), "ready": ready, "items": items }).to_string();
                drop(f);
                answer(&mut w, 200, "application/json", "", b.as_bytes(), false)?;
            }
            ("GET", "small") => {
                let k = part.next().and_then(|n| n.parse::<usize>().ok());
                let p = k.and_then(|k| s.files.lock().unwrap().get(k).map(|f| f.path.clone()));
                let b = p.filter(|p| picture(&p.to_string_lossy())).and_then(|p| thumbs::decode(&p, 200).ok()).and_then(|d| d.jpeg(80));
                match b {
                    Some(b) => answer(&mut w, 200, "image/jpeg", "", &b, false)?,
                    None => answer(&mut w, 404, "text/plain", "", b"", false)?,
                }
            }
            ("GET" | "HEAD", "file") => {
                let k = part.next().and_then(|n| n.parse::<usize>().ok());
                let f = k.and_then(|k| s.files.lock().unwrap().get(k).map(|f| (f.path.clone(), f.rel.clone())));
                match f {
                    Some((p, rel)) => send_file(s, &mut w, &p, rel.rsplit('/').next().unwrap_or(""), a.head.get("range"), only_head)?,
                    None => answer(&mut w, 404, "text/plain", "", b"", only_head)?,
                }
            }
            ("GET", "zip") => send_zip(s, &mut w, a.query.get("top").and_then(|t| t.parse().ok()))?,
            ("POST", "up") => {
                let n: u64 = a.head.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
                let mut body = (&mut r).take(n);
                match take_in(s, &mut body) {
                    Ok(()) => answer(&mut w, 200, "application/json", "", b"{}", false)?,
                    Err(e) => {
                        *s.trouble.lock().unwrap() = e.clone();
                        answer(&mut w, 507, "text/plain; charset=utf-8", "Connection: close\r\n", e.as_bytes(), false)?;
                        break;
                    }
                }
            }
            _ => answer(&mut w, 404, "text/plain", "", b"", only_head)?,
        }
    }
    Ok(())
}
fn device(agent: &str) -> String {
    for (k, n) in [("iPhone", "iPhone"), ("iPad", "iPad"), ("Android", "Android phone"), ("Windows", "Windows PC"), ("Macintosh", "Mac"), ("Linux", "Linux PC")] {
        if agent.contains(k) {
            return n.into();
        }
    }
    "Device".into()
}
fn picture(n: &str) -> bool {
    n.rsplit('.').next().is_some_and(|e| ["jpg", "jpeg", "png", "webp", "gif", "bmp", "heic"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/* From the PC */

/// Names in any language, in the way every browser reads them.
fn saved_as(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_ascii_graphic() && !"\"\\%;".contains(c) || c == ' ' { c } else { '_' }).collect();
    let full: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("Content-Disposition: attachment; filename=\"{safe}\"; filename*=UTF-8''{full}\r\n")
}
fn send_file(s: &Share, w: &mut TcpStream, p: &Path, name: &str, range: Option<&String>, only_head: bool) -> std::io::Result<()> {
    let Ok(mut f) = File::open(p) else { return answer(w, 404, "text/plain", "", b"This file is gone", only_head) };
    let size = f.metadata()?.len();
    let mut span = (0, size);
    let mut code = "200 OK".to_string();
    let mut more = String::new();
    if let Some((a, b)) = range.and_then(|r| r.strip_prefix("bytes=")).filter(|r| !r.contains(',')).and_then(|r| r.split_once('-')) {
        let got = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => Some((a, (b.saturating_add(1)).min(size))),
            (Ok(a), _) => Some((a, size)),
            (_, Ok(b)) => Some((size.saturating_sub(b), size)),
            _ => None,
        };
        match got {
            Some((a, b)) if a < b => {
                span = (a, b);
                code = "206 Partial Content".into();
                more = format!("Content-Range: bytes {a}-{}/{size}\r\n", b - 1);
            }
            _ => return answer(w, 416, "text/plain", &format!("Content-Range: bytes */{size}\r\n"), b"", only_head),
        }
    }
    let len = span.1 - span.0;
    write!(w, "HTTP/1.1 {code}\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{more}{}\r\n", saved_as(name))?;
    if only_head {
        return Ok(());
    }
    *s.last.lock().unwrap() = name.into();
    f.seek(SeekFrom::Start(span.0))?;
    let mut b = vec![0u8; BUF];
    let mut left = len;
    while left > 0 {
        let n = f.read(&mut b[..BUF.min(left as usize)])?;
        if n == 0 || s.stop.load(SeqCst) {
            // Fewer bytes than promised: the browser sees that it broke off.
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        w.write_all(&b[..n])?;
        left -= n as u64;
        s.sent.fetch_add(n as u64, SeqCst);
    }
    if span.1 == size {
        s.sent_files.fetch_add(1, SeqCst);
    }
    Ok(())
}

/// What each file takes in the archive besides its contents.
struct Entry {
    name: Vec<u8>,
    path: PathBuf,
    size: u64,
    stamp: (u16, u16),
}
impl Entry {
    fn big(&self) -> bool {
        self.size >= 0xFFFF_FFFF
    }
    fn local(&self) -> u64 {
        30 + self.name.len() as u64 + if self.big() { 20 } else { 0 }
    }
    fn tail(&self) -> u64 {
        if self.big() { 24 } else { 16 }
    }
}
fn dos_time(t: f64) -> (u16, u16) {
    let s = crate::pack::local_text(UNIX_EPOCH + Duration::from_secs_f64(t.max(0.0)));
    let n: Vec<u16> = s.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect();
    if n.len() < 5 || n[0] < 1980 { (0, 33) } else { (n[3] << 11 | n[4] << 5 | n.get(5).copied().unwrap_or(0) / 2, (n[0] - 1980) << 9 | n[1] << 5 | n[2]) }
}
/// One archive without compression, made while it is sent. Its size is known
/// from the start, so the phone can show how far it is.
fn send_zip(s: &Share, w: &mut TcpStream, top: Option<usize>) -> std::io::Result<()> {
    let list: Vec<Entry> = s.files.lock().unwrap().iter().filter(|f| top.is_none_or(|t| t == f.top)).map(|f| Entry { name: f.rel.clone().into_bytes(), path: f.path.clone(), size: f.size, stamp: dos_time(f.time) }).collect();
    let name = match top.and_then(|t| s.tops.get(t)) {
        Some((n, _)) => format!("{n}.zip"),
        None => format!("From {}.zip", s.name),
    };
    let mut at = 0u64;
    let mut dir = 0u64;
    for e in &list {
        let far = at >= 0xFFFF_FFFF;
        dir += 46 + e.name.len() as u64 + if e.big() || far { 28 } else { 0 };
        at += e.local() + e.size + e.tail();
    }
    let huge = at >= 0xFFFF_FFFF || dir >= 0xFFFF_FFFF || list.len() >= 0xFFFF;
    let total = at + dir + 22 + if huge { 76 } else { 0 };
    write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {total}\r\nCache-Control: no-store\r\n{}\r\n", saved_as(&name))?;
    *s.last.lock().unwrap() = name;
    write_zip(&list, at, dir, huge, w, |n| s.sent.fetch_add(n, SeqCst), || s.stop.load(SeqCst))?;
    s.sent_files.fetch_add(list.len() as u32, SeqCst);
    Ok(())
}
const AHEAD: usize = 96;
/// Opening a small file takes longer than reading it, so the next ones are read side by side.
fn read_ahead(list: &[Entry]) -> std::collections::VecDeque<Option<Vec<u8>>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<Mutex<Option<Vec<u8>>>> = list.iter().map(|_| Mutex::default()).collect();
    let small = |e: &Entry| e.size > 0 && e.size <= 512 << 10;
    std::thread::scope(|c| {
        for _ in 0..list.iter().filter(|e| small(e)).count().min(12) {
            c.spawn(|| loop {
                let k = next.fetch_add(1, SeqCst);
                let Some(e) = list.get(k) else { break };
                // One that changed its size meanwhile is left to the careful way.
                if small(e) {
                    *out[k].lock().unwrap() = std::fs::read(&e.path).ok().filter(|d| d.len() as u64 == e.size);
                }
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap()).collect()
}
fn write_zip(list: &[Entry], end: u64, dir: u64, huge: bool, w: &mut impl Write, told: impl Fn(u64) -> u64, stop: impl Fn() -> bool) -> std::io::Result<()> {
    // Small files are gathered, so thousands of them don't mean thousands of packets.
    let mut w = std::io::BufWriter::with_capacity(BUF, w);
    let mut b = vec![0u8; BUF];
    let mut central = Vec::new();
    let mut at = 0u64;
    let mut ahead = std::collections::VecDeque::new();
    for (k, e) in list.iter().enumerate() {
        if k % AHEAD == 0 {
            ahead = read_ahead(&list[k..list.len().min(k + AHEAD)]);
        }
        let held = ahead.pop_front().flatten();
        if stop() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let need: u16 = if e.big() { 45 } else { 20 };
        let mut h = Vec::with_capacity(64 + e.name.len());
        h.extend(0x0403_4b50u32.to_le_bytes());
        // Sizes follow the contents, and names are UTF-8.
        for v in [need, 0x0808, 0, e.stamp.0, e.stamp.1] {
            h.extend(v.to_le_bytes());
        }
        h.extend([0u8; 4]);
        h.extend(if e.big() { [0xFFu8; 8] } else { [0u8; 8] });
        h.extend((e.name.len() as u16).to_le_bytes());
        h.extend((if e.big() { 20u16 } else { 0 }).to_le_bytes());
        h.extend(&e.name);
        if e.big() {
            h.extend([1u8, 0, 16, 0]);
            h.extend([0u8; 16]);
        }
        w.write_all(&h)?;
        let mut crc = crc32fast::Hasher::new();
        let mut left = e.size;
        if let Some(d) = &held {
            crc.update(d);
            w.write_all(d)?;
            left = 0;
            told(e.size);
        }
        let mut f = if left > 0 { File::open(&e.path).ok() } else { None };
        while left > 0 {
            let n = BUF.min(left as usize);
            let got = f.as_mut().and_then(|f| f.read(&mut b[..n]).ok()).unwrap_or(0);
            if got == 0 {
                // It became shorter or went away. Breaking off is better than a wrong file.
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            crc.update(&b[..got]);
            w.write_all(&b[..got])?;
            left -= got as u64;
            told(got as u64);
        }
        let crc = crc.finalize();
        w.write_all(&0x0807_4b50u32.to_le_bytes())?;
        w.write_all(&crc.to_le_bytes())?;
        for _ in 0..2 {
            if e.big() { w.write_all(&e.size.to_le_bytes())? } else { w.write_all(&(e.size as u32).to_le_bytes())? }
        }
        let far = at >= 0xFFFF_FFFF;
        let wide = e.big() || far;
        central.extend(0x0201_4b50u32.to_le_bytes());
        for v in [if wide { 45u16 } else { 20 }, if wide { 45 } else { 20 }, 0x0808, 0, e.stamp.0, e.stamp.1] {
            central.extend(v.to_le_bytes());
        }
        central.extend(crc.to_le_bytes());
        for _ in 0..2 {
            central.extend((if wide { u32::MAX } else { e.size as u32 }).to_le_bytes());
        }
        central.extend((e.name.len() as u16).to_le_bytes());
        central.extend((if wide { 28u16 } else { 0 }).to_le_bytes());
        central.extend([0u8; 10]);
        central.extend((if wide { u32::MAX } else { at as u32 }).to_le_bytes());
        central.extend(&e.name);
        if wide {
            central.extend([1u8, 0, 24, 0]);
            for v in [e.size, e.size, at] {
                central.extend(v.to_le_bytes());
            }
        }
        at += e.local() + e.size + e.tail();
    }
    debug_assert_eq!((at, central.len() as u64), (end, dir));
    w.write_all(&central)?;
    let n = list.len() as u64;
    if huge {
        let mut t = Vec::new();
        t.extend(0x0606_4b50u32.to_le_bytes());
        t.extend(44u64.to_le_bytes());
        t.extend([45u8, 0, 45, 0]);
        t.extend([0u8; 8]);
        for v in [n, n, dir, end] {
            t.extend(v.to_le_bytes());
        }
        t.extend(0x0706_4b50u32.to_le_bytes());
        t.extend(0u32.to_le_bytes());
        t.extend((end + dir).to_le_bytes());
        t.extend(1u32.to_le_bytes());
        w.write_all(&t)?;
    }
    let (n, d, o) = if huge { (u16::MAX, u32::MAX, u32::MAX) } else { (n as u16, dir as u32, end as u32) };
    w.write_all(&0x0605_4b50u32.to_le_bytes())?;
    w.write_all(&[0u8; 4])?;
    w.write_all(&n.to_le_bytes())?;
    w.write_all(&n.to_le_bytes())?;
    w.write_all(&d.to_le_bytes())?;
    w.write_all(&o.to_le_bytes())?;
    w.write_all(&[0u8; 2])?;
    w.flush()
}

/* From the phone */

/// Comes before each piece: 4 bytes with its own length, then this.
#[derive(Deserialize)]
struct Piece {
    /// Unique to the file within this visit of the page.
    id: String,
    path: String,
    size: u64,
    time: f64,
    at: u64,
    len: u64,
}
/// A place inside the folder, whatever the phone calls it.
fn inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    let mut n = 0;
    for part in rel.split(['/', '\\']).filter(|x| !x.is_empty() && *x != ".") {
        if part == ".." {
            return None;
        }
        let mut t: String = part.chars().map(|c| if "<>:\"|?*".contains(c) || c.is_control() { '_' } else { c }).take(200).collect();
        t.truncate(t.trim_end_matches([' ', '.']).len());
        let stem = t.split('.').next().unwrap_or("").trim().to_uppercase();
        let taken = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
        if t.is_empty() || taken {
            t.insert(0, '_');
        }
        p.push(t);
        n += 1;
    }
    (1..=40).contains(&n).then_some(p)
}
fn set_time(f: &File, time: f64) {
    if time > 0.0 {
        let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs_f64(time.min(4e9)));
    }
}
fn free(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.into();
    }
    crate::tools::free(p.parent().unwrap_or(Path::new("")), &p.file_stem().unwrap_or_default().to_string_lossy(), &p.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy())))
}
impl Share {
    /// Remembers the outermost new item, which is what Undo takes back.
    fn note(&self, p: &Path) {
        let mut m = self.made.lock().unwrap();
        if !m.iter().any(|x| p.starts_with(x)) {
            m.insert(p.into());
        }
        drop(m);
        self.got_files.fetch_add(1, SeqCst);
    }
    /// Makes the folders for a file and notes the first that wasn't there.
    fn folders(&self, p: &Path) -> std::io::Result<()> {
        let d = p.parent().unwrap_or(&self.dir);
        if d.is_dir() {
            return Ok(());
        }
        let _one = self.names.lock().unwrap();
        // Noted before it exists: another thread may put a file in at once.
        if let Some(first) = d.ancestors().take_while(|a| !a.exists()).last() {
            let mut m = self.made.lock().unwrap();
            // A folder inside one that is new as well goes with it.
            if !m.iter().any(|x| first.starts_with(x)) {
                m.insert(first.into());
            }
        }
        std::fs::create_dir_all(d)
    }
}
fn take_in(s: &Share, r: &mut std::io::Take<impl Read>) -> Res<()> {
    // Most of the time of a small file goes into opening and closing it, and
    // waiting for the virus scanner, so several are written side by side.
    let (tx, rx) = std::sync::mpsc::sync_channel::<(Piece, PathBuf, Vec<u8>)>(64);
    let rx = Mutex::new(rx);
    let failed = Mutex::new(None::<String>);
    let e = std::thread::scope(|c| {
        let mut hands = 0;
        let mut start = || {
            if hands < 8 {
                hands += 1;
                c.spawn(|| {
                    let mut b = vec![0u8; 64 << 10];
                    loop {
                        let Ok((p, want, data)) = rx.lock().unwrap().recv() else { break };
                        if let Err(e) = whole(s, &mut &data[..], &p, &want, &mut b) {
                            *failed.lock().unwrap() = Some(e);
                        }
                    }
                });
            }
        };
        let e = take_each(s, r, |p, want, data| {
            start();
            let _ = tx.send((p, want, data));
            failed.lock().unwrap().clone().map_or(Ok(()), Err)
        });
        drop(tx);
        e
    });
    e.and(failed.into_inner().unwrap().map_or(Ok(()), Err))
}
fn take_each(s: &Share, r: &mut std::io::Take<impl Read>, mut small: impl FnMut(Piece, PathBuf, Vec<u8>) -> Res<()>) -> Res<()> {
    let bad = |_| "The connection broke off".to_string();
    let mut b = vec![0u8; BUF];
    while r.limit() > 0 {
        let mut n = [0u8; 4];
        r.read_exact(&mut n).map_err(bad)?;
        let n = u32::from_le_bytes(n) as usize;
        if n > 16_384 {
            return Err("The phone sent something Glide doesn't understand".into());
        }
        let mut h = vec![0u8; n];
        r.read_exact(&mut h).map_err(bad)?;
        let p: Piece = serde_json::from_slice(&h).map_err(|e| e.to_string())?;
        if p.len > r.limit() || p.at.checked_add(p.len).is_none_or(|e| e > p.size) {
            return Err("The phone sent something Glide doesn't understand".into());
        }
        let want = inside(&s.dir, &p.path).ok_or("The phone sent a name that can't be used")?;
        if p.at == 0 && p.len == p.size && p.len <= 2 << 20 {
            let mut d = vec![0u8; p.len as usize];
            r.read_exact(&mut d).map_err(bad)?;
            small(p, want, d)?;
        } else if p.at == 0 && p.len == p.size {
            whole(s, r, &p, &want, &mut b)?;
        } else {
            piece(s, r, &p, &want, &mut b)?;
        }
    }
    Ok(())
}
/// Reads `len` bytes and hands them on. What fails is not counted, as it comes again.
fn pour(s: &Share, r: &mut impl Read, len: u64, b: &mut [u8], put: impl FnMut(&[u8], u64) -> std::io::Result<()>) -> Res<()> {
    let mut at = 0;
    let e = pour_on(s, r, len, b, &mut at, put);
    if e.is_err() {
        s.got.fetch_sub(at, SeqCst);
    }
    e
}
fn pour_on(s: &Share, r: &mut impl Read, len: u64, b: &mut [u8], done: &mut u64, mut put: impl FnMut(&[u8], u64) -> std::io::Result<()>) -> Res<()> {
    while *done < len {
        let at = *done;
        if s.stop.load(SeqCst) {
            return Err("Sharing was stopped".into());
        }
        let room = b.len().min((len - at) as usize);
        let n = r.read(&mut b[..room]).map_err(|_| "The connection broke off".to_string())?;
        if n == 0 {
            return Err("The connection broke off".into());
        }
        put(&b[..n], at).map_err(err)?;
        *done += n as u64;
        s.got.fetch_add(n as u64, SeqCst);
    }
    Ok(())
}
fn whole(s: &Share, r: &mut impl Read, p: &Piece, want: &Path, b: &mut [u8]) -> Res<()> {
    if s.done.lock().unwrap().contains(&p.id) {
        // It was the answer that got lost, not the file.
        return pour(s, r, p.len, b, |_, _| Ok(())).map(|_| {
            s.got.fetch_sub(p.len, SeqCst);
        });
    }
    s.folders(want).map_err(err)?;
    let (mut f, at) = loop {
        let at = free(want);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&at) {
            Ok(f) => break (f, at),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err(e)),
        }
    };
    if let Err(e) = pour(s, r, p.len, b, |d, _| f.write_all(d)) {
        drop(f);
        // Only the half file made above.
        let _ = std::fs::remove_file(&at);
        return Err(e);
    }
    set_time(&f, p.time);
    *s.last.lock().unwrap() = at.file_name().unwrap_or_default().to_string_lossy().into_owned();
    s.done.lock().unwrap().insert(p.id.clone());
    s.note(&at);
    Ok(())
}
fn piece(s: &Share, r: &mut impl Read, p: &Piece, want: &Path, b: &mut [u8]) -> Res<()> {
    if s.done.lock().unwrap().contains(&p.id) {
        return pour(s, r, p.len, b, |_, _| Ok(())).map(|_| {
            s.got.fetch_sub(p.len, SeqCst);
        });
    }
    let f = {
        let mut c = s.coming.lock().unwrap();
        if !c.contains_key(&p.id) {
            s.folders(want).map_err(err)?;
            let tmp = want.with_file_name(format!(".glide-part-{}", blake3::hash(format!("{}{}", s.token, p.id).as_bytes()).to_hex().get(..16).unwrap_or("x")));
            let file = File::create(&tmp).map_err(err)?;
            // Takes the room at once, so a full drive is known now and not at the end.
            file.set_len(p.size).map_err(err)?;
            c.insert(p.id.clone(), Coming { file, tmp, want: want.into(), size: p.size, time: p.time, have: HashMap::new() });
        }
        *s.last.lock().unwrap() = want.file_name().unwrap_or_default().to_string_lossy().into_owned();
        c[&p.id].file.try_clone().map_err(err)?
    };
    pour(s, r, p.len, b, |d, at| {
        let (mut d, mut at) = (d, p.at + at);
        while !d.is_empty() {
            let n = f.seek_write(d, at)?;
            (d, at) = (&d[n..], at + n as u64);
        }
        Ok(())
    })?;
    let mut c = s.coming.lock().unwrap();
    let Some(me) = c.get_mut(&p.id) else { return Ok(()) };
    me.have.insert(p.at, p.len);
    if me.have.values().sum::<u64>() < me.size {
        return Ok(());
    }
    let me = c.remove(&p.id).unwrap();
    drop(c);
    drop(f);
    set_time(&me.file, me.time);
    drop(me.file);
    let _one = s.names.lock().unwrap();
    let at = free(&me.want);
    std::fs::rename(&me.tmp, &at).map_err(err)?;
    s.done.lock().unwrap().insert(p.id.clone());
    s.note(&at);
    Ok(())
}

/* What the window asks for */

#[derive(Serialize)]
pub struct Opened {
    urls: Vec<(String, String)>,
    /// Rows of the QR code for each address, 1 for dark.
    codes: Vec<Vec<String>>,
    folder: String,
    items: usize,
}
fn opened(s: &Share) -> Res<Opened> {
    let list = addresses();
    if list.is_empty() {
        return Err("This PC isn't connected to any network. Join the Wi-Fi the phone is in, or the phone's hotspot".into());
    }
    let urls: Vec<(String, String)> = list.into_iter().map(|(n, ip)| (n, format!("http://{ip}:{}/{}/", s.port, s.token))).collect();
    let codes = urls.iter().map(|(_, u)| {
        let q = qrcode::QrCode::with_error_correction_level(u.as_bytes(), qrcode::EcLevel::M).map_err(|e| e.to_string())?;
        let w = q.width();
        Ok(q.to_colors().chunks(w).map(|r| r.iter().map(|c| if *c == qrcode::Color::Dark { '1' } else { '0' }).collect()).collect())
    }).collect::<Res<Vec<Vec<String>>>>()?;
    Ok(Opened { urls, codes, folder: s.dir.to_string_lossy().into_owned(), items: s.tops.len() })
}

fn begin(paths: Vec<PathBuf>, dir: PathBuf) -> Res<Arc<Share>> {
    // Tests stay on this PC, so Windows has no reason to ask about the firewall.
    let on = if cfg!(test) || std::env::var_os("GLIDE_LOOPBACK").is_some() { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    let l = TcpListener::bind((on, if cfg!(test) { 0 } else { 41_827 })).or_else(|_| TcpListener::bind((on, 0))).map_err(err)?;
    let mut key = [0u8; 12];
    // Long enough that nobody else in the network can guess the address.
    unsafe { windows::Win32::Security::Cryptography::BCryptGenRandom(None, &mut key, windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(|e| e.message())?;
    let token = key.iter().map(|b| b"abcdefghjkmnpqrstuvwxyz23456789ABC"[*b as usize % 34] as char).collect();
    let s = Arc::new(Share {
        token,
        port: l.local_addr().map_err(err)?.port(),
        name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "this PC".into()),
        dir,
        tops: paths.iter().map(|p| (p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(), p.is_dir())).collect(),
        files: Mutex::default(),
        ready: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        coming: Mutex::default(),
        done: Mutex::default(),
        made: Mutex::default(),
        names: Mutex::default(),
        devices: Mutex::default(),
        got: AtomicU64::new(0),
        got_files: AtomicU32::new(0),
        sent: AtomicU64::new(0),
        sent_files: AtomicU32::new(0),
        open: AtomicU32::new(0),
        last: Mutex::default(),
        trouble: Mutex::default(),
    });
    let t = s.clone();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        for (top, p) in paths.iter().enumerate() {
            let root = p.parent().unwrap_or(Path::new("")).to_path_buf();
            let mut wait = vec![p.clone()];
            while let Some(x) = wait.pop() {
                let Ok(m) = std::fs::symlink_metadata(&x) else { continue };
                // Links could lead anywhere, also back up, so they stay out.
                if m.is_symlink() {
                    continue;
                }
                if m.is_dir() {
                    let mut l: Vec<PathBuf> = std::fs::read_dir(&x).into_iter().flatten().flatten().map(|e| e.path()).collect();
                    l.sort_by(|a, b| b.cmp(a));
                    wait.extend(l);
                } else {
                    let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
                    all.push(Out { top, rel: x.strip_prefix(&root).unwrap_or(&x).to_string_lossy().replace('\\', "/"), size: m.len(), time, path: x });
                }
            }
        }
        *t.files.lock().unwrap() = all;
        t.ready.store(true, SeqCst);
    });
    let t = s.clone();
    std::thread::spawn(move || serve(t, l));
    Ok(s)
}

/// Opens the PC for the phone: `paths` can be fetched, and what it sends lands in `dir`.
#[tauri::command(async)]
pub fn share_start(app: AppHandle, paths: Vec<PathBuf>, dir: PathBuf) -> Res<Opened> {
    share_stop(app);
    if !dir.is_dir() {
        return Err("Open a folder first, for the files that come from the phone".into());
    }
    let s = begin(paths, dir)?;
    let o = opened(&s)?;
    *NOW.lock().unwrap() = Some(s);
    Ok(o)
}
#[tauri::command(async)]
pub fn share_open() -> Option<Opened> {
    let s = NOW.lock().unwrap().clone()?;
    opened(&s).ok()
}
#[derive(Serialize)]
pub struct Doing {
    devices: Vec<String>,
    got: u64,
    got_files: u32,
    sent: u64,
    sent_files: u32,
    last: String,
    trouble: String,
}
#[tauri::command(async)]
pub fn share_state() -> Option<Doing> {
    let s = NOW.lock().unwrap().clone()?;
    let devices = s.devices.lock().unwrap().values().cloned().collect();
    let (last, trouble) = (s.last.lock().unwrap().clone(), s.trouble.lock().unwrap().clone());
    Some(Doing { devices, got: s.got.load(SeqCst), got_files: s.got_files.load(SeqCst), sent: s.sent.load(SeqCst), sent_files: s.sent_files.load(SeqCst), last, trouble })
}
#[tauri::command(async)]
pub fn share_stop(app: AppHandle) {
    if let Some(made) = end() {
        if !made.is_empty() {
            remember(&app, Undo::Create(made));
        }
    }
}
fn end() -> Option<Vec<PathBuf>> {
    let s = NOW.lock().unwrap().take()?;
    Some(finish(&s))
}
/// Waits for the connections to let go, then removes what only half arrived.
fn finish(s: &Share) -> Vec<PathBuf> {
    s.stop.store(true, SeqCst);
    let t = Instant::now();
    while s.open.load(SeqCst) > 0 && t.elapsed() < Duration::from_millis(400) {
        std::thread::sleep(Duration::from_millis(10));
    }
    for (_, c) in s.coming.lock().unwrap().drain() {
        drop(c.file);
        let _ = std::fs::remove_file(c.tmp);
    }
    std::mem::take(&mut *s.made.lock().unwrap()).into_iter().filter(|p| p.exists()).collect()
}
/// Before Glide ends.
pub fn quit() {
    end();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn home(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("glide-share-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("in")).unwrap();
        d
    }
    fn ask(s: &Share, head: &str, body: &[u8]) -> (String, Vec<u8>) {
        let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
        c.write_all(format!("{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", head.replace("TOKEN", &s.token), body.len()).as_bytes()).unwrap();
        let _ = c.write_all(body);
        let mut h = Vec::new();
        let mut one = [0];
        while !h.ends_with(b"\r\n\r\n") {
            if c.read(&mut one).unwrap_or(0) == 0 {
                break;
            }
            h.push(one[0]);
        }
        let h = String::from_utf8(h).unwrap();
        let n: usize = h.lines().find_map(|l| l.strip_prefix("Content-Length: ")).map_or(0, |n| n.parse().unwrap());
        let mut b = vec![0; n];
        if !head.starts_with("HEAD") {
            c.read_exact(&mut b).unwrap();
        }
        (h, b)
    }
    fn piece(id: &str, path: &str, all: &[u8], at: usize, len: usize) -> Vec<u8> {
        let h = serde_json::json!({ "id": id, "path": path, "size": all.len(), "time": 1_700_000_000.0, "at": at, "len": len }).to_string();
        [&(h.len() as u32).to_le_bytes()[..], h.as_bytes(), &all[at..at + len]].concat()
    }
    #[test]
    fn names_stay_inside() {
        let d = Path::new(r"C:\x");
        assert_eq!(inside(d, "a/b.txt"), Some(r"C:\x\a\b.txt".into()));
        assert_eq!(inside(d, "/C:\\Windows/a?.txt"), Some(r"C:\x\C_\Windows\a_.txt".into()));
        assert_eq!(inside(d, "con.txt"), Some(r"C:\x\_con.txt".into()));
        assert_eq!(inside(d, "a. . "), Some(r"C:\x\a".into()));
        for bad in ["../a", "a/../../b", "", "/", "a\\..\\b"] {
            assert_eq!(inside(d, bad), None, "{bad}");
        }
    }
    #[test]
    fn both_ways() {
        let d = home("both");
        std::fs::create_dir_all(d.join("out/sub")).unwrap();
        std::fs::write(d.join("out/sub/ü.txt"), "umlaut").unwrap();
        std::fs::write(d.join("out/b.bin"), vec![7u8; 3_000_000]).unwrap();
        std::fs::write(d.join("one.txt"), "0123456789").unwrap();
        let s = begin(vec![d.join("out"), d.join("one.txt")], d.join("in")).unwrap();
        while !s.ready.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Nothing without the secret part of the address.
        assert!(ask(&s, "GET /wrong/list HTTP/1.1", b"").0.contains("404"));
        assert!(ask(&s, "GET /list HTTP/1.1", b"").0.contains("404"));
        let l: serde_json::Value = serde_json::from_slice(&ask(&s, "GET /TOKEN/list HTTP/1.1", b"").1).unwrap();
        assert_eq!((&l["items"][0]["count"], &l["items"][1]["size"]), (&2.into(), &10.into()));
        let at = l["items"][1]["at"].as_u64().unwrap();
        let (h, b) = ask(&s, &format!("GET /TOKEN/file/{at}/one.txt HTTP/1.1\r\nRange: bytes=2-4"), b"");
        assert!(h.contains("206") && h.contains("bytes 2-4/10"));
        assert_eq!(b, b"234");
        // The archive is one any program opens.
        let (_, z) = ask(&s, "GET /TOKEN/zip HTTP/1.1", b"");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(z)).unwrap();
        let mut t = String::new();
        z.by_name("out/sub/ü.txt").unwrap().read_to_string(&mut t).unwrap();
        assert_eq!((t.as_str(), z.len()), ("umlaut", 3));
        // Many small files in one request, sent twice as if the answer got lost.
        let pack = [piece("1", "Trip/a.txt", b"aaa", 0, 3), piece("2", "Trip/x/b.txt", b"", 0, 0), piece("3", "one.txt", b"new", 0, 3)].concat();
        for _ in 0..2 {
            assert!(ask(&s, "POST /TOKEN/up HTTP/1.1", &pack).0.contains("200"));
        }
        // A large one in pieces, out of order, one of them twice.
        let big: Vec<u8> = (0..5_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        for (a, n) in [(3_000_000, 2_000_000), (0, 1_500_000), (0, 1_500_000), (1_500_000, 1_500_000)] {
            assert!(ask(&s, "POST /TOKEN/up HTTP/1.1", &piece("4", "Trip/big.bin", &big, a, n)).0.contains("200"));
        }
        assert_eq!(std::fs::read(d.join("in/Trip/big.bin")).unwrap(), big);
        assert_eq!(std::fs::read(d.join("in/Trip/a.txt")).unwrap(), b"aaa");
        assert_eq!(std::fs::read_dir(d.join("in/Trip")).unwrap().count(), 3);
        assert_eq!(d.join("in/Trip/a.txt").metadata().unwrap().modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000);
        assert!(!ask(&s, "POST /TOKEN/up HTTP/1.1", &piece("5", "../evil.txt", b"x", 0, 1)).0.contains("200"));
        assert!(!d.join("evil.txt").exists());
        // Half a file is gone when sharing ends.
        ask(&s, "POST /TOKEN/up HTTP/1.1", &piece("6", "half.bin", &big, 0, 1000));
        let made = finish(&s);
        assert_eq!(made, [d.join("in/Trip"), d.join("in/one.txt")]);
        assert_eq!(std::fs::read_dir(d.join("in")).unwrap().count(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn four_thousand_files_quickly() {
        let d = home("many");
        let s = begin(vec![], d.join("in")).unwrap();
        let t = Instant::now();
        std::thread::scope(|c| {
            for k in 0..4 {
                let s = &s;
                c.spawn(move || {
                    for r in 0..5 {
                        let p: Vec<u8> = (0..200).flat_map(|n| piece(&format!("{k}-{r}-{n}"), &format!("All/{k}/{r}-{n}.txt"), &[b'x'; 4000], 0, 4000)).collect();
                        assert!(ask(s, "POST /TOKEN/up HTTP/1.1", &p).0.contains("200"));
                    }
                });
            }
        });
        println!("4000 files in {:?}", t.elapsed());
        assert_eq!(s.got_files.load(SeqCst), 4000);
        finish(&s);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
