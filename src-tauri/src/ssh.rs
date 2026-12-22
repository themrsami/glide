//! Servers as folders. Windows' own ssh makes the connection, so keys, the agent
//! and ~/.ssh/config work as they do in a terminal. Glide speaks SFTP over it.
//! Passwords stay in memory until the last window closes; they are never saved.
use crate::{tools, track};
use glide_engine::{Job, Op};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

type Res<T> = Result<T, String>;
const NO_WINDOW: u32 = 0x0800_0000;
/// Every server takes this much at once.
const PIECE: u32 = 32 << 10;
/// Requests on their way, so a far server is not waited for at each piece.
const AHEAD: usize = 64;
const LOST: &str = "The connection to the server was lost";

/* The protocol: version 3, as every server speaks it */

#[derive(Default, Clone, Copy, Debug)]
struct Attrs {
    size: u64,
    mode: Option<u32>,
    time: u32,
}
impl Attrs {
    fn dir(&self) -> bool {
        self.mode.is_some_and(|m| m & 0o170000 == 0o040000)
    }
    fn link(&self) -> bool {
        self.mode.is_some_and(|m| m & 0o170000 == 0o120000)
    }
}

#[derive(Default)]
struct Out(Vec<u8>);
impl Out {
    fn n(mut self, v: u32) -> Self {
        self.0.extend(v.to_be_bytes());
        self
    }
    fn q(mut self, v: u64) -> Self {
        self.0.extend(v.to_be_bytes());
        self
    }
    fn s(mut self, v: &[u8]) -> Self {
        self.0.extend((v.len() as u32).to_be_bytes());
        self.0.extend(v);
        self
    }
}
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn n(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn q(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn s(&mut self) -> Option<&'a [u8]> {
        let n = self.n()? as usize;
        self.take(n)
    }
    fn attrs(&mut self) -> Option<Attrs> {
        let f = self.n()?;
        let mut a = Attrs::default();
        if f & 1 != 0 {
            a.size = self.q()?;
        }
        if f & 2 != 0 {
            self.q()?;
        }
        if f & 4 != 0 {
            a.mode = Some(self.n()?);
        }
        if f & 8 != 0 {
            self.n()?;
            a.time = self.n()?;
        }
        if f & 0x8000_0000 != 0 {
            for _ in 0..self.n()? {
                self.s()?;
                self.s()?;
            }
        }
        Some(a)
    }
}

type Answer = (u8, Vec<u8>);
type Waiting = Arc<Mutex<Option<HashMap<u32, mpsc::Sender<Answer>>>>>;

struct Conn {
    input: Mutex<ChildStdin>,
    /// `None` once the connection is gone.
    waiting: Waiting,
    next: AtomicU32,
    child: Mutex<Child>,
    home: String,
}
impl Drop for Conn {
    fn drop(&mut self) {
        let mut c = self.child.lock().unwrap();
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn trouble(b: &[u8]) -> (u32, String) {
    let mut i = In(b);
    let code = i.n().unwrap_or(4);
    let said = String::from_utf8_lossy(i.s().unwrap_or_default()).into_owned();
    let t = match code {
        2 => "It is no longer there".into(),
        3 => "The server doesn't allow this".into(),
        4 if said.is_empty() || said == "Failure" => "The server refused".into(),
        8 => "The server can't do this".into(),
        _ => said,
    };
    (code, t)
}

impl Conn {
    fn new(mut child: Child) -> Res<Conn> {
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::with_capacity(256 << 10, child.stdout.take().unwrap());
        input.write_all(&[0, 0, 0, 5, 1, 0, 0, 0, 3]).and_then(|_| input.flush()).map_err(|_| LOST)?;
        let hello = packet(&mut output).filter(|p| p.0 == 2).ok_or(LOST);
        if let Err(e) = hello {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e.into());
        }
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let w = waiting.clone();
        std::thread::spawn(move || {
            while let Some((kind, body)) = packet(&mut output) {
                if body.len() < 4 {
                    break;
                }
                let id = u32::from_be_bytes(body[..4].try_into().unwrap());
                let to = w.lock().unwrap().as_mut().and_then(|m| m.remove(&id));
                if let Some(to) = to {
                    let _ = to.send((kind, body[4..].to_vec()));
                }
            }
            // Dropping the senders wakes everybody who still waits.
            *w.lock().unwrap() = None;
        });
        let mut c = Conn { input: Mutex::new(input), waiting, next: AtomicU32::new(1), child: Mutex::new(child), home: String::new() };
        c.home = c.real(".")?;
        Ok(c)
    }
    fn alive(&self) -> bool {
        self.waiting.lock().unwrap().is_some()
    }
    fn send(&self, kind: u8, body: Out) -> Res<mpsc::Receiver<Answer>> {
        let id = self.next.fetch_add(1, SeqCst);
        let (tx, rx) = mpsc::channel();
        self.waiting.lock().unwrap().as_mut().ok_or(LOST)?.insert(id, tx);
        let mut p = Vec::with_capacity(body.0.len() + 9);
        p.extend((body.0.len() as u32 + 5).to_be_bytes());
        p.push(kind);
        p.extend(id.to_be_bytes());
        p.extend(body.0);
        self.input.lock().unwrap().write_all(&p).map_err(|_| LOST)?;
        Ok(rx)
    }
    fn ask(&self, kind: u8, body: Out) -> Res<Answer> {
        got(&self.send(kind, body)?)
    }
    /// For requests whose only answer is whether it worked.
    fn act(&self, kind: u8, body: Out) -> Res<()> {
        done(self.ask(kind, body)?)
    }
    fn real(&self, p: &str) -> Res<String> {
        let (k, b) = self.ask(16, Out::default().s(p.as_bytes()))?;
        if k != 104 {
            return Err(trouble(&b).1);
        }
        let mut i = In(&b);
        i.n();
        i.s().map(|s| String::from_utf8_lossy(s).into_owned()).ok_or(LOST.into())
    }
    fn open(&self, p: &str, flags: u32) -> Res<Vec<u8>> {
        handle(self.ask(3, Out::default().s(p.as_bytes()).n(flags).n(0))?)
    }
    fn close(&self, h: &[u8]) -> Res<()> {
        self.act(4, Out::default().s(h))
    }
    /// `follow` looks at what a link points to.
    fn stat(&self, p: &str, follow: bool) -> Res<Option<Attrs>> {
        let (k, b) = self.ask(if follow { 17 } else { 7 }, Out::default().s(p.as_bytes()))?;
        match k {
            105 => Ok(In(&b).attrs()),
            _ if trouble(&b).0 == 2 => Ok(None),
            _ => Err(trouble(&b).1),
        }
    }
    fn list(&self, p: &str) -> Res<Vec<(String, Attrs)>> {
        let h = handle(self.ask(11, Out::default().s(p.as_bytes()))?)?;
        let mut out = Vec::new();
        let mut ahead = VecDeque::new();
        let mut over = false;
        let mut bad = None;
        loop {
            while !over && ahead.len() < 4 {
                ahead.push_back(self.send(12, Out::default().s(&h))?);
            }
            let Some(rx) = ahead.pop_front() else { break };
            let (k, b) = got(&rx)?;
            if k != 104 {
                over = true;
                let (code, t) = trouble(&b);
                if code != 1 {
                    bad = Some(t);
                }
                continue;
            }
            let mut i = In(&b);
            for _ in 0..i.n().unwrap_or(0) {
                let (Some(n), Some(_), Some(a)) = (i.s(), i.s(), i.attrs()) else { break };
                if n != b"." && n != b".." {
                    out.push((String::from_utf8_lossy(n).into_owned(), a));
                }
            }
        }
        let _ = self.close(&h);
        match bad {
            Some(e) if out.is_empty() => Err(e),
            _ => Ok(out),
        }
    }
    /// Sends what `each` is given, many pieces at a time. `each` returns false to stop.
    fn read(&self, p: &str, size: u64, mut each: impl FnMut(&[u8]) -> Res<bool>) -> Res<()> {
        let h = self.open(p, 1)?;
        let r = (|| {
            let mut ahead: VecDeque<(u64, u32, mpsc::Receiver<Answer>)> = VecDeque::new();
            let mut at = 0u64;
            let mut over = false;
            let ask = |at: u64, n: u32| Ok::<_, String>((at, n, self.send(5, Out::default().s(&h).q(at).n(n))?));
            loop {
                // One piece past the end finds out that it is the end, even if the file grew.
                while !over && ahead.len() < AHEAD && (at <= size || ahead.is_empty()) {
                    ahead.push_back(ask(at, PIECE)?);
                    at += PIECE as u64;
                }
                let Some((from, n, rx)) = ahead.pop_front() else { return Ok(()) };
                let (k, b) = got(&rx)?;
                if k != 103 {
                    let (code, t) = trouble(&b);
                    if code != 1 {
                        return Err(t);
                    }
                    over = true;
                    continue;
                }
                let d = In(&b).s().ok_or(LOST)?;
                if d.is_empty() {
                    over = true;
                    continue;
                }
                if !each(d)? {
                    return Ok(());
                }
                if (d.len() as u32) < n && !over {
                    ahead.push_front(ask(from + d.len() as u64, n - d.len() as u32)?);
                }
            }
        })();
        let _ = self.close(&h);
        r
    }
    fn write(&self, p: &str, mut from: impl Read, time: u32, mode: Option<u32>, mut each: impl FnMut(usize) -> bool) -> Res<bool> {
        // Write, create, and empty it first.
        let h = self.open(p, 2 | 8 | 16)?;
        let r = (|| {
            let mut ahead: VecDeque<mpsc::Receiver<Answer>> = VecDeque::new();
            let mut at = 0u64;
            let mut b = vec![0u8; PIECE as usize];
            loop {
                let mut n = 0;
                while n < b.len() {
                    match from.read(&mut b[n..]).map_err(|e| e.to_string())? {
                        0 => break,
                        k => n += k,
                    }
                }
                if n == 0 {
                    break;
                }
                ahead.push_back(self.send(6, Out::default().s(&h).q(at).s(&b[..n]))?);
                at += n as u64;
                if ahead.len() >= AHEAD {
                    done(got(&ahead.pop_front().unwrap())?)?;
                }
                if !each(n) {
                    return Ok(false);
                }
            }
            for rx in ahead {
                done(got(&rx)?)?;
            }
            // Some servers allow no changes to dates or rights; the file is there all the same.
            let a = mode.map_or(Out::default().s(&h).n(8), |m| Out::default().s(&h).n(4 | 8).n(m & 0o7777));
            let _ = self.act(10, a.n(time).n(time));
            Ok(true)
        })();
        let c = self.close(&h);
        r.and_then(|v| c.map(|_| v))
    }
    /// Renames over what is there, in one step where the server can.
    fn replace(&self, from: &str, to: &str) -> Res<()> {
        if self.act(200, Out::default().s(b"posix-rename@openssh.com").s(from.as_bytes()).s(to.as_bytes())).is_ok() {
            return Ok(());
        }
        let _ = self.act(13, Out::default().s(to.as_bytes()));
        self.act(18, Out::default().s(from.as_bytes()).s(to.as_bytes()))
    }
}
fn packet(r: &mut impl Read) -> Option<Answer> {
    let mut n = [0; 4];
    r.read_exact(&mut n).ok()?;
    let n = u32::from_be_bytes(n) as usize;
    // Anything else is a server that prints text where the protocol should be.
    if !(1..=1 << 20).contains(&n) {
        return None;
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b).ok()?;
    let k = b.remove(0);
    Some((k, b))
}
fn got(rx: &mpsc::Receiver<Answer>) -> Res<Answer> {
    rx.recv_timeout(Duration::from_secs(90)).map_err(|_| LOST.to_string())
}
fn done((k, b): Answer) -> Res<()> {
    match trouble(&b) {
        (0, _) if k == 101 => Ok(()),
        (_, t) => Err(t),
    }
}
fn handle((k, b): Answer) -> Res<Vec<u8>> {
    if k == 102 { In(&b).s().map(<[u8]>::to_vec).ok_or(LOST.into()) } else { Err(trouble(&b).1) }
}

/* Connecting */

static CONNS: Mutex<Option<HashMap<String, Arc<Conn>>>> = Mutex::new(None);
/// One attempt at a time, so a password is asked for once.
static DOOR: Mutex<()> = Mutex::new(());
/// Answers that worked, by server and question.
static KNOWN: Mutex<Option<HashMap<(String, String), String>>> = Mutex::new(None);
static ASKED: Mutex<Option<HashMap<u32, mpsc::Sender<Option<String>>>>> = Mutex::new(None);
static COUNT: AtomicU32 = AtomicU32::new(1);

/// Closes every connection and forgets the passwords.
pub fn forget() {
    *KNOWN.lock().unwrap() = None;
    let c = CONNS.lock().unwrap().take();
    std::thread::spawn(move || drop(c));
}

/// "user@host:port" as arguments for ssh. Nothing in it can be taken for an option.
fn target(host: &str) -> Res<Vec<String>> {
    let bad = || "This isn't the address of a server".to_string();
    let (user, rest) = host.rsplit_once('@').map_or((None, host), |(u, r)| (Some(u), r));
    let (name, port) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((n, p)) => (n, p.strip_prefix(':')),
        None => rest.rsplit_once(':').filter(|x| !x.0.contains(':')).map_or((rest, None), |(n, p)| (n, Some(p))),
    };
    let fine = |s: &str, more: &str| !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_alphanumeric() || more.contains(c));
    if !fine(name, ".-_:%") || user.is_some_and(|u| !fine(u, ".-_+@$\\")) {
        return Err(bad());
    }
    let mut v = Vec::new();
    if let Some(p) = port {
        v.extend(["-p".into(), p.parse::<u16>().map_err(|_| bad())?.to_string()]);
    }
    if let Some(u) = user {
        v.extend(["-l".into(), u.to_string()]);
    }
    v.extend(["--".into(), name.to_string()]);
    Ok(v)
}

fn program() -> PathBuf {
    let own = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32\\OpenSSH\\ssh.exe");
    if own.exists() { own } else { "ssh.exe".into() }
}

/// ssh starts Glide to ask for a password. This small copy passes the question on
/// to the running one, prints the answer and ends.
pub fn helper() -> bool {
    let Ok(to) = std::env::var("GLIDE_ASK") else { return false };
    let answer = (|| {
        let (port, token) = to.split_once(':')?;
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse().ok()?)).ok()?;
        let question = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
        s.write_all(format!("{token}\n{}\n", serde_json::to_string(&question).ok()?).as_bytes()).ok()?;
        let mut a = String::new();
        BufReader::new(s).read_line(&mut a).ok()?;
        serde_json::from_str::<Option<String>>(&a).ok()?
    })();
    let Some(a) = answer else { std::process::exit(1) };
    let _ = std::io::stdout().write_all(format!("{a}\n").as_bytes());
    std::process::exit(0)
}

#[derive(Serialize, Clone)]
struct Question {
    id: u32,
    host: String,
    text: String,
    /// password, code or trust.
    kind: &'static str,
    again: bool,
}

#[tauri::command]
pub fn ssh_answer(id: u32, text: Option<String>) {
    if let Some(t) = ASKED.lock().unwrap().as_mut().and_then(|a| a.remove(&id)) {
        let _ = t.send(text);
    }
}

fn kind_of(q: &str) -> &'static str {
    let l = q.to_lowercase();
    if l.contains("(yes/no") {
        "trust"
    } else if l.contains("password") || l.contains("passphrase") {
        "password"
    } else {
        "code"
    }
}

/// `ask` gets a question and whether it was asked before.
fn connect(host: &str, ask: impl Fn(&str, bool) -> Option<String> + Send + Sync) -> Res<Conn> {
    use std::hash::{BuildHasher, Hasher};
    let args = target(host)?;
    let port = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let at = port.local_addr().map_err(|e| e.to_string())?.port();
    // Random numbers from the system, so no other program can pose as the helper.
    let token: String = (0..4).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect();
    let mut c = Command::new(program());
    c.args(["-T", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=20", "-o", "ServerAliveCountMax=3", "-o", "PermitLocalCommand=no", "-o", "ClearAllForwardings=yes", "-o", "ForwardAgent=no", "-o", "NumberOfPasswordPrompts=3"]);
    if let Ok(o) = std::env::var("GLIDE_SSH_OPTIONS") {
        c.args(o.split('|')); // for trying this out without touching the real known_hosts
    }
    c.arg("-s").args(args).arg("sftp");
    c.env("SSH_ASKPASS", std::env::current_exe().map_err(|e| e.to_string())?).env("SSH_ASKPASS_REQUIRE", "force").env("DISPLAY", "glide").env("GLIDE_ASK", format!("{at}:{token}"));
    let mut child = c.creation_flags(NO_WINDOW).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| "Windows' SSH client isn't installed. It is called OpenSSH Client under Optional features in Windows settings")?;
    let mut err = child.stderr.take().unwrap();
    let over = AtomicBool::new(false);
    let gave_up = AtomicBool::new(false);
    let (tx, said) = mpsc::channel();
    std::thread::spawn(move || {
        let mut t = Vec::new();
        let _ = err.by_ref().take(64 << 10).read_to_end(&mut t);
        let _ = tx.send(String::from_utf8_lossy(&t).into_owned());
        let _ = std::io::copy(&mut err, &mut std::io::sink());
    });
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            let mut before = HashSet::new();
            for stream in port.incoming() {
                if over.load(SeqCst) {
                    return;
                }
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut r = BufReader::new(stream.try_clone().unwrap().take(16 << 10));
                let (mut t, mut q) = (String::new(), String::new());
                if r.read_line(&mut t).is_err() || t.trim_end() != token || r.read_line(&mut q).is_err() {
                    continue;
                }
                let q: String = serde_json::from_str(&q).unwrap_or_default();
                let a = if gave_up.load(SeqCst) { None } else { ask(&q, !before.insert(q.clone())) };
                if a.is_none() {
                    gave_up.store(true, SeqCst);
                }
                let _ = stream.write_all(format!("{}\n", serde_json::to_string(&a).unwrap()).as_bytes());
            }
        });
        let r = Conn::new(child);
        over.store(true, SeqCst);
        let _ = std::net::TcpStream::connect(("127.0.0.1", at));
        r
    });
    r.map_err(|e| {
        if gave_up.load(SeqCst) {
            return String::new();
        }
        explain(&said.recv_timeout(Duration::from_secs(3)).unwrap_or_default()).unwrap_or(e)
    })
}

/// What ssh says, in plain words.
fn explain(said: &str) -> Option<String> {
    let l = said.to_lowercase();
    let t = if l.contains("identification has changed") {
        "This server is not the one you connected to before: its key has changed. Somebody may be in between, or it was set up again. If you are sure, remove its old line from known_hosts in the .ssh folder"
    } else if l.contains("permission denied") {
        "The server did not accept the sign-in"
    } else if l.contains("could not resolve") {
        "No server with this name was found"
    } else if l.contains("timed out") {
        "The server did not answer"
    } else if l.contains("refused") {
        "Nothing answers for SSH at this address"
    } else if l.contains("subsystem request failed") {
        "This server doesn't offer its files over SFTP"
    } else if l.contains("host key verification failed") {
        "The server's key was not accepted"
    } else {
        return said.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(200).collect());
    };
    Some(t.into())
}

fn have(host: &str) -> Option<Arc<Conn>> {
    CONNS.lock().unwrap().as_ref()?.get(host).filter(|c| c.alive()).cloned()
}
fn conn(window: &tauri::Window, host: &str) -> Res<Arc<Conn>> {
    if let Some(c) = have(host) {
        return Ok(c);
    }
    let _one = DOOR.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = have(host) {
        return Ok(c);
    }
    let gave = Mutex::new(Vec::new());
    let c = connect(host, |q, again| {
        let key = (host.to_string(), q.to_string());
        let kind = kind_of(q);
        if kind == "password" && !again {
            if let Some(a) = KNOWN.lock().unwrap().as_ref().and_then(|k| k.get(&key).cloned()) {
                return Some(a);
            }
        }
        let id = COUNT.fetch_add(1, SeqCst);
        let (tx, rx) = mpsc::channel();
        ASKED.lock().unwrap().get_or_insert_default().insert(id, tx);
        let text: String = q.chars().filter(|c| !c.is_control() || *c == '\n').take(1200).collect();
        let _ = window.emit_to(window.label(), "ssh-ask", Question { id, host: host.into(), text, kind, again });
        let a = rx.recv_timeout(Duration::from_secs(300)).ok().flatten();
        if a.is_none() {
            ssh_answer(id, None);
        }
        if let (Some(a), "password") = (&a, kind) {
            gave.lock().unwrap().push((key, a.clone()));
        }
        a
    })?;
    KNOWN.lock().unwrap().get_or_insert_default().extend(gave.into_inner().unwrap());
    let c = Arc::new(c);
    CONNS.lock().unwrap().get_or_insert_default().insert(host.into(), c.clone());
    Ok(c)
}

/// Names from ~/.ssh/config.
#[tauri::command(async)]
pub fn ssh_hosts(app: AppHandle) -> Vec<String> {
    let t = app.path().home_dir().ok().and_then(|h| std::fs::read_to_string(h.join(".ssh\\config")).ok()).unwrap_or_default();
    let mut v: Vec<String> = t.lines().filter_map(|l| l.trim().split_once([' ', '\t', '=']).filter(|x| x.0.eq_ignore_ascii_case("host"))).flat_map(|x| x.1.split_whitespace()).map(|h| h.trim_matches('"').to_string()).filter(|h| !h.contains(['*', '?', '!']) && target(h).is_ok()).collect();
    v.dedup();
    v
}

/// For a terminal on the server, in the folder shown.
pub fn shell(host: &str, dir: &str) -> Res<(PathBuf, String)> {
    let login = "exec \"${SHELL:-/bin/sh}\" -l";
    let place = if matches!(dir, "" | "~") { login.to_string() } else { format!("cd '{}' && {login}", dir.replace('\'', "'\\''")) };
    let words: Vec<String> = ["-t".to_string()].into_iter().chain(target(host)?).chain([place]).map(|w| quoted(&w)).collect();
    Ok((program(), words.join(" ")))
}
/// One argument, as Windows programs take their command line apart.
fn quoted(w: &str) -> String {
    let mut s = String::from("\"");
    let mut slashes = 0;
    for c in w.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                s.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        s.push(c);
    }
    s.extend(std::iter::repeat_n('\\', slashes));
    s.push('"');
    s
}

/* Folders */

#[derive(Serialize)]
pub struct Listed {
    path: String,
    names: Vec<String>,
    sizes: Vec<u64>,
    times: Vec<i64>,
    /// 1 folder, 2 hidden, as for folders on this PC.
    flags: Vec<u8>,
}
fn below(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// An empty path means the home folder.
#[tauri::command(async)]
pub fn ssh_list(window: tauri::Window, host: String, path: String) -> Res<Listed> {
    let c = conn(&window, &host)?;
    let path = if path.is_empty() { c.home.clone() } else { c.real(&path)? };
    let mut l = c.list(&path)?;
    // Links look like what they point to.
    let links: Vec<_> = l.iter().enumerate().filter(|x| x.1 .1.link()).map(|(i, x)| c.send(17, Out::default().s(below(&path, &x.0).as_bytes())).map(|r| (i, r))).collect::<Res<_>>()?;
    for (i, rx) in links {
        if let (105, b) = got(&rx)? {
            l[i].1 = In(&b).attrs().unwrap_or_default();
        }
    }
    let mut r = Listed { path, names: vec![], sizes: vec![], times: vec![], flags: vec![] };
    for (n, a) in l {
        r.flags.push(a.dir() as u8 | if n.starts_with('.') { glide_engine::index::HIDDEN } else { 0 });
        r.sizes.push(if a.dir() { 0 } else { a.size });
        r.times.push(a.time as i64 * 1000);
        r.names.push(n);
    }
    Ok(r)
}

fn plain(name: &str) -> Res<()> {
    if name.is_empty() || name.contains(['/', '\0']) || name == "." || name == ".." { Err("This name can't be used".into()) } else { Ok(()) }
}
/// A name that is still free on the server: "name", "name (2)" and so on.
fn vacant(c: &Conn, dir: &str, name: &str, whole: bool) -> Res<String> {
    let (stem, ext) = name.rsplit_once('.').filter(|x| !x.0.is_empty() && !whole).map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
    for i in 1..1000 {
        let n = if i == 1 { name.to_string() } else { format!("{stem} ({i}){ext}") };
        if c.stat(&below(dir, &n), false)?.is_none() {
            return Ok(n);
        }
    }
    Err("This name is taken".into())
}

#[tauri::command(async)]
pub fn ssh_make(window: tauri::Window, host: String, dir: String, name: String, folder: bool) -> Res<String> {
    plain(&name)?;
    let c = conn(&window, &host)?;
    let name = vacant(&c, &dir, &name, folder)?;
    let p = below(&dir, &name);
    if folder {
        c.act(14, Out::default().s(p.as_bytes()).n(0))?;
    } else {
        // Only if it is not there.
        let h = c.open(&p, 2 | 8 | 32)?;
        c.close(&h)?;
    }
    Ok(name)
}

#[tauri::command(async)]
pub fn ssh_rename(window: tauri::Window, host: String, path: String, name: String) -> Res<()> {
    plain(&name)?;
    let c = conn(&window, &host)?;
    let to = below(path.rsplit_once('/').ok_or("This name can't be used")?.0, &name);
    if c.stat(&to, false)?.is_some() {
        return Err(format!("{name} already exists on the server"));
    }
    c.act(18, Out::default().s(path.as_bytes()).s(to.as_bytes()))
}

/// Which of these names are already in a folder of the server.
#[tauri::command(async)]
pub fn ssh_clash(window: tauri::Window, host: String, dir: String, names: Vec<String>) -> Res<Vec<String>> {
    let c = conn(&window, &host)?;
    let asked: Vec<_> = names.iter().map(|n| c.send(7, Out::default().s(below(&dir, n).as_bytes()))).collect::<Res<_>>()?;
    let mut v = Vec::new();
    for (n, rx) in names.into_iter().zip(asked) {
        if got(&rx)?.0 == 105 {
            v.push(n);
        }
    }
    Ok(v)
}

/* Transfers */

/// Progress counts files and pieces of data together.
const UNIT: u64 = 256 << 10;
fn weight(size: u64) -> u64 {
    1 + size / UNIT
}
/// Counts data in whole units, over many small steps.
struct Meter<'a>(&'a Job, u64, u64);
impl Meter<'_> {
    fn add(&mut self, n: u64, name: &str) -> bool {
        self.1 += n;
        let due = self.1 / UNIT;
        let more = due - self.2;
        self.2 = due;
        if more > 0 { self.0.step(more, name) } else { !self.0.stopping() }
    }
}

struct Piece {
    from: String,
    to: String,
    size: u64,
    time: u32,
}

/// A name from a server as a name Windows can hold. It can never lead out of the folder.
fn local(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let kept = s.trim_end_matches(['.', ' ']).len();
    if kept < s.len() {
        s.truncate(kept);
        s.push('_');
    }
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let port = (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4;
    if port || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        s.insert(0, '_');
    }
    s
}

/// Runs `f` on every piece with a few workers; they share the one connection.
fn spread<T: Sync>(list: &[T], f: impl Fn(&T) + Sync) {
    let next = AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..8.min(list.len()) {
            s.spawn(|| {
                while let Some(x) = list.get(next.fetch_add(1, SeqCst) as usize) {
                    f(x);
                }
            });
        }
    });
}

fn download(c: &Conn, job: &Job, paths: &[String], dest: &Path) -> Vec<PathBuf> {
    let mut made = Vec::new();
    let mut files = Vec::new();
    for p in paths {
        let name = p.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        let a = match c.stat(p, true) {
            Ok(Some(a)) => a,
            Ok(None) => { job.report(Path::new(p), "It is no longer there"); continue }
            Err(e) => { job.report(Path::new(p), &e); continue }
        };
        let name = local(name);
        let to = if a.dir() { tools::free(dest, &name, "") } else { tools::free_like(dest, Path::new(&name)) };
        // Takes the name, so the next one of the same name gets another.
        let took = if a.dir() { std::fs::create_dir(&to) } else { std::fs::File::create_new(&to).map(|_| ()) };
        if let Err(e) = took {
            job.report(&to, &e.to_string());
            continue;
        }
        made.push(to.clone());
        if !a.dir() {
            files.push(Piece { from: p.clone(), to: to.display().to_string(), size: a.size, time: a.time });
            continue;
        }
        let mut dirs = vec![(p.clone(), to)];
        while let Some((from, to)) = dirs.pop() {
            if job.stopping() {
                return made;
            }
            let l = match c.list(&from) {
                Ok(l) => l,
                Err(e) => { job.report(Path::new(&from), &e); continue }
            };
            let mut taken = HashSet::new();
            for (n, a) in l {
                let path = below(&from, &n);
                let mut name = local(&n);
                // Windows takes A and a for the same name.
                while !taken.insert(name.to_lowercase()) {
                    name.insert(0, '_');
                }
                let to = to.join(name);
                let a = if a.link() { c.stat(&path, true).ok().flatten().unwrap_or(a) } else { a };
                if a.link() {
                    job.report(Path::new(&path), "This link points to nothing");
                } else if a.dir() {
                    if c.stat(&path, false).ok().flatten().is_some_and(|x| x.link()) {
                        job.report(Path::new(&path), "Links to folders are left out");
                    } else if let Err(e) = std::fs::create_dir(&to) {
                        job.report(&to, &e.to_string());
                    } else {
                        dirs.push((path, to));
                    }
                } else {
                    files.push(Piece { from: path, to: to.display().to_string(), size: a.size, time: a.time });
                }
            }
        }
    }
    job.expect(files.iter().map(|f| weight(f.size)).sum());
    spread(&files, |f| {
        if job.stopping() {
            return;
        }
        let name = f.from.rsplit('/').next().unwrap_or_default();
        let to = Path::new(&f.to);
        let mut m = Meter(job, 0, 0);
        let mut whole = false;
        let r = std::fs::File::create(to).map_err(|e| e.to_string()).and_then(|o| {
            let mut w = std::io::BufWriter::with_capacity(1 << 20, o);
            let mut on = true;
            c.read(&f.from, f.size, |d| {
                w.write_all(d).map_err(|e| e.to_string())?;
                on = m.add(d.len() as u64, name);
                Ok(on)
            })?;
            let o = w.into_inner().map_err(|e| e.to_string())?;
            let _ = o.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(f.time as u64));
            whole = on;
            Ok(())
        });
        if let Err(e) = &r {
            job.report(Path::new(&f.from), e);
        }
        if r.is_err() || !whole {
            // Half a file is worse than none.
            let _ = std::fs::remove_file(to);
            return;
        }
        job.step(weight(f.size).saturating_sub(m.2), name);
    });
    made.retain(|p| p.exists());
    made
}

/// Copies from the server into a folder here.
#[tauri::command(async)]
pub fn ssh_get(app: AppHandle, window: tauri::Window, host: String, paths: Vec<String>, dest: PathBuf) -> Res<u32> {
    let c = conn(&window, &host)?;
    let (a, to) = (app.clone(), dest.clone());
    let title = format!("Download of {}", named(&paths));
    let job = Job::custom(Op::Archive, 0, move |job| {
        let made = download(&c, job, &paths, &to);
        if !made.is_empty() {
            crate::remember(&a, crate::Undo::Create(made));
        }
    });
    Ok(track(&app, job, title, dest))
}

fn named(paths: &[String]) -> String {
    if let [p] = paths { p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string() } else { format!("{} items", paths.len()) }
}

/// Files opened from a server: the copy here, and where it belongs.
struct Opened {
    host: String,
    path: String,
    is: (u64, SystemTime),
}
static OPENED: Mutex<Option<HashMap<PathBuf, Opened>>> = Mutex::new(None);
fn state_of(p: &Path) -> Option<(u64, SystemTime)> {
    p.metadata().ok().and_then(|m| Some((m.len(), m.modified().ok()?)))
}

/// Fetches files to a temporary place and waits for them. An empty error means it was stopped.
#[tauri::command(async)]
pub fn ssh_take(app: AppHandle, window: tauri::Window, host: String, paths: Vec<String>) -> Res<Vec<PathBuf>> {
    let c = conn(&window, &host)?;
    let dir = std::env::temp_dir().join("Glide servers").join(format!("{}-{}", std::process::id(), COUNT.fetch_add(1, SeqCst)));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    let (ps, d) = (paths.clone(), dir.clone());
    let job = Job::custom(Op::Archive, 0, move |job| {
        let _ = tx.send(download(&c, job, &ps, &d));
    });
    track(&app, job.clone(), named(&paths), dir);
    let made = rx.recv().unwrap_or_default();
    if made.len() < paths.len() || job.stopping() {
        return Err(job.failures(1).into_iter().next().map_or(String::new(), |f| f.1));
    }
    let mut o = OPENED.lock().unwrap();
    for (p, m) in paths.iter().zip(&made) {
        if let Some(is) = state_of(m).filter(|_| m.is_file()) {
            o.get_or_insert_default().insert(m.clone(), Opened { host: host.clone(), path: p.clone(), is });
        }
    }
    Ok(made)
}

/// Opened files that were changed here since: the copy, the server and the path there.
#[tauri::command(async)]
pub fn ssh_edited() -> Vec<(PathBuf, String, String)> {
    let mut o = OPENED.lock().unwrap();
    let mut v = Vec::new();
    for (p, e) in o.iter_mut().flatten() {
        if let Some(is) = state_of(p).filter(|s| *s != e.is) {
            // Asked about once for each change.
            e.is = is;
            v.push((p.clone(), e.host.clone(), e.path.clone()));
        }
    }
    v
}

/// Puts an opened file back where it came from.
#[tauri::command(async)]
pub fn ssh_save(app: AppHandle, window: tauri::Window, file: PathBuf) -> Res<()> {
    let (host, path) = OPENED.lock().unwrap().as_ref().and_then(|o| o.get(&file)).map(|e| (e.host.clone(), e.path.clone())).ok_or("This file did not come from a server")?;
    let c = conn(&window, &host)?;
    // A link stays a link: what it points to is written.
    let path = c.real(&path)?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let job = Job::custom(Op::Archive, weight(size), move |job| {
        if let Err(e) = send(&c, job, &file, &path) {
            job.report(&file, &e);
        }
    });
    track(&app, job.clone(), format!("Upload to {host}"), PathBuf::from("/"));
    job.wait();
    job.failures(1).into_iter().next().map_or(Ok(()), |f| Err(f.1))
}

/// One file to the server. It is written beside its place and then takes it, so
/// a connection that breaks leaves the old one whole.
fn send(c: &Conn, job: &Job, from: &Path, to: &str) -> Res<()> {
    let f = std::fs::File::open(from).map_err(|e| e.to_string())?;
    let m = f.metadata().map_err(|e| e.to_string())?;
    let time = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as u32);
    let name = to.rsplit('/').next().unwrap_or_default();
    let old = c.stat(to, true)?;
    if old.is_some_and(|a| a.dir()) {
        return Err("There is a folder with this name on the server".into());
    }
    let part = format!("{}.glide-{}", to, COUNT.fetch_add(1, SeqCst));
    let mut meter = Meter(job, 0, 0);
    let r = c.write(&part, f, time, old.and_then(|a| a.mode), |n| meter.add(n as u64, name));
    match r {
        Ok(true) => c.replace(&part, to).inspect_err(|_| drop(c.act(13, Out::default().s(part.as_bytes()))))?,
        other => {
            let _ = c.act(13, Out::default().s(part.as_bytes()));
            return other.map(|_| ());
        }
    }
    job.step(weight(m.len()).saturating_sub(meter.2), name);
    Ok(())
}

fn upload(c: &Conn, job: &Job, files: &[PathBuf], dir: &str, replace: bool) {
    let mut list = Vec::new();
    let mut dirs = Vec::new();
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let r = if replace { Ok(name.clone()) } else { vacant(c, dir, &name, f.is_dir()) };
        match r {
            Ok(n) => dirs.push((f.clone(), below(dir, &n))),
            Err(e) => job.report(f, &e),
        }
    }
    while let Some((from, to)) = dirs.pop() {
        if job.stopping() {
            return;
        }
        let Ok(m) = from.symlink_metadata() else { job.report(&from, "It is no longer there"); continue };
        if !m.is_dir() {
            list.push(Piece { from: from.display().to_string(), to, size: from.metadata().map_or(0, |m| m.len()), time: 0 });
        } else if m.file_type().is_symlink() {
            job.report(&from, "Links to folders are left out");
        } else {
            // Already there is fine: the contents are put together.
            if let Err(e) = c.act(14, Out::default().s(to.as_bytes()).n(0)) {
                if !c.stat(&to, true).ok().flatten().is_some_and(|a| a.dir()) {
                    job.report(Path::new(&to), &e);
                    continue;
                }
            }
            match std::fs::read_dir(&from) {
                Ok(l) => dirs.extend(l.flatten().map(|e| (e.path(), below(&to, &e.file_name().to_string_lossy())))),
                Err(e) => job.report(&from, &e.to_string()),
            }
        }
    }
    job.expect(list.iter().map(|f| weight(f.size)).sum());
    spread(&list, |f| {
        if !job.stopping() {
            if let Err(e) = send(c, job, Path::new(&f.from), &f.to) {
                job.report(Path::new(&f.from), &e);
            }
        }
    });
}

/// Copies files from here to a folder of the server.
#[tauri::command(async)]
pub fn ssh_put(app: AppHandle, window: tauri::Window, host: String, files: Vec<PathBuf>, dir: String, replace: bool) -> Res<u32> {
    let c = conn(&window, &host)?;
    let title = format!("Upload of {}", named(&files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>()));
    let place = PathBuf::from(&dir);
    let job = Job::custom(Op::Archive, 0, move |job| upload(&c, job, &files, &dir, replace));
    Ok(track(&app, job, title, place))
}

fn wipe(c: &Conn, job: &Job, p: &str) -> bool {
    if job.stopping() {
        return false;
    }
    let r = (|| {
        // A link is removed, not what it points to.
        let a = c.stat(p, false)?.ok_or("It is no longer there")?;
        if !a.dir() {
            return c.act(13, Out::default().s(p.as_bytes()));
        }
        let mut all = true;
        let l = c.list(p)?;
        // Files in one go, without waiting for each.
        for part in l.iter().filter(|x| !x.1.dir()).collect::<Vec<_>>().chunks(AHEAD) {
            if job.stopping() {
                return Ok(());
            }
            let sent: Vec<_> = part.iter().map(|x| c.send(13, Out::default().s(below(p, &x.0).as_bytes()))).collect::<Res<_>>()?;
            for (x, rx) in part.iter().zip(sent) {
                if let Err(e) = done(got(&rx)?) {
                    all = false;
                    job.report(Path::new(&below(p, &x.0)), &e);
                }
            }
        }
        for x in l.iter().filter(|x| x.1.dir()) {
            all &= wipe(c, job, &below(p, &x.0));
        }
        if all { c.act(15, Out::default().s(p.as_bytes())) } else { Ok(()) }
    })();
    if let Err(e) = &r {
        job.report(Path::new(p), e);
    }
    r.is_ok() && !job.stopping()
}

/// Deletes for good; servers have no Recycle Bin.
#[tauri::command(async)]
pub fn ssh_delete(app: AppHandle, window: tauri::Window, host: String, paths: Vec<String>) -> Res<u32> {
    if paths.iter().any(|p| p.trim_matches('/').is_empty()) {
        return Err("The whole server can't be deleted".into());
    }
    let c = conn(&window, &host)?;
    let title = format!("Removal of {}", named(&paths));
    let job = Job::custom(Op::Archive, paths.len() as u64, move |job| {
        for p in &paths {
            wipe(&c, job, p);
            job.step(1, p);
        }
    });
    Ok(track(&app, job, title, PathBuf::from("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_addresses_apart() {
        let t = |s: &str| target(s).map(|v| v.join(" "));
        assert_eq!(t("me@example.com:2222").unwrap(), "-p 2222 -l me -- example.com");
        assert_eq!(t("[fe80::1]:22").unwrap(), "-p 22 -- fe80::1");
        assert_eq!(t("box").unwrap(), "-- box");
        for bad in ["-oProxyCommand=calc", "a b", "me@-x", "-l@host", "host:99999", "", "x;y", "me@"] {
            assert!(target(bad).is_err(), "{bad}");
        }
        assert_eq!(quoted(r#"a "b\" c\"#), r#""a \"b\\\" c\\""#);
    }

    #[test]
    fn names_stay_in_their_folder() {
        for (a, b) in [("..", "_"), ("a/b", "a_b"), ("..\\..\\x", ".._.._x"), ("con.txt", "_con.txt"), ("COM1", "_COM1"), ("a:b", "a_b"), ("end. ", "end_"), ("fine name.txt", "fine name.txt"), ("اردو", "اردو")] {
            assert_eq!(local(a), b);
        }
    }

    /// Talks to a real SFTP server program, without a network, where there is one.
    #[test]
    fn copies_there_and_back() {
        let server = Path::new("C:\\Program Files\\Git\\usr\\lib\\ssh\\sftp-server.exe");
        if !server.exists() {
            return;
        }
        let d = std::env::temp_dir().join(format!("glide-ssh-{}", std::process::id()));
        std::fs::create_dir_all(d.join("from\\sub\\deep")).unwrap();
        std::fs::create_dir_all(d.join("back")).unwrap();
        let big: Vec<u8> = (0..20_000_003u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        std::fs::write(d.join("from\\big.bin"), &big).unwrap();
        std::fs::write(d.join("from\\empty"), "").unwrap();
        for i in 0..300 {
            std::fs::write(d.join(format!("from\\sub\\deep\\{i}.txt")), format!("file {i}")).unwrap();
        }
        let child = Command::new(server).current_dir(&d).stdin(Stdio::piped()).stdout(Stdio::piped()).creation_flags(NO_WINDOW).spawn().unwrap();
        let c = Arc::new(Conn::new(child).unwrap());
        let root = c.home.clone();
        let run = |f: Box<dyn FnOnce(&Conn, &Job) + Send>| {
            let c = c.clone();
            let j = Job::custom(Op::Archive, 0, move |j| f(&c, j));
            j.wait();
            assert_eq!(j.failures(5), vec![]);
            let s = j.snapshot();
            assert_eq!(s.done_files, s.total_files);
        };
        let (from, up) = (d.join("from"), below(&root, "there"));
        c.act(14, Out::default().s(up.as_bytes()).n(0)).unwrap();
        let (f, u) = (from.clone(), up.clone());
        let t = std::time::Instant::now();
        run(Box::new(move |c, j| upload(c, j, &[f], &u, false)));
        println!("up {:?}", t.elapsed());
        assert_eq!(c.list(&format!("{up}/from/sub/deep")).unwrap().len(), 300);
        let (b, p, t) = (d.join("back"), format!("{up}/from"), std::time::Instant::now());
        run(Box::new(move |c, j| assert_eq!(download(c, j, &[p.clone(), p], &b).len(), 2)));
        println!("down twice {:?}", t.elapsed());
        for n in ["from", "from (2)"] {
            assert!(std::fs::read(d.join("back").join(n).join("big.bin")).unwrap() == big);
            assert_eq!(std::fs::read(d.join("back").join(n).join("empty")).unwrap(), b"");
            assert_eq!(std::fs::read_to_string(d.join("back").join(n).join("sub\\deep\\299.txt")).unwrap(), "file 299");
        }
        let time = |p: &Path| p.metadata().unwrap().modified().unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(time(&from.join("big.bin")), time(&d.join("back\\from\\big.bin")));

        // Writing over a file, and no half files left behind.
        std::fs::write(d.join("new.txt"), "newer").unwrap();
        let (n, to) = (d.join("new.txt"), format!("{up}/from/empty"));
        run(Box::new(move |c, j| { j.expect(1); send(c, j, &n, &to).unwrap() }));
        assert_eq!(std::fs::read_to_string(d.join("there\\from\\empty")).unwrap(), "newer");
        assert_eq!(c.list(&format!("{up}/from")).unwrap().len(), 3);
        assert_eq!(vacant(&c, &up, "from", true).unwrap(), "from (2)");

        let u = up.clone();
        run(Box::new(move |c, j| { j.expect(1); assert!(wipe(c, j, &u)); j.step(1, ""); }));
        assert!(!d.join("there").exists() && from.join("big.bin").exists());
        c.child.lock().unwrap().kill().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!c.alive() && c.list("/").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
