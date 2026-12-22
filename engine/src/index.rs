//! In-memory index of every file name on the local drives.
//!
//! Built by a parallel folder walk, so it needs no administrator rights, and
//! kept current with change notifications from each volume.
use crate::win::*;
use memchr::memmem::Finder;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

const NONE: u32 = u32::MAX;
pub const DIR: u8 = 1;
pub const HIDDEN: u8 = 2;
pub const LINK: u8 = 4;
const DEAD: u8 = 8;
/// Inside a folder people rarely search on purpose; ranked lower.
const NOISE: u8 = 16;

struct Node {
    size: u64,
    mtime: i64,
    name: u32,
    parent: u32,
    child: u32,
    next: u32,
    len: u16,
    flags: u8,
}

#[derive(Default)]
struct Data {
    nodes: Vec<Node>,
    names: Vec<u8>,
    /// Lower-case names at the same offsets as `names`.
    lower: Vec<u8>,
    roots: Vec<(u8, u32)>,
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
    fn add(&mut self, parent: u32, name: &str, size: u64, mtime: i64, mut flags: u8) -> u32 {
        let id = self.nodes.len() as u32;
        let off = self.names.len();
        self.names.extend_from_slice(name.as_bytes());
        lower(name, &mut self.lower);
        let mut next = NONE;
        if parent != NONE {
            let p = &mut self.nodes[parent as usize];
            next = std::mem::replace(&mut p.child, id);
            flags |= p.flags & NOISE;
            if flags & DIR != 0 && QUIET.contains(&&self.lower[off..]) {
                flags |= NOISE;
            }
        }
        self.nodes.push(Node { size, mtime, name: off as u32, parent, child: NONE, next, len: name.len() as u16, flags });
        id
    }
    fn low(&self, n: &Node) -> &[u8] {
        &self.lower[n.name as usize..n.name as usize + n.len as usize]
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
    fn find(&self, path: &str) -> Option<u32> {
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        let mut parts = path.split(['\\', '/']).filter(|p| !p.is_empty());
        let drive = parts.next()?.as_bytes().first()?.to_ascii_uppercase();
        let mut id = self.roots.iter().find(|r| r.0 == drive)?.1;
        let mut l = Vec::new();
        for p in parts {
            l.clear();
            lower(p, &mut l);
            id = self.children(id).find(|&c| self.low(&self.nodes[c as usize]) == l)?;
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
        Hit { path: self.path(i), size: n.size, mtime: n.mtime, flags: n.flags & (DIR | HIDDEN | LINK) }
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
    fn kill(&mut self, id: u32) {
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            stack.extend(self.children(i));
            self.nodes[i as usize].flags |= DEAD;
        }
        // Unlink the top so sibling lists do not fill up with dead entries.
        let (parent, next) = (self.nodes[id as usize].parent, self.nodes[id as usize].next);
        if parent != NONE {
            let mut c = self.nodes[parent as usize].child;
            if c == id {
                self.nodes[parent as usize].child = next;
                return;
            }
            while c != NONE {
                let n = self.nodes[c as usize].next;
                if n == id {
                    self.nodes[c as usize].next = next;
                    return;
                }
                c = n;
            }
        }
    }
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

#[derive(Default)]
pub struct Index {
    data: RwLock<Data>,
    scanning: AtomicUsize,
    /// Drives being watched.
    drives: Mutex<HashSet<u8>>,
}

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

    /// Starts indexing drives that appeared and drops those that left.
    pub fn sync_drives(self: &Arc<Self>) {
        let mask = unsafe { GetLogicalDrives() };
        let mut have = self.drives.lock().unwrap();
        for i in 0..26u8 {
            let d = b'A' + i;
            let root = PathBuf::from(format!("{}:\\", d as char));
            let there = mask & (1 << i) != 0;
            if !there && have.remove(&d) {
                self.forget(d);
            } else if there && !have.contains(&d) && media(&root) != Media::Network && std::fs::read_dir(&root).is_ok() {
                have.insert(d);
                let me = self.clone();
                self.scanning.fetch_add(1, SeqCst);
                std::thread::spawn(move || me.serve(d));
            }
        }
    }

    fn forget(&self, drive: u8) {
        let mut d = self.data.write().unwrap();
        if let Some(i) = d.roots.iter().position(|r| r.0 == drive) {
            let id = d.roots.remove(i).1;
            d.kill(id);
        }
    }

    pub fn scanning(&self) -> bool {
        self.scanning.load(SeqCst) > 0
    }

    pub fn len(&self) -> usize {
        self.data.read().unwrap().nodes.len()
    }

    fn serve(self: Arc<Self>, drive: u8) {
        let (tx, rx) = mpsc::channel();
        // Watch first, so nothing that happens during the walk is missed.
        std::thread::spawn(move || watch(drive, tx));
        self.scan(drive);
        self.scanning.fetch_sub(1, SeqCst);
        let mut last = Instant::now();
        while let Ok(first) = rx.recv() {
            let mut lost = false;
            let mut edited = HashSet::new();
            for c in std::iter::once(first).chain(rx.try_iter()) {
                match c {
                    Change::Gone(p) => {
                        let mut d = self.data.write().unwrap();
                        if let Some(id) = d.find(&p) {
                            d.kill(id);
                        }
                    }
                    Change::Came(p) => self.came(&p),
                    Change::Edited(p) => {
                        edited.insert(p);
                    }
                    Change::Lost => lost = true,
                }
            }
            for p in edited {
                let z: Vec<u16> = p.encode_utf16().chain([0]).collect();
                if let Some((a, size, mtime)) = attrs_z(&z) {
                    if a & FILE_ATTRIBUTE_DIRECTORY == 0 {
                        let mut d = self.data.write().unwrap();
                        if let Some(id) = d.find(&p) {
                            let n = &mut d.nodes[id as usize];
                            (n.size, n.mtime) = (size, mtime);
                        }
                    }
                }
            }
            if lost {
                // Too many changes at once to follow: walk the drive again, but not constantly.
                std::thread::sleep(Duration::from_secs(60).saturating_sub(last.elapsed()));
                self.forget(drive);
                self.scan(drive);
                last = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn came(&self, p: &str) {
        let z: Vec<u16> = p.encode_utf16().chain([0]).collect();
        let Some((attrs, size, mtime)) = attrs_z(&z) else { return };
        let Some((dir, name)) = p.rsplit_once('\\') else { return };
        let id = {
            let mut d = self.data.write().unwrap();
            let Some(parent) = d.find(dir) else { return };
            if let Some(id) = d.find(p) {
                let n = &mut d.nodes[id as usize];
                (n.size, n.mtime) = (size, mtime);
                return;
            }
            let link = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
            d.add(parent, name, size, mtime, flags_of(attrs, if link { TAG_SYMLINK } else { 0 }))
        };
        // A folder that was moved here arrives as one event with its contents inside.
        if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
            self.walk(vec![(id, p.encode_utf16().collect())], 1);
        }
    }

    fn scan(&self, drive: u8) {
        let name = format!("{}:", drive as char);
        let id = {
            let mut d = self.data.write().unwrap();
            let id = d.add(NONE, &name, 0, 0, DIR);
            d.roots.push((drive, id));
            id
        };
        let threads = if media(Path::new(&name)) == Media::Hdd { 2 } else { 12 };
        self.walk(vec![(id, format!("\\\\?\\{name}\\").encode_utf16().collect())], threads);
    }

    fn walk(&self, start: Vec<(u32, Vec<u16>)>, threads: usize) {
        let q = Mutex::new((start, 0usize));
        let cv = Condvar::new();
        let work = || loop {
            let (id, path) = {
                let mut g = q.lock().unwrap();
                loop {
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
                let mut d = self.data.write().unwrap();
                for (name, e) in &found {
                    if name == "$Recycle.Bin" {
                        continue;
                    }
                    let f = flags_of(e.attrs, e.tag);
                    let c = d.add(id, name, e.size, e.mtime, f);
                    if f & (DIR | LINK) == DIR {
                        dirs.push((c, join(&path, &e.name)));
                    }
                }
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
                s.spawn(work);
            }
        });
    }

    /// Total size and file count below a folder, if it is indexed.
    pub fn folder_size(&self, path: &str) -> Option<(u64, u64)> {
        let d = self.data.read().unwrap();
        let mut stack = vec![d.find(path)?];
        let (mut bytes, mut files) = (0, 0);
        while let Some(i) = stack.pop() {
            for c in d.children(i) {
                let n = &d.nodes[c as usize];
                if n.flags & DIR != 0 {
                    stack.push(c);
                } else {
                    bytes += n.size;
                    files += 1;
                }
            }
        }
        Some((bytes, files))
    }

    /// Walks everything below `scope`, or every drive.
    fn each(&self, d: &Data, scope: Option<&str>, mut f: impl FnMut(u32, &Node)) -> Option<()> {
        let mut stack = match scope {
            Some(s) => vec![d.find(s)?],
            None => d.roots.iter().map(|r| r.1).collect(),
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
        let d = self.data.read().unwrap();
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
        heap.into_sorted_vec().into_iter().map(|r| d.hit(r.0 .1)).collect()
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
        let d = self.data.read().unwrap();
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
        let d = self.data.read().unwrap();
        let quiet = scope.and_then(|s| d.find(s)).is_some_and(|i| d.nodes[i as usize].flags & NOISE != 0);
        let mut ids = Vec::new();
        self.each(&d, scope, |id, n| {
            if n.flags & (DIR | LINK) == 0 && (quiet || n.flags & NOISE == 0) && want(d.low(n)) {
                ids.push(id);
            }
        })?;
        ids.sort_by_key(|&i| std::cmp::Reverse(d.nodes[i as usize].mtime));
        Some(ids.into_iter().map(|i| d.hit(i)).collect())
    }

    /// Topmost folders below `scope` with no file anywhere inside. Hidden, linked and
    /// program folders count as used.
    pub fn empty_dirs(&self, scope: &str) -> Option<Vec<String>> {
        let d = self.data.read().unwrap();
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
        let d = self.data.read().unwrap();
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
        let d = self.data.read().unwrap();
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
        let d = self.data.read().unwrap();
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
        let d = self.data.read().unwrap();
        let root = match scope {
            Some(s) => match d.find(s) {
                Some(id) => Some(id),
                None => return (vec![], 0),
            },
            None => None,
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
                                if root.is_none_or(|r| i as u32 != r && d.under(i as u32, r)) {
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
        let total = parts.iter().map(|p| p.1).sum();
        let mut all: Vec<_> = parts.into_iter().flat_map(|p| p.0).collect();
        all.sort_unstable();
        all.truncate(limit);
        let hits = all
            .into_iter()
            .map(|(_, i)| d.hit(i))
            .collect();
        (hits, total)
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

/// Reports changes on a drive until it goes away.
fn watch(drive: u8, tx: mpsc::Sender<Change>) {
    let root: Vec<u16> = format!("{}:\\\0", drive as char).encode_utf16().collect();
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let mut buf = vec![0u64; 128 << 10];
    unsafe {
        let h = CreateFileW(root.as_ptr(), FILE_LIST_DIRECTORY, share, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return;
        }
        let h = Handle(h);
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE;
        loop {
            let mut n = 0u32;
            let size = (buf.len() * 8) as u32;
            if ReadDirectoryChangesW(h.0, buf.as_mut_ptr() as *mut c_void, size, 1, what, &mut n, null_mut(), None) == 0 {
                if last() == ERROR_NOTIFY_ENUM_DIR {
                    n = 0;
                } else {
                    return;
                }
            }
            if n == 0 {
                if tx.send(Change::Lost).is_err() {
                    return;
                }
                continue;
            }
            let mut p = buf.as_ptr() as *const u8;
            loop {
                let i = &*(p as *const FILE_NOTIFY_INFORMATION);
                let name = std::slice::from_raw_parts(i.FileName.as_ptr(), i.FileNameLength as usize / 2);
                let path = format!("{}:\\{}", drive as char, String::from_utf16_lossy(name));
                if !path[3..].starts_with("$Recycle.Bin") {
                    let c = match i.Action {
                        FILE_ACTION_REMOVED | FILE_ACTION_RENAMED_OLD_NAME => Change::Gone(path),
                        FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME => Change::Came(path),
                        _ => Change::Edited(path),
                    };
                    if tx.send(c).is_err() {
                        return;
                    }
                }
                if i.NextEntryOffset == 0 {
                    break;
                }
                p = p.add(i.NextEntryOffset as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_and_ranks() {
        let ix = Index::default();
        {
            let mut d = ix.data.write().unwrap();
            let c = d.add(NONE, "C:", 0, 0, DIR);
            d.roots.push((b'C', c));
            let w = d.add(c, "Windows", 0, 0, DIR);
            d.add(w, "report.txt", 5, 0, 0);
            let u = d.add(c, "Üsers", 0, 0, DIR);
            d.add(u, "Report.txt", 5 << 20, 0, 0);
            d.add(u, "old report 2.pdf", 9, 0, 0);
        }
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
        let mut d = ix.data.write().unwrap();
        let id = d.find(r"C:\Üsers").unwrap();
        d.kill(id);
        drop(d);
        assert_eq!(find("report", None).len(), 1);
    }
}
