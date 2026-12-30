//! In-memory index of every file name on the local drives.
//!
//! Built by a parallel folder walk, so it needs no administrator rights, and
//! kept current with change notifications from each volume. Every drive has a part of
//! its own, so one can be read again, or let go, without touching the others. The last
//! full reading is kept on disk: search works at once after a start, while the drive
//! is read again behind it.
use crate::watch::Eye;
use crate::win::*;
use memchr::memmem::Finder;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

const NONE: u32 = u32::MAX;
pub const DIR: u8 = 1;
pub const HIDDEN: u8 = 2;
pub const LINK: u8 = 4;
const DEAD: u8 = 8;
/// Inside a folder people rarely search on purpose; ranked lower.
const NOISE: u8 = 16;
/// The name has capitals, so its lower-case form is kept too, right behind it.
const CASED: u8 = 32;

struct Node {
    /// Of a folder: everything inside, at any depth.
    size: u64,
    mtime: i64,
    name: u32,
    parent: u32,
    child: u32,
    next: u32,
    /// Files inside a folder, at any depth.
    files: u32,
    len: u16,
    flags: u8,
}

#[derive(Default)]
struct Data {
    nodes: Vec<Node>,
    names: Vec<u8>,
    /// Entries that are gone but still take room.
    dead: usize,
    /// The whole drive is in. From here on it grows a little at a time.
    full: bool,
}
/// Room for `more`. A list doubles when it runs out, which for a whole drive means
/// hundreds of megabytes for a single new file.
fn room<T>(v: &mut Vec<T>, more: usize) {
    if v.capacity() - v.len() < more {
        v.reserve_exact(more.max(v.len() / 32).max(4096));
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub path: String,
    pub size: u64,
    /// Windows file time.
    pub mtime: i64,
    pub flags: u8,
}

/// Lower-cases without changing the byte length, so offsets stay shared.
fn lower(s: &str, out: &mut Vec<u8>) {
    if s.is_ascii() {
        out.extend(s.bytes().map(|b| b.to_ascii_lowercase()));
        return;
    }
    let mut b = [0; 4];
    for c in s.chars() {
        let mut l = c.to_lowercase();
        let c = match (l.next(), l.next()) {
            (Some(x), None) if x.len_utf8() == c.len_utf8() => x,
            _ => c,
        };
        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
    }
}

const QUIET: [&[u8]; 12] = [
    b"windows", b"appdata", b"programdata", b"node_modules", b".git", b".cargo", b".rustup", b"target", b"__pycache__", b"program files",
    b"program files (x86)", b"msys64",
];

impl Data {
    /// Stores a name: where it is, and whether its lower-case form follows it.
    fn put(&mut self, name: &str) -> (u32, u8) {
        if self.full {
            room(&mut self.names, name.len() * 2);
        }
        let off = self.names.len();
        self.names.extend_from_slice(name.as_bytes());
        if name.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
            return (off as u32, 0);
        }
        let mid = self.names.len();
        lower(name, &mut self.names);
        if self.names[off..mid] == self.names[mid..] {
            self.names.truncate(mid);
            return (off as u32, 0);
        }
        (off as u32, CASED)
    }
    fn add(&mut self, parent: u32, name: &str, size: u64, mtime: i64, mut flags: u8) -> u32 {
        let id = self.nodes.len() as u32;
        let (off, cased) = self.put(name);
        flags |= cased;
        let mut next = NONE;
        if parent != NONE {
            let p = &mut self.nodes[parent as usize];
            next = std::mem::replace(&mut p.child, id);
            flags |= p.flags & NOISE;
            if flags & DIR != 0 && QUIET.contains(&&self.names[self.names.len() - name.len()..]) {
                flags |= NOISE;
            }
        }
        if self.full {
            room(&mut self.nodes, 1);
        }
        self.nodes.push(Node { size, mtime, name: off, parent, child: NONE, next, files: 0, len: name.len() as u16, flags });
        id
    }
    /// Passes a change in size on to every folder above.
    fn climb(&mut self, mut id: u32, bytes: i64, files: i64) {
        while id != NONE && (bytes != 0 || files != 0) {
            let n = &mut self.nodes[id as usize];
            n.size = n.size.saturating_add_signed(bytes);
            n.files = (n.files as i64 + files).clamp(0, u32::MAX as i64) as u32;
            id = n.parent;
        }
    }
    /// What an entry adds to the folder it is in.
    fn weight(&self, id: u32) -> (i64, i64) {
        let n = &self.nodes[id as usize];
        if n.flags & DIR != 0 { (n.size as i64, n.files as i64) } else { (n.size as i64, 1) }
    }
    fn low(&self, n: &Node) -> &[u8] {
        let at = n.name as usize + if n.flags & CASED != 0 { n.len as usize } else { 0 };
        &self.names[at..at + n.len as usize]
    }
    fn name(&self, n: &Node) -> &str {
        // Only whole strings are ever stored.
        std::str::from_utf8(&self.names[n.name as usize..n.name as usize + n.len as usize]).unwrap_or("")
    }
    fn children(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        let mut c = self.nodes[id as usize].child;
        std::iter::from_fn(move || {
            while c != NONE {
                let id = c;
                c = self.nodes[id as usize].next;
                if self.nodes[id as usize].flags & DEAD == 0 {
                    return Some(id);
                }
            }
            None
        })
    }
    fn child(&self, dir: u32, name: &[u8]) -> Option<u32> {
        self.children(dir).find(|&c| self.low(&self.nodes[c as usize]) == name)
    }
    fn find(&self, path: &str) -> Option<u32> {
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        letter(path)?;
        if self.nodes.is_empty() {
            return None;
        }
        let mut id = 0;
        let mut l = Vec::new();
        for p in path.split(['\\', '/']).filter(|p| !p.is_empty()).skip(1) {
            l.clear();
            lower(p, &mut l);
            id = self.child(id, &l)?;
        }
        Some(id)
    }
    fn path(&self, mut id: u32) -> String {
        let mut parts = Vec::new();
        while id != NONE {
            let n = &self.nodes[id as usize];
            parts.push(self.name(n));
            id = n.parent;
        }
        parts.reverse();
        if parts.len() == 1 {
            return format!("{}\\", parts[0]);
        }
        parts.join("\\")
    }
    fn hit(&self, i: u32) -> Hit {
        let n = &self.nodes[i as usize];
        Hit { path: self.path(i), size: if n.flags & DIR != 0 { 0 } else { n.size }, mtime: n.mtime, flags: n.flags & (DIR | HIDDEN | LINK) }
    }
    fn under(&self, mut id: u32, root: u32) -> bool {
        while id != NONE {
            if id == root {
                return true;
            }
            id = self.nodes[id as usize].parent;
        }
        false
    }
    /// Takes an entry away with everything in it. `sweep` has to follow for its folder.
    fn kill(&mut self, id: u32) {
        let (bytes, files) = self.weight(id);
        self.climb(self.nodes[id as usize].parent, -bytes, -files);
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            stack.extend(self.children(i));
            self.nodes[i as usize].flags |= DEAD;
            self.dead += 1;
        }
    }
    /// Takes dead entries out of a folder's list, all in one go.
    fn sweep(&mut self, dir: u32) {
        let live: Vec<u32> = self.children(dir).collect();
        let mut next = NONE;
        for &c in live.iter().rev() {
            self.nodes[c as usize].next = next;
            next = c;
        }
        self.nodes[dir as usize].child = next;
    }
    /// Gives back the room of dead entries once they are many.
    fn compact(&mut self) {
        if self.dead < 50_000 || self.dead < self.nodes.len() / 5 {
            return;
        }
        let live = self.nodes.len() - self.dead;
        let mut to = vec![NONE; self.nodes.len()];
        let mut d = Data { nodes: Vec::with_capacity(live), names: Vec::with_capacity(self.names.len()), ..Default::default() };
        // An entry always comes after its folder, so the new number of that is known.
        for (i, n) in self.nodes.iter().enumerate().filter(|(_, n)| n.flags & DEAD == 0) {
            let parent = if n.parent == NONE { NONE } else { to[n.parent as usize] };
            to[i] = d.nodes.len() as u32;
            let at = n.name as usize..n.name as usize + n.len as usize * if n.flags & CASED != 0 { 2 } else { 1 };
            let name = d.names.len() as u32;
            d.names.extend_from_slice(&self.names[at]);
            let mut next = NONE;
            if parent != NONE {
                next = std::mem::replace(&mut d.nodes[parent as usize].child, to[i]);
            }
            d.nodes.push(Node { name, parent, child: NONE, next, ..*n });
        }
        d.fit();
        *self = d;
    }
    fn fit(&mut self) {
        self.full = true;
        self.nodes.shrink_to(self.nodes.len() + self.nodes.len() / 32);
        self.names.shrink_to(self.names.len() + self.names.len() / 32);
    }

    /// The form kept on disk. Only right after a reading, when nothing is dead.
    fn write(&self, serial: u32, to: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let part = to.with_extension("part");
        let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&part)?);
        w.write_all(MAGIC)?;
        w.write_all(&serial.to_le_bytes())?;
        w.write_all(&(self.nodes.len() as u32).to_le_bytes())?;
        w.write_all(&(self.nodes.iter().map(|n| n.len as usize).sum::<usize>() as u32).to_le_bytes())?;
        for n in &self.nodes {
            // The size of a folder is added up again when it is read.
            let size = if n.flags & DIR != 0 { 0 } else { n.size };
            w.write_all(&size.to_le_bytes())?;
            w.write_all(&n.mtime.to_le_bytes())?;
            w.write_all(&n.parent.to_le_bytes())?;
            w.write_all(&n.len.to_le_bytes())?;
            w.write_all(&[n.flags & !CASED])?;
        }
        for n in &self.nodes {
            w.write_all(self.name(n).as_bytes())?;
        }
        drop(w.into_inner().map_err(|e| e.into_error())?);
        std::fs::rename(part, to)
    }
    /// `None` for anything damaged, or of another drive.
    fn read(serial: u32, from: &Path) -> Option<Data> {
        let b = std::fs::read(from).ok()?;
        let int = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        if b.get(..8)? != MAGIC || int(8)? != serial {
            return None;
        }
        let (count, chars) = (int(12)? as usize, int(16)? as usize);
        const ONE: usize = 23;
        if count == 0 || b.len() != 20 + count * ONE + chars {
            return None;
        }
        let mut d = Data { nodes: Vec::with_capacity(count), names: Vec::with_capacity(chars + chars / 5), ..Default::default() };
        let all = std::str::from_utf8(&b[20 + count * ONE..]).ok()?;
        let mut off = 0usize;
        for (i, r) in b[20..20 + count * ONE].chunks_exact(ONE).enumerate() {
            let parent = u32::from_le_bytes(r[16..20].try_into().unwrap());
            let len = u16::from_le_bytes([r[20], r[21]]);
            if (i == 0) != (parent == NONE) || (i > 0 && parent as usize >= i) {
                return None;
            }
            let (name, cased) = d.put(all.get(off..off + len as usize)?);
            let next = if i > 0 { std::mem::replace(&mut d.nodes[parent as usize].child, i as u32) } else { NONE };
            d.nodes.push(Node { size: u64::from_le_bytes(r[..8].try_into().unwrap()), mtime: i64::from_le_bytes(r[8..16].try_into().unwrap()), name, parent, child: NONE, next, files: 0, len, flags: r[22] & !CASED | cased });
            off += len as usize;
        }
        if off != chars {
            return None;
        }
        for i in (1..count).rev() {
            let (bytes, files) = d.weight(i as u32);
            let up = d.nodes[i].parent as usize;
            let p = &mut d.nodes[up];
            p.size = p.size.saturating_add_signed(bytes);
            p.files = p.files.saturating_add(files as u32);
        }
        d.fit();
        Some(d)
    }
}
const MAGIC: &[u8; 8] = b"GLIDEIX1";

/// The drive of a path. Network addresses have none.
fn letter(path: &str) -> Option<u8> {
    match path.strip_prefix(r"\\?\").unwrap_or(path).as_bytes() {
        [d, b':', ..] if d.is_ascii_alphabetic() => Some(d.to_ascii_uppercase()),
        _ => None,
    }
}
/// Tells one drive from another that got the same letter.
fn serial_of(drive: u8) -> Option<u32> {
    let root: Vec<u16> = format!("{}:\\\0", drive as char).encode_utf16().collect();
    let mut n = 0;
    (unsafe { GetVolumeInformationW(root.as_ptr(), null_mut(), 0, &mut n, null_mut(), null_mut(), null_mut(), 0) } != 0).then_some(n)
}

fn flags_of(attrs: u32, tag: u32) -> u8 {
    let mut f = 0;
    if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
        f |= DIR;
    }
    if attrs & FILE_ATTRIBUTE_HIDDEN != 0 {
        f |= HIDDEN;
    }
    if tag == TAG_SYMLINK || tag == TAG_JUNCTION {
        f |= LINK;
    }
    f
}

/// One drive.
struct Vol {
    letter: u8,
    serial: u32,
    data: RwLock<Data>,
    /// Being read for the first time, so results are still coming in.
    first: AtomicBool,
    /// No longer wanted: its threads end, and with the last one its memory goes.
    off: AtomicBool,
    eye: Mutex<Option<Eye>>,
}

#[derive(Default)]
pub struct Index {
    vols: RwLock<Vec<Arc<Vol>>>,
    /// Drives about to be unplugged. Nothing of them is opened.
    away: Mutex<HashSet<u8>>,
    /// One at a time, or a drive could be added twice.
    syncing: Mutex<()>,
    folder: OnceLock<PathBuf>,
}

#[derive(Clone)]
enum Change {
    Gone(String),
    Came(String),
    Edited(String),
    Lost,
}

impl Index {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }
    /// Where the last reading of each drive is kept.
    pub fn keep_in(&self, dir: PathBuf) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = self.folder.set(dir);
    }

    /// Starts indexing drives that appeared and drops those that left, or that are
    /// another drive under the same letter.
    pub fn sync_drives(self: &Arc<Self>) {
        let _one = self.syncing.lock().unwrap();
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u8 {
            let d = b'A' + i;
            let root = PathBuf::from(format!("{}:\\", d as char));
            let away = self.away.lock().unwrap().contains(&d);
            let there = mask & (1 << i) != 0 && !away && media(&root) != Media::Network;
            let serial = there.then(|| serial_of(d)).flatten();
            let have = self.vol(d);
            if let Some(v) = &have {
                let blind = v.eye.lock().unwrap().as_ref().is_some_and(|e| e.gone());
                if serial == Some(v.serial) && !blind {
                    continue;
                }
                self.drop_vol(v);
            }
            if let Some(serial) = serial {
                let v = Arc::new(Vol { letter: d, serial, data: Default::default(), first: AtomicBool::new(true), off: AtomicBool::new(false), eye: Mutex::new(None) });
                self.vols.write().unwrap().push(v.clone());
                let folder = self.folder.get().cloned();
                std::thread::spawn(move || v.serve(folder));
            }
        }
    }
    /// Lets go of a drive, so that it can be ejected. `sync_drives` leaves it alone until `back`.
    pub fn release(&self, drive: char) {
        let d = drive.to_ascii_uppercase() as u8;
        self.away.lock().unwrap().insert(d);
        if let Some(v) = self.vol(d) {
            self.drop_vol(&v);
        }
    }
    /// The drive is still wanted, or another one may use the letter.
    pub fn back(&self, drive: char) {
        self.away.lock().unwrap().remove(&(drive.to_ascii_uppercase() as u8));
    }
    fn drop_vol(&self, v: &Arc<Vol>) {
        v.off.store(true, SeqCst);
        self.vols.write().unwrap().retain(|x| !Arc::ptr_eq(x, v));
        // Dropping it waits until the drive is really closed.
        let eye = v.eye.lock().unwrap().take();
        drop(eye);
    }
    fn vol(&self, d: u8) -> Option<Arc<Vol>> {
        self.vols.read().unwrap().iter().find(|v| v.letter == d).cloned()
    }
    /// The drives a question is about.
    fn of(&self, scope: Option<&str>) -> Vec<Arc<Vol>> {
        match scope {
            Some(s) => letter(s).and_then(|d| self.vol(d)).into_iter().collect(),
            None => self.vols.read().unwrap().clone(),
        }
    }

    pub fn scanning(&self) -> bool {
        self.vols.read().unwrap().iter().any(|v| v.first.load(SeqCst))
    }

    pub fn len(&self) -> usize {
        self.vols.read().unwrap().iter().map(|v| v.data.read().map_or(0, |d| d.nodes.len() - d.dead)).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Total size and file count below a folder, if it is indexed.
    pub fn folder_size(&self, path: &str) -> Option<(u64, u64)> {
        let v = self.vol(letter(path)?)?;
        let d = v.data.read().unwrap();
        let n = &d.nodes[d.find(path)? as usize];
        Some(if n.flags & DIR != 0 { (n.size, n.files as u64) } else { (0, 0) })
    }
    /// The same for many folders. Those in one place are looked up together.
    pub fn folder_sizes(&self, paths: &[String]) -> Vec<Option<(u64, u64)>> {
        if paths.len() < 12 {
            return paths.iter().map(|p| self.folder_size(p)).collect();
        }
        let mut tables: HashMap<String, HashMap<Vec<u8>, (u64, u64)>> = HashMap::new();
        paths
            .iter()
            .map(|p| {
                let (dir, name) = p.trim_end_matches('\\').rsplit_once('\\')?;
                let t = tables.entry(dir.to_string()).or_insert_with(|| {
                    let Some(v) = letter(dir).and_then(|l| self.vol(l)) else { return HashMap::new() };
                    let d = v.data.read().unwrap();
                    let Some(at) = d.find(dir) else { return HashMap::new() };
                    d.children(at).map(|c| &d.nodes[c as usize]).filter(|n| n.flags & DIR != 0).map(|n| (d.low(n).to_vec(), (n.size, n.files as u64))).collect()
                });
                let mut l = Vec::new();
                lower(name, &mut l);
                t.get(&l).copied()
            })
            .collect()
    }

    /// Walks everything below `scope`, or the whole drive.
    fn each(&self, d: &Data, scope: Option<&str>, mut f: impl FnMut(u32, &Node)) -> Option<()> {
        let mut stack = match scope {
            Some(s) => vec![d.find(s)?],
            None if d.nodes.is_empty() => return Some(()),
            None => vec![0],
        };
        while let Some(i) = stack.pop() {
            for c in d.children(i) {
                let n = &d.nodes[c as usize];
                f(c, n);
                if n.flags & DIR != 0 {
                    stack.push(c);
                }
            }
        }
        Some(())
    }

    fn top<K: Ord + Copy>(&self, scope: Option<&str>, limit: usize, key: impl Fn(&Node, &[u8]) -> Option<K>) -> Vec<Hit> {
        let mut all: Vec<(K, Hit)> = Vec::new();
        for v in self.of(scope) {
            let d = v.data.read().unwrap();
            let mut heap = std::collections::BinaryHeap::new();
            let _ = self.each(&d, scope, |id, n| {
                if n.flags & DIR == 0 {
                    if let Some(k) = key(n, d.low(n)) {
                        heap.push(std::cmp::Reverse((k, id)));
                        if heap.len() > limit {
                            heap.pop();
                        }
                    }
                }
            });
            all.extend(heap.into_iter().map(|r| (r.0 .0, d.hit(r.0 .1))));
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        all.truncate(limit);
        all.into_iter().map(|a| a.1).collect()
    }

    pub fn largest(&self, scope: Option<&str>, limit: usize) -> Vec<Hit> {
        self.top(scope, limit, |n, _| (n.size > 0).then_some(n.size))
    }

    /// Documents, pictures and media below `scope` changed lately, outside program folders.
    pub fn recent(&self, scope: Option<&str>, limit: usize) -> Vec<Hit> {
        let kinds = ["image", "video", "audio", "document", "archive"];
        let exts: HashSet<Vec<u8>> = kinds.iter().flat_map(|k| kind(k).unwrap().split(' ')).map(|e| e.as_bytes().to_vec()).collect();
        let now = (std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as i64 + 11_644_473_600) * 10_000_000;
        self.top(scope, limit, |n, name| {
            let e = name.iter().rposition(|&c| c == b'.').map(|i| &name[i + 1..])?;
            (n.flags & (NOISE | HIDDEN) == 0 && n.mtime <= now && exts.contains(e)).then_some(n.mtime)
        })
    }

    /// Files below `scope` that share their size with another one.
    pub fn same_size(&self, scope: &str, min: u64) -> Option<Vec<(u64, Vec<String>)>> {
        let v = self.of(Some(scope)).pop()?;
        let d = v.data.read().unwrap();
        let mut by: std::collections::HashMap<u64, Vec<u32>> = Default::default();
        self.each(&d, Some(scope), |id, n| {
            if n.flags & (DIR | LINK) == 0 && n.size >= min {
                by.entry(n.size).or_default().push(id);
            }
        })?;
        Some(by.into_iter().filter(|g| g.1.len() > 1).map(|(s, g)| (s, g.into_iter().map(|i| d.path(i)).collect())).collect())
    }

    /// Files below `scope` whose lower-case name passes `want`, newest first. Program
    /// folders and links are left out, unless `scope` is itself inside one.
    /// `None` when the place isn't indexed.
    pub fn files(&self, scope: Option<&str>, want: impl Fn(&[u8]) -> bool) -> Option<Vec<Hit>> {
        let mut all = Vec::new();
        let vols = self.of(scope);
        if scope.is_some() && vols.is_empty() {
            return None;
        }
        for v in vols {
            let d = v.data.read().unwrap();
            let quiet = scope.and_then(|s| d.find(s)).is_some_and(|i| d.nodes[i as usize].flags & NOISE != 0);
            self.each(&d, scope, |id, n| {
                if n.flags & (DIR | LINK) == 0 && (quiet || n.flags & NOISE == 0) && want(d.low(n)) {
                    all.push(d.hit(id));
                }
            })?;
        }
        all.sort_by_key(|h| std::cmp::Reverse(h.mtime));
        Some(all)
    }

    /// Topmost folders below `scope` with no file anywhere inside. Hidden, linked and
    /// program folders count as used.
    pub fn empty_dirs(&self, scope: &str) -> Option<Vec<String>> {
        let v = self.of(Some(scope)).pop()?;
        let d = v.data.read().unwrap();
        let root = d.find(scope)?;
        let quiet = d.nodes[root as usize].flags & NOISE;
        let mut used = HashSet::from([root]);
        let mut dirs = Vec::new();
        self.each(&d, Some(scope), |id, n| {
            if n.flags & DIR != 0 {
                dirs.push(id);
                if n.flags & (HIDDEN | LINK) == 0 && n.flags & NOISE == quiet {
                    return;
                }
            }
            let mut up = if n.flags & DIR != 0 { id } else { n.parent };
            while up != NONE && used.insert(up) {
                up = d.nodes[up as usize].parent;
            }
        })?;
        Some(dirs.into_iter().filter(|i| !used.contains(i) && used.contains(&d.nodes[*i as usize].parent)).map(|i| d.path(i)).collect())
    }

    /// Folders from `scope` down with at least `min` bytes in files changed since `since`.
    pub fn dir_sizes(&self, scope: &str, since: i64, min: u64) -> Option<std::collections::HashMap<String, u64>> {
        let v = self.of(Some(scope)).pop()?;
        let d = v.data.read().unwrap();
        let top = d.find(scope)?;
        let mut sum = vec![0u64; d.nodes.len()];
        let mut dirs = vec![top];
        self.each(&d, Some(scope), |id, n| {
            if n.flags & DIR != 0 {
                dirs.push(id);
            } else if n.mtime >= since {
                sum[n.parent as usize] += n.size;
            }
        })?;
        // A folder always comes after the one it is in, so from the back every sum is complete.
        for &i in dirs.iter().skip(1).rev() {
            sum[d.nodes[i as usize].parent as usize] += sum[i as usize];
        }
        Some(dirs.into_iter().filter(|&i| sum[i as usize] >= min).map(|i| (d.path(i), sum[i as usize])).collect())
    }

    /// Folders below `scope` whose lower-case name passes `want`. Not those inside node_modules.
    pub fn dirs_named(&self, scope: &str, want: impl Fn(&[u8]) -> bool) -> Option<Vec<String>> {
        let v = self.of(Some(scope)).pop()?;
        let d = v.data.read().unwrap();
        let mut stack = vec![d.find(scope)?];
        let mut out = Vec::new();
        while let Some(i) = stack.pop() {
            for c in d.children(i) {
                let n = &d.nodes[c as usize];
                if n.flags & DIR == 0 || n.flags & LINK != 0 {
                    continue;
                }
                if want(d.low(n)) {
                    out.push(d.path(c));
                }
                if d.low(n) != b"node_modules" {
                    stack.push(c);
                }
            }
        }
        Some(out)
    }

    /// What fills a folder, two levels deep, largest first.
    pub fn parts(&self, scope: &str) -> Option<Vec<Part>> {
        struct Slot {
            id: u32,
            up: usize,
            size: u64,
            files: u64,
        }
        let v = self.of(Some(scope)).pop()?;
        let d = v.data.read().unwrap();
        let mut slots = vec![Slot { id: d.find(scope)?, up: 0, size: 0, files: 0 }];
        let mut stack = vec![(slots[0].id, 0usize, 0u8)];
        while let Some((dir, slot, depth)) = stack.pop() {
            for c in d.children(dir) {
                let n = &d.nodes[c as usize];
                let mut s = slot;
                if depth < 2 {
                    s = slots.len();
                    slots.push(Slot { id: c, up: slot, size: 0, files: 0 });
                }
                if n.flags & DIR != 0 {
                    stack.push((c, s, depth + 1));
                } else {
                    slots[s].size += n.size;
                    slots[s].files += 1;
                }
            }
        }
        // Children always come after their parent.
        let mut kids: std::collections::HashMap<usize, Vec<Part>> = Default::default();
        for i in (1..slots.len()).rev() {
            let Slot { id, up, size, files } = slots[i];
            slots[up].size += size;
            slots[up].files += files;
            let n = &d.nodes[id as usize];
            let parts = top_parts(kids.remove(&i).unwrap_or_default(), 24);
            if size > 0 {
                kids.entry(up).or_default().push(Part { name: d.name(n).into(), size, files, dir: n.flags & DIR != 0, parts });
            }
        }
        Some(top_parts(kids.remove(&0).unwrap_or_default(), 60))
    }

    /// Best matches first, plus the total number of matches.
    pub fn search(&self, query: &str, scope: Option<&str>, limit: usize) -> (Vec<Hit>, usize) {
        let Some(q) = Query::parse(query) else { return (vec![], 0) };
        let mut all: Vec<(i32, Hit)> = Vec::new();
        let mut total = 0;
        for v in self.of(scope) {
            let d = v.data.read().unwrap();
            let root = match scope {
                Some(s) => match d.find(s) {
                    Some(id) => id,
                    None => continue,
                },
                None => 0,
            };
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(12);
            let chunk = d.nodes.len().div_ceil(threads).max(1);
            let d = &*d;
            let q = &q;
            let parts: Vec<(Vec<(i32, u32)>, usize)> = std::thread::scope(|s| {
                let hs: Vec<_> = (0..threads)
                    .map(|t| {
                        s.spawn(move || {
                            let mut v = Vec::new();
                            let end = ((t + 1) * chunk).min(d.nodes.len());
                            for i in (t * chunk).min(end)..end {
                                let n = &d.nodes[i];
                                if n.flags & DEAD != 0 || n.parent == NONE {
                                    continue;
                                }
                                if let Some(score) = q.score(n, d.low(n)) {
                                    if root == 0 || (i as u32 != root && d.under(i as u32, root)) {
                                        v.push((-score, i as u32));
                                    }
                                }
                            }
                            let total = v.len();
                            if v.len() > limit {
                                v.select_nth_unstable(limit);
                                v.truncate(limit);
                            }
                            (v, total)
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            total += parts.iter().map(|p| p.1).sum::<usize>();
            let mut best: Vec<_> = parts.into_iter().flat_map(|p| p.0).collect();
            best.sort_unstable();
            best.truncate(limit);
            all.extend(best.into_iter().map(|(s, i)| (s, d.hit(i))));
        }
        all.sort_by_key(|a| a.0);
        all.truncate(limit);
        (all.into_iter().map(|a| a.1).collect(), total)
    }

    /// Whether names below this place can be looked up at all.
    pub fn knows(&self, scope: &str) -> bool {
        letter(scope).is_some_and(|d| self.vol(d).is_some())
    }
}

/// Searches a place that is not indexed, such as a network folder, by reading it.
/// `found` hears of each match and says whether to go on.
pub fn look_through(scope: &str, query: &str, found: impl Fn(Hit) -> bool + Sync, stop: &AtomicBool) {
    let Some(q) = Query::parse(query) else { return };
    let start = wide(&verbatim(Path::new(scope)));
    let (work, cv) = (Mutex::new((vec![start], 0usize)), Condvar::new());
    std::thread::scope(|s| {
        for _ in 0..16 {
            s.spawn(|| loop {
                let dir = {
                    let mut g = work.lock().unwrap();
                    loop {
                        if stop.load(SeqCst) {
                            g.0.clear();
                        }
                        if let Some(d) = g.0.pop() {
                            g.1 += 1;
                            break d;
                        }
                        if g.1 == 0 {
                            cv.notify_all();
                            return;
                        }
                        g = cv.wait(g).unwrap();
                    }
                };
                let mut dirs = Vec::new();
                let _ = list(&dir, |e| {
                    let name = String::from_utf16_lossy(&e.name);
                    let mut low = Vec::new();
                    lower(&name, &mut low);
                    let flags = flags_of(e.attrs, e.tag);
                    let n = Node { size: e.size, mtime: e.mtime, name: 0, parent: 0, child: NONE, next: NONE, files: 0, len: low.len() as u16, flags };
                    let path = join(&dir, &e.name);
                    if q.score(&n, &low).is_some() && !found(Hit { path: display(&path), size: e.size, mtime: e.mtime, flags: flags & (DIR | HIDDEN | LINK) }) {
                        stop.store(true, SeqCst);
                    }
                    if flags & (DIR | LINK) == DIR {
                        dirs.push(path);
                    }
                });
                let mut g = work.lock().unwrap();
                g.1 -= 1;
                g.0.extend(dirs);
                cv.notify_all();
            });
        }
    });
}

/// A folder in the index, with its entries by lower-case name.
type Table = (u32, HashMap<Vec<u8>, u32>);

impl Vol {
    fn serve(self: Arc<Self>, folder: Option<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        // Watch first, so nothing that happens during the walk is missed.
        let drive = self.letter as char;
        let eye = Eye::new(Path::new(&format!("{drive}:\\")), true, move |c| {
            let Some((action, name)) = c else { return tx.send(Change::Lost).is_ok() };
            if name.starts_with("$Recycle.Bin") {
                return true;
            }
            let path = format!("{drive}:\\{name}");
            tx.send(match action {
                FILE_ACTION_REMOVED | FILE_ACTION_RENAMED_OLD_NAME => Change::Gone(path),
                FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME => Change::Came(path),
                _ => Change::Edited(path),
            })
            .is_ok()
        });
        {
            let mut slot = self.eye.lock().unwrap();
            // It may have been let go of in the meantime. Then the drive is closed again right here.
            if self.off.load(SeqCst) {
                return;
            }
            *slot = eye;
        }
        let file = folder.map(|f| f.join(format!("{}-{:08x}.bin", drive, self.serial)));
        let known = file.as_ref().and_then(|f| Data::read(self.serial, f));
        let had = known.is_some();
        if let Some(d) = known {
            *self.data.write().unwrap() = d;
            self.first.store(false, SeqCst);
            // Search works already. Reading the drive again can wait until things are calm.
            let calm = Instant::now() + Duration::from_secs(8);
            while Instant::now() < calm && !self.off.load(SeqCst) {
                self.follow(&rx);
            }
            self.again(&rx);
        } else {
            self.scan(&self.data, false);
        }
        self.first.store(false, SeqCst);
        if let Some(f) = file.filter(|_| !self.off.load(SeqCst)) {
            let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|t| t > Duration::from_secs(12 * 3600));
            if old || !had {
                let _ = self.data.read().unwrap().write(self.serial, &f);
            }
        }
        let mut last = Instant::now();
        let mut lost = false;
        while let Ok(first) = rx.recv() {
            if self.off.load(SeqCst) {
                return;
            }
            lost |= self.take(std::iter::once(first).chain(rx.try_iter()));
            // Too many changes at once to follow: walk the drive again, but not constantly.
            while lost && !self.off.load(SeqCst) {
                self.follow(&rx);
                if last.elapsed() > Duration::from_secs(60) {
                    lost = self.again(&rx);
                    last = Instant::now();
                }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    /// Follows what happens in the next moment. True when some was lost.
    fn follow(&self, rx: &mpsc::Receiver<Change>) -> bool {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(c) => self.take(std::iter::once(c).chain(rx.try_iter())),
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(150));
                false
            }
        }
    }

    /// Reads the drive again behind what is known. That stays in use and up to date, and
    /// what happens in the meantime is carried over. True when some was lost.
    fn again(&self, rx: &mpsc::Receiver<Change>) -> bool {
        // It will be about as large as what is known.
        let new = {
            let d = self.data.read().unwrap();
            let more = |n: usize| n + n / 32;
            RwLock::new(Data { nodes: Vec::with_capacity(more(d.nodes.len() - d.dead)), names: Vec::with_capacity(more(d.names.len())), ..Default::default() })
        };
        let mut log = Vec::new();
        std::thread::scope(|s| {
            let work = s.spawn(|| self.scan(&new, true));
            while !work.is_finished() {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(c) => {
                        let batch: Vec<Change> = std::iter::once(c).chain(rx.try_iter()).collect();
                        log.extend(batch.iter().cloned());
                        self.take(batch.into_iter());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        if self.off.load(SeqCst) {
            return false;
        }
        *self.data.write().unwrap() = new.into_inner().unwrap();
        self.take(log.into_iter())
    }

    /// The table of a folder, made when it is first asked for.
    fn table<'a>(d: &Data, seen: &'a mut HashMap<String, Table>, dir: &str) -> Option<&'a mut Table> {
        if !seen.contains_key(dir) {
            let id = d.find(dir)?;
            seen.insert(dir.into(), (id, d.children(id).map(|c| (d.low(&d.nodes[c as usize]).to_vec(), c)).collect()));
        }
        seen.get_mut(dir)
    }

    /// Follows a batch of changes. True when some were lost.
    fn take(&self, changes: impl Iterator<Item = Change>) -> bool {
        let mut lost = false;
        let mut edited = HashSet::new();
        // When much happens in one folder, each name would otherwise be looked for in its whole list.
        let mut seen: HashMap<String, Table> = HashMap::new();
        let mut torn = HashSet::new();
        let split = |p: &str| {
            let (d, n) = p.rsplit_once('\\')?;
            let mut l = Vec::new();
            lower(n, &mut l);
            Some((d.to_string(), n.to_string(), l))
        };
        // What was known below a folder that came or went no longer holds.
        let forget = |seen: &mut HashMap<String, Table>, p: &str| {
            let below = format!("{}\\", p.to_lowercase());
            seen.retain(|k, _| !format!("{}\\", k.to_lowercase()).starts_with(&below));
        };
        for c in changes {
            match c {
                Change::Gone(p) => {
                    let Some((dir, _, low)) = split(&p) else { continue };
                    let mut d = self.data.write().unwrap();
                    let Some(t) = Self::table(&d, &mut seen, &dir) else { continue };
                    let Some(id) = t.1.remove(&low) else { continue };
                    torn.insert(t.0);
                    let folder = d.nodes[id as usize].flags & DIR != 0;
                    d.kill(id);
                    if folder {
                        forget(&mut seen, &p);
                    }
                }
                Change::Came(p) => {
                    let z: Vec<u16> = p.encode_utf16().chain([0]).collect();
                    let (Some((attrs, size, mtime)), Some((dir, name, low))) = (attrs_z(&z), split(&p)) else { continue };
                    let link = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink());
                    let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
                    let id = {
                        let mut d = self.data.write().unwrap();
                        let Some(t) = Self::table(&d, &mut seen, &dir) else { continue };
                        if t.1.contains_key(&low) {
                            edited.insert(p);
                            continue;
                        }
                        let id = d.add(t.0, &name, if is_dir { 0 } else { size }, mtime, flags_of(attrs, if link { TAG_SYMLINK } else { 0 }));
                        if !is_dir {
                            d.climb(t.0, size as i64, 1);
                        }
                        t.1.insert(low, id);
                        id
                    };
                    // A folder that was moved here arrives as one event with its contents inside.
                    if is_dir && !link {
                        self.walk(&self.data, vec![(id, p.encode_utf16().collect())], 1);
                        forget(&mut seen, &p);
                    }
                }
                Change::Edited(p) => {
                    edited.insert(p);
                }
                Change::Lost => lost = true,
            }
        }
        if !torn.is_empty() {
            let mut d = self.data.write().unwrap();
            torn.into_iter().for_each(|t| d.sweep(t));
            d.compact();
        }
        for p in edited {
            let z: Vec<u16> = p.encode_utf16().chain([0]).collect();
            let Some((a, size, mtime)) = attrs_z(&z).filter(|a| a.0 & FILE_ATTRIBUTE_DIRECTORY == 0) else { continue };
            let mut d = self.data.write().unwrap();
            let id = match d.find(&p) {
                Some(i) if d.nodes[i as usize].flags & DIR == 0 => i,
                Some(_) => continue,
                None => {
                    // It came while nobody was watching, before the last reading was loaded.
                    if let Some((dir, name)) = p.rsplit_once('\\').and_then(|(dir, n)| Some((d.find(dir)?, n))) {
                        d.add(dir, name, size, mtime, flags_of(a, 0));
                        d.climb(dir, size as i64, 1);
                    }
                    continue;
                }
            };
            let n = &mut d.nodes[id as usize];
            let (more, parent) = (size as i64 - n.size as i64, n.parent);
            (n.size, n.mtime) = (size, mtime);
            n.flags = n.flags & !HIDDEN | flags_of(a, 0) & HIDDEN;
            d.climb(parent, more, 0);
        }
        lost
    }

    /// Reads the whole drive into `to`. `aside` means nobody waits for it.
    fn scan(&self, to: &RwLock<Data>, aside: bool) {
        let name = format!("{}:", self.letter as char);
        to.write().unwrap().add(NONE, &name, 0, 0, DIR);
        let threads = match media(Path::new(&name)) {
            Media::Hdd => 2,
            // So the drive stays free for others.
            _ if aside => 4,
            _ => 12,
        };
        self.walk(to, vec![(0, format!("\\\\?\\{name}\\").encode_utf16().collect())], threads);
        to.write().unwrap().fit();
    }

    fn walk(&self, to: &RwLock<Data>, start: Vec<(u32, Vec<u16>)>, threads: usize) {
        let q = Mutex::new((start, 0usize));
        let cv = Condvar::new();
        let work = || loop {
            let (id, path) = {
                let mut g = q.lock().unwrap();
                loop {
                    if self.off.load(SeqCst) {
                        g.0.clear();
                    }
                    if let Some(x) = g.0.pop() {
                        g.1 += 1;
                        break x;
                    }
                    if g.1 == 0 {
                        cv.notify_all();
                        return;
                    }
                    g = cv.wait(g).unwrap();
                }
            };
            let mut found = Vec::new();
            let _ = list(&path, |e| found.push((String::from_utf16_lossy(&e.name), e)));
            let mut dirs = Vec::new();
            if !found.is_empty() {
                let mut d = to.write().unwrap();
                let (mut bytes, mut files) = (0i64, 0i64);
                for (name, e) in &found {
                    if name == "$Recycle.Bin" {
                        continue;
                    }
                    let f = flags_of(e.attrs, e.tag);
                    let c = d.add(id, name, if f & DIR != 0 { 0 } else { e.size }, e.mtime, f);
                    if f & DIR == 0 {
                        bytes += e.size as i64;
                        files += 1;
                    }
                    if f & (DIR | LINK) == DIR {
                        dirs.push((c, join(&path, &e.name)));
                    }
                }
                d.climb(id, bytes, files);
            }
            let mut g = q.lock().unwrap();
            g.1 -= 1;
            let wake = dirs.len();
            g.0.extend(dirs);
            if wake > 1 || g.1 == 0 {
                cv.notify_all();
            } else if wake == 1 {
                cv.notify_one();
            }
        };
        if threads == 1 {
            return work();
        }
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    // As fast on a PC at rest, but a folder that is being opened goes first.
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
                    work()
                });
            }
        });
    }
}

struct Query {
    words: Vec<Finder<'static>>,
    globs: Vec<Vec<u8>>,
    exts: Vec<Vec<u8>>,
    min: u64,
    max: u64,
    after: i64,
    only: Option<bool>,
}

/// One block of the disk map.
#[derive(Clone, Debug)]
pub struct Part {
    /// Empty for everything too small to show on its own.
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub dir: bool,
    pub parts: Vec<Part>,
}
fn top_parts(mut v: Vec<Part>, keep: usize) -> Vec<Part> {
    v.sort_by_key(|p| std::cmp::Reverse(p.size));
    if v.len() > keep {
        let rest = v.split_off(keep);
        v.push(Part { name: String::new(), size: rest.iter().map(|p| p.size).sum(), files: rest.iter().map(|p| p.files).sum(), dir: false, parts: vec![] });
    }
    v
}

/// Extensions of a kind of file, separated by spaces.
pub fn kind(k: &str) -> Option<&'static str> {
    Some(match k {
        "image" | "picture" | "photo" => "jpg jpeg png gif webp bmp heic avif svg tif tiff ico raw cr2 nef",
        "video" => "mp4 mkv mov avi webm wmv m4v flv",
        "audio" | "music" => "mp3 wav flac m4a aac ogg wma opus",
        "document" | "doc" => "pdf doc docx xls xlsx ppt pptx txt md rtf odt ods odp csv",
        "archive" | "zip" => "zip rar 7z tar gz xz bz2 iso",
        "app" | "program" => "exe msi bat cmd ps1 lnk",
        _ => return None,
    })
}

fn bytes(s: &str) -> Option<u64> {
    let n = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let mul = match &s[n.len()..] {
        "k" | "kb" => 1u64 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        "" | "b" => 1,
        _ => return None,
    };
    Some((n.parse::<f64>().ok()? * mul as f64) as u64)
}

impl Query {
    /// Words all have to match. Also `*.pdf`, `ext:`, `kind:`, `size:>10mb`,
    /// `date:today|week|month|year`, `folder:` and `file:`.
    fn parse(s: &str) -> Option<Query> {
        let mut q = Query { words: vec![], globs: vec![], exts: vec![], min: 0, max: u64::MAX, after: i64::MIN, only: None };
        let mut any = false;
        let mut quoted = false;
        let parts = s.split(|c| {
            if c == '"' {
                quoted = !quoted;
            }
            c == ' ' && !quoted
        });
        for raw in parts {
            let w = raw.replace('"', "");
            if w.is_empty() {
                continue;
            }
            any = true;
            let mut l = Vec::new();
            lower(&w, &mut l);
            let l = String::from_utf8(l).unwrap_or_default();
            let dot = |e: &str| format!(".{}", e.trim_start_matches(['.', '*'])).into_bytes();
            match l.split_once(':') {
                Some(("ext", e)) => q.exts.extend(e.split(',').map(dot)),
                Some(("kind", k)) if kind(k).is_some() => q.exts.extend(kind(k).unwrap().split(' ').map(dot)),
                Some(("size", r)) => {
                    if let Some(n) = r.strip_prefix('<').and_then(bytes) {
                        q.max = n;
                    } else if let Some(n) = bytes(r.trim_start_matches('>')) {
                        q.min = n;
                    }
                    q.only = Some(false);
                }
                Some(("date", r)) => {
                    let days = match r {
                        "today" => 1,
                        "week" => 7,
                        "month" => 31,
                        "year" => 366,
                        _ => 36500,
                    };
                    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as i64;
                    q.after = (now + 11_644_473_600 - days * 86400) * 10_000_000;
                }
                Some((k @ ("folder" | "file"), rest)) => {
                    q.only = Some(k == "folder");
                    if !rest.is_empty() {
                        q.words.push(Finder::new(rest).into_owned());
                    }
                }
                _ if l.contains(['*', '?']) => q.globs.push(l.into_bytes()),
                _ => q.words.push(Finder::new(&l).into_owned()),
            }
        }
        any.then_some(q)
    }

    fn score(&self, n: &Node, name: &[u8]) -> Option<i32> {
        let dir = n.flags & DIR != 0;
        if self.only.is_some_and(|o| o != dir) || n.size < self.min || n.size > self.max || n.mtime < self.after {
            return None;
        }
        if !self.exts.is_empty() && (dir || !self.exts.iter().any(|e| name.ends_with(e))) {
            return None;
        }
        let mut s = 0;
        for w in &self.words {
            let at = w.find(name)?;
            let len = w.needle().len();
            s += match at {
                0 if len == name.len() => 120,
                0 if name.get(len) == Some(&b'.') => 100,
                0 => 60,
                _ if !name[at - 1].is_ascii_alphanumeric() => 35,
                _ => 10,
            };
        }
        if !self.globs.iter().all(|g| glob(g, name)) {
            return None;
        }
        s += if dir { 12 } else { 0 };
        s -= if n.flags & NOISE != 0 { 70 } else { 0 };
        s -= if n.flags & HIDDEN != 0 { 20 } else { 0 };
        Some(s - (name.len() as i32 / 8).min(12))
    }
}

fn glob(p: &[u8], s: &[u8]) -> bool {
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < s.len() {
        if i < p.len() && p[i] == b'*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == b'?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if let Some((a, b)) = star {
            star = Some((a, b + 1));
            i = a + 1;
            j = b + 1;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(drive: u8, d: Data) -> Arc<Vol> {
        Arc::new(Vol { letter: drive, serial: 7, data: RwLock::new(d), first: AtomicBool::new(false), off: AtomicBool::new(false), eye: Mutex::new(None) })
    }

    #[test]
    fn matches_and_ranks() {
        let ix = Index::default();
        let mut d = Data::default();
        let c = d.add(NONE, "C:", 0, 0, DIR);
        let w = d.add(c, "Windows", 0, 0, DIR);
        d.add(w, "report.txt", 5, 0, 0);
        d.climb(w, 5, 1);
        let u = d.add(c, "Üsers", 0, 0, DIR);
        d.add(u, "Report.txt", 5 << 20, 0, 0);
        d.add(u, "old report 2.pdf", 9, 0, 0);
        d.climb(u, (5 << 20) + 9, 2);
        ix.vols.write().unwrap().push(vol(b'C', d));
        let find = |q: &str, s: Option<&str>| ix.search(q, s, 10).0.into_iter().map(|h| h.path).collect::<Vec<_>>();
        assert_eq!(find("report", None)[0], r"C:\Üsers\Report.txt");
        assert_eq!(find("report", None).len(), 3);
        assert_eq!(find("REPORT ext:pdf", None), [r"C:\Üsers\old report 2.pdf"]);
        assert_eq!(find("*.txt size:>1mb", None), [r"C:\Üsers\Report.txt"]);
        assert_eq!(find("\"old report\"", None).len(), 1);
        assert_eq!(find("report", Some(r"c:\windows")), [r"C:\Windows\report.txt"]);
        assert_eq!(find("üsers", None), [r"C:\Üsers"]);
        assert_eq!(ix.folder_size(r"C:\üsers"), Some(((5 << 20) + 9, 2)));
        assert_eq!(ix.largest(None, 2).iter().map(|h| h.size).collect::<Vec<_>>(), [5 << 20, 9]);
        assert_eq!(ix.folder_size(r"C:\"), Some(((5 << 20) + 14, 3)));
        assert_eq!(ix.folder_size(r"\\C\Windows"), None);
        assert!(ix.search("report", Some(r"\\C\Windows"), 10).0.is_empty());

        // Kept on disk and read again.
        let v = ix.vol(b'C').unwrap();
        let f = std::env::temp_dir().join(format!("glide-index-{}.bin", std::process::id()));
        v.data.read().unwrap().write(7, &f).unwrap();
        assert!(Data::read(8, &f).is_none(), "another drive");
        let again = Data::read(7, &f).unwrap();
        assert_eq!(again.weight(0), ((5 << 20) + 14, 3));
        assert_eq!(again.path(again.find(r"c:\üsers\REPORT.txt").unwrap()), r"C:\Üsers\Report.txt");
        let mut b = std::fs::read(&f).unwrap();
        b.pop();
        std::fs::write(&f, &b).unwrap();
        assert!(Data::read(7, &f).is_none(), "cut off");
        std::fs::remove_file(&f).unwrap();

        let mut d = v.data.write().unwrap();
        let id = d.find(r"C:\Üsers").unwrap();
        d.kill(id);
        d.sweep(0);
        drop(d);
        assert_eq!(find("report", None).len(), 1);
        assert_eq!(ix.folder_size(r"C:\"), Some((5, 1)));
    }

    #[test]
    fn gives_room_back() {
        let mut d = Data::default();
        let c = d.add(NONE, "C:", 0, 0, DIR);
        let keep = d.add(c, "keep", 0, 0, DIR);
        for k in 0..3 {
            let gone = d.add(c, &format!("gone {k}"), 0, 0, DIR);
            for i in 0..30_000 {
                d.add(gone, &format!("file {i}"), 1, 0, 0);
            }
            d.climb(gone, 30_000, 30_000);
            d.add(keep, &format!("stays {k}.txt"), 10, 0, 0);
            d.climb(keep, 10, 1);
        }
        for k in 0..3 {
            let g = d.find(&format!(r"C:\gone {k}")).unwrap();
            d.kill(g);
        }
        d.sweep(c);
        d.compact();
        assert_eq!((d.nodes.len(), d.dead), (5, 0));
        assert_eq!(d.weight(0), (30, 3));
        assert_eq!(d.path(d.find(r"C:\keep\stays 1.txt").unwrap()), r"C:\keep\stays 1.txt");
        assert_eq!(d.children(0).count(), 1);
    }

    /// A new file must not double what a whole drive takes.
    #[test]
    fn grows_a_little_at_a_time() {
        let mut d = Data::default();
        let c = d.add(NONE, "C:", 0, 0, DIR);
        for i in 0..200_000 {
            d.add(c, &format!("File {i}"), 1, 0, 0);
        }
        d.fit();
        for i in 0..20_000 {
            d.add(c, &format!("Émile {i}.TXT"), 1, 0, 0);
            assert!(d.nodes.capacity() <= d.nodes.len() + d.nodes.len() / 16 + 4096);
            assert!(d.names.capacity() <= d.names.len() + d.names.len() / 16 + 4096);
        }
        let n = &d.nodes[d.nodes.len() - 1];
        assert_eq!((d.name(n), d.low(n)), ("Émile 19999.TXT", "émile 19999.txt".as_bytes()));
        assert_eq!(d.path(d.find(r"C:\FILE 7").unwrap()), r"C:\File 7");
        assert_eq!(d.hit(1).flags, 0);
    }

    /// Follows real changes in a folder, thousands at once.
    #[test]
    fn follows_a_crowd() {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!("glide-crowd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("in")).unwrap();
        let shown = display(&wide(&root));
        let mut d = Data::default();
        let mut at = d.add(NONE, &shown[..2], 0, 0, DIR);
        for p in shown.split('\\').skip(1) {
            at = d.add(at, p, 0, 0, DIR);
        }
        d.add(at, "in", 0, 0, DIR);
        let v = vol(shown.as_bytes()[0], d);
        let name = |i: usize| format!("{shown}\\in\\n{i}.txt");
        for i in 0..6000 {
            std::fs::write(name(i), "abc").unwrap();
        }
        let t = Instant::now();
        assert!(!v.take((0..6000).map(|i| Change::Came(name(i)))));
        let took = t.elapsed();
        let find = |p: &str| {
            let d = v.data.read().unwrap();
            d.find(p).map(|i| d.weight(i))
        };
        assert_eq!(find(&format!("{shown}\\in")), Some((18_000, 6000)));
        for i in 0..5999 {
            std::fs::remove_file(name(i)).unwrap();
        }
        std::fs::write(name(5999), "abcdef").unwrap();
        v.take((0..5999).map(|i| Change::Gone(name(i))).chain([Change::Edited(name(5999))]));
        assert_eq!(find(&format!("{shown}\\in")), Some((6, 1)));
        std::fs::write(name(7000), "ab").unwrap();
        v.take([Change::Edited(name(7000))].into_iter());
        assert_eq!(find(&format!("{shown}\\in")), Some((8, 2)));
        assert!(took < Duration::from_secs(4), "took {took:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
