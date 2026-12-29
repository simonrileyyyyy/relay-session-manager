//! The keeper: a small process of its own that holds the terminals, so Relay can restart (an update) while
//! the agents work on. Relay talks to it over 127.0.0.1; a key in a file only the user can read lets it in.
//!
//! A connection is about one terminal. Frames: a letter, the length (u32, little end first), the content.
//!   to the keeper   A what is wanted (json, with the key), I typed, R size, K kill, M Relay's notes on the session
//!   to Relay        H answer to A (json), P output Relay had seen before, O output, X it ended (json)
//! An older keeper serves a newer Relay for as long as its sessions run: letters may be added, not changed.
use super::{kill_tree, spawn_direct, Env, Spawned};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use portable_pty::{ChildKiller, MasterPty, PtySize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How much output is kept for a Relay that comes back.
const RING: usize = super::MAX_BUFFER_SIZE;
/// Nobody came back for a session: it is stopped, so it does not work on unseen.
const ALONE: Duration = Duration::from_secs(10 * 60);
const FRAME_MAX: usize = 16 * 1024 * 1024;

fn put(s: &mut impl Write, kind: u8, body: &[u8]) -> io::Result<()> {
    let mut f = Vec::with_capacity(body.len() + 5);
    f.push(kind);
    f.extend_from_slice(&(body.len() as u32).to_le_bytes());
    f.extend_from_slice(body);
    s.write_all(&f)
}
fn head(s: &mut impl Read) -> io::Result<(u8, usize)> {
    let mut h = [0u8; 5];
    s.read_exact(&mut h)?;
    let n = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if n > FRAME_MAX { return Err(io::ErrorKind::InvalidData.into()); }
    Ok((h[0], n))
}
fn take(s: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let (k, n) = head(s)?;
    let mut b = vec![0u8; n];
    s.read_exact(&mut b)?;
    Ok((k, b))
}
fn size_of(b: &[u8]) -> Option<(u16, u16)> { let b: [u8; 4] = b.try_into().ok()?; Some((u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]))) }
fn text<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }

// ---------------------------------------------------------------------------
// The keeper's side

/// The newest output, and how much there was in all.
#[derive(Default)]
struct Ring { bytes: VecDeque<u8>, total: u64 }
impl Ring {
    fn add(&mut self, b: &[u8]) {
        self.bytes.extend(b);
        self.total += b.len() as u64;
        let over = self.bytes.len().saturating_sub(RING);
        self.bytes.drain(..over);
    }
    /// What Relay had seen, and what came since.
    fn split(&self, seen: u64) -> (Vec<u8>, Vec<u8>) {
        let from = self.total - self.bytes.len() as u64;
        let at = (seen.clamp(from, self.total) - from) as usize;
        let mut old: Vec<u8> = self.bytes.range(..at).copied().collect();
        // cut off somewhere: from the next whole line on
        if from > 0 { let n = old.iter().position(|b| *b == b'\n').map_or(old.len(), |i| i + 1); old.drain(..n); }
        (old, self.bytes.range(at..).copied().collect())
    }
}
struct Now { ring: Ring, notes: Value, size: (u16, u16), client: Option<(u64, TcpStream)>, ended: Option<Value>, unwanted: bool, alone: Instant }
struct Kept {
    pid: Option<u32>,
    now: Mutex<Now>,
    input: Mutex<Option<Box<dyn Write + Send>>>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}
impl Kept {
    fn kill(&self) {
        if let Some(p) = self.pid { kill_tree(p); }
        let _ = self.killer.lock().kill();
    }
}
#[derive(Default)]
pub(crate) struct Keeper { key: String, all: Mutex<HashMap<String, Arc<Kept>>>, talking: AtomicUsize, turn: AtomicUsize }

impl Keeper {
    pub(crate) fn new(key: String) -> Arc<Self> { Arc::new(Self { key, ..Default::default() }) }
    pub(crate) fn serve(self: &Arc<Self>, l: TcpListener) {
        for c in l.incoming().flatten() {
            let me = self.clone();
            me.talking.fetch_add(1, Ordering::SeqCst);
            let _ = std::thread::Builder::new().name("keep-talk".into()).spawn(move || {
                let _ = me.talk(c);
                me.talking.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }
    fn talk(self: &Arc<Self>, mut c: TcpStream) -> io::Result<()> {
        let _ = c.set_nodelay(true);
        c.set_read_timeout(Some(Duration::from_secs(10)))?;
        let (k, b) = take(&mut c)?;
        let q: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        if k != b'A' || self.key.is_empty() || text(&q, "key") != self.key { return Ok(()); }
        c.set_read_timeout(None)?;
        let id = text(&q, "id").to_string();
        let turn = self.turn.fetch_add(1, Ordering::SeqCst) as u64;
        let kept = match text(&q, "op") {
            "list" => {
                let ids: Vec<String> = self.all.lock().iter().filter(|(_, k)| k.now.lock().client.is_none()).map(|(i, _)| i.clone()).collect();
                // held by a Relay that is closing to restart: free in a moment
                let leaving = self.all.lock().values().filter(|k| { let n = k.now.lock(); n.client.is_some() && n.notes["stay"] == true }).count();
                return put(&mut c, b'H', json!({ "ok": true, "ids": ids, "leaving": leaving }).to_string().as_bytes());
            }
            "open" => match self.open(&id, &q, turn, &c) { Ok(k) => k, Err(e) => return put(&mut c, b'H', json!({ "ok": false, "error": e }).to_string().as_bytes()) },
            "attach" => {
                let found = self.all.lock().get(&id).cloned();
                let Some(k) = found else { return put(&mut c, b'H', br#"{"ok":false,"error":"gone"}"#) };
                let mut n = k.now.lock();
                if n.client.is_some() { return put(&mut c, b'H', br#"{"ok":false,"error":"in use"}"#); }
                put(&mut c, b'H', json!({ "ok": true, "pid": k.pid, "notes": n.notes, "cols": n.size.0, "rows": n.size.1 }).to_string().as_bytes())?;
                let (old, new) = n.ring.split(n.notes["seen"].as_u64().unwrap_or(0));
                put(&mut c, b'P', &old)?;
                if !new.is_empty() { put(&mut c, b'O', &new)?; }
                let over = n.ended.is_some();
                if let Some(e) = &n.ended { put(&mut c, b'X', e.to_string().as_bytes())?; }
                n.client = Some((turn, c.try_clone()?));
                drop(n);
                if over { self.all.lock().remove(&id); }
                k
            }
            _ => return put(&mut c, b'H', br#"{"ok":false,"error":"unknown"}"#),
        };
        while let Ok((what, b)) = take(&mut c) {
            match what {
                b'I' => if let Some(w) = kept.input.lock().as_mut() { let _ = w.write_all(&b).and_then(|_| w.flush()); },
                b'R' => if let Some((cols, rows)) = size_of(&b) {
                    kept.now.lock().size = (cols, rows);
                    if let Some(m) = kept.master.lock().as_ref() { let _ = m.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }); }
                },
                b'K' => { kept.now.lock().unwanted = true; let k = kept.clone(); std::thread::spawn(move || k.kill()); }
                b'M' => if let Ok(v) = serde_json::from_slice(&b) { kept.now.lock().notes = v; },
                _ => {}
            }
        }
        let mut n = kept.now.lock();
        if n.client.as_ref().is_some_and(|x| x.0 == turn) { n.client = None; n.alone = Instant::now(); }
        Ok(())
    }
    fn open(self: &Arc<Self>, id: &str, q: &Value, turn: u64, c: &TcpStream) -> Result<Arc<Kept>, String> {
        if self.all.lock().contains_key(id) { return Err("already open".into()); }
        let args: Vec<String> = q["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
        let mut env = Env::default();
        for e in q["env"].as_array().into_iter().flatten() { if let (Some(k), Some(v)) = (e[0].as_str(), e[1].as_str()) { env.set(k, v); } }
        let size = (q["cols"].as_u64().unwrap_or(120) as u16, q["rows"].as_u64().unwrap_or(30) as u16);
        let (master, mut child, mut reader, writer) = spawn_direct(text(q, "program"), &args, text(q, "cwd"), &env, size.0, size.1)?;
        let pid = child.process_id();
        let c = c.try_clone().map_err(|e| e.to_string())?;
        let k = Arc::new(Kept {
            pid,
            killer: Mutex::new(child.clone_killer()),
            now: Mutex::new(Now { ring: Ring::default(), notes: Value::Null, size, client: Some((turn, c)), ended: None, unwanted: false, alone: Instant::now() }),
            input: Mutex::new(Some(writer)),
            master: Mutex::new(Some(master)),
        });
        {
            let mut all = self.all.lock();
            if all.contains_key(id) { drop(all); k.kill(); return Err("already open".into()); }
            all.insert(id.into(), k.clone());
        }
        let told = k.now.lock().client.as_mut().is_some_and(|c| put(&mut c.1, b'H', json!({ "ok": true, "pid": pid }).to_string().as_bytes()).is_ok());
        if !told { self.all.lock().remove(id); k.kill(); return Err("Relay is gone".into()); }
        let (done_tx, done) = channel::<()>();
        let k2 = k.clone();
        std::thread::Builder::new().name("keep-read".into()).spawn(move || {
            let out = |b: &[u8]| {
                let mut n = k2.now.lock();
                n.ring.add(b);
                if n.client.as_mut().is_some_and(|c| put(&mut c.1, b'O', b).is_err()) { n.client = None; n.alone = Instant::now(); }
            };
            let mut b = vec![0u8; 64 * 1024];
            // the console asks where the cursor is before it starts anything: a new screen, so at 1;1
            if cfg!(windows) {
                let mut e: Vec<u8> = vec![];
                while e.len() <= 256 {
                    match reader.read(&mut b) { Ok(n) if n > 0 => e.extend_from_slice(&b[..n]), _ => break }
                    if let Some(i) = e.windows(4).position(|w| w == b"\x1b[6n") {
                        e.drain(i..i + 4);
                        if let Some(w) = k2.input.lock().as_mut() { let _ = w.write_all(b"\x1b[1;1R").and_then(|_| w.flush()); }
                        break;
                    }
                }
                if !e.is_empty() { out(&e); }
            }
            loop {
                match reader.read(&mut b) { Ok(0) => break, Ok(n) => out(&b[..n]), Err(e) if e.kind() == io::ErrorKind::Interrupted => {} Err(_) => break }
            }
            let _ = done_tx.send(());
        }).map_err(|e| e.to_string())?;
        let (k2, me, id) = (k.clone(), self.clone(), id.to_string());
        std::thread::Builder::new().name("keep-wait".into()).spawn(move || {
            let end = match child.wait() { Ok(s) => json!({ "code": s.exit_code(), "signal": s.signal() }), Err(_) => json!({ "code": 1 }) };
            // the console holds the output open until it is closed; what it still had comes first
            let m = k2.master.lock().take();
            drop(m);
            let _ = done.recv_timeout(Duration::from_secs(2));
            k2.input.lock().take();
            // off the list before Relay hears of it: it may start the same session again at once
            me.all.lock().remove(&id);
            let mut n = k2.now.lock();
            let told = n.client.as_mut().is_some_and(|c| put(&mut c.1, b'X', end.to_string().as_bytes()).is_ok());
            n.ended = Some(end);
            // stopped by Relay, which closed right after: nothing to come back for
            let keep = !told && !n.unwanted;
            drop(n);
            if keep { me.all.lock().insert(id, k2.clone()); }
        }).map_err(|e| e.to_string())?;
        Ok(k)
    }
    /// Stops what nobody came back for. Says whether there is anything left to do.
    fn tidy(&self, alone: Duration) -> bool {
        let old: Vec<(String, Arc<Kept>)> = self.all.lock().iter().filter(|(_, k)| { let n = k.now.lock(); n.client.is_none() && n.alone.elapsed() > alone }).map(|(i, k)| (i.clone(), k.clone())).collect();
        for (id, k) in old { log::info!("[keep] {id}: nobody came back, stopped"); k.kill(); self.all.lock().remove(&id); }
        !self.all.lock().is_empty() || self.talking.load(Ordering::SeqCst) > 0
    }
}

fn dir() -> PathBuf { crate::util::data_dir().join("keep") }
/// `relay --keep <build>`: this process is the keeper.
pub fn run(build: &str) {
    // on its own, so closing what started Relay does not close the terminals
    #[cfg(unix)]
    unsafe { libc::setsid(); }
    let Ok(l) = TcpListener::bind("127.0.0.1:0") else { return };
    let Ok(port) = l.local_addr().map(|a| a.port()) else { return };
    let key = uuid::Uuid::new_v4().simple().to_string();
    let file = dir().join(format!("{}.json", std::process::id()));
    let note = json!({ "port": port, "key": key, "pid": std::process::id(), "build": build }).to_string();
    let part = file.with_extension("part");
    if super::mcp::write_private(&part, &note).and_then(|_| std::fs::rename(&part, &file)).is_err() { return; }
    log::info!("[keep] keeper {} on port {port}", std::process::id());
    let k = Keeper::new(key);
    let k2 = k.clone();
    std::thread::spawn(move || k2.serve(l));
    let mut idle = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if k.tidy(ALONE) { idle = Instant::now(); }
        if idle.elapsed() > Duration::from_secs(60) { let _ = std::fs::remove_file(&file); return; }
    }
}

// ---------------------------------------------------------------------------
// Relay's side

/// Which program this is: a new version starts a keeper of its own for new sessions.
fn build() -> String {
    static B: Lazy<String> = Lazy::new(|| {
        let m = std::fs::metadata(crate::m_updater::program()).ok();
        let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        format!("{}-{:x}-{t:x}", env!("CARGO_PKG_VERSION"), m.map_or(0, |m| m.len()))
    });
    B.clone()
}
#[derive(Clone)]
struct Place { port: u16, key: String, build: String, file: PathBuf }
fn places() -> Vec<Place> {
    std::fs::read_dir(dir()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).filter_map(|file| {
        let v: Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        // the PC was restarted: another program may have its port by now
        if !crate::ui::relay_runs(v["pid"].as_u64().unwrap_or(0) as u32) { let _ = std::fs::remove_file(&file); return None; }
        Some(Place { port: v["port"].as_u64()? as u16, key: text(&v, "key").into(), build: text(&v, "build").into(), file })
    }).collect()
}
/// A program Relay starts must not get hold of the connection: it would stay open after Relay is gone.
#[cfg(windows)]
fn alone(s: &TcpStream) {
    use std::os::windows::io::AsRawSocket;
    unsafe { windows_sys::Win32::Foundation::SetHandleInformation(s.as_raw_socket() as _, 1, 0); }
}
#[cfg(not(windows))]
fn alone(_: &TcpStream) {}
fn call(p: &Place, mut q: Value) -> io::Result<(TcpStream, Value)> {
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], p.port).into(), Duration::from_secs(3))?;
    s.set_nodelay(true)?;
    alone(&s);
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    q["key"] = json!(p.key);
    put(&mut s, b'A', q.to_string().as_bytes())?;
    let (k, b) = take(&mut s)?;
    if k != b'H' { return Err(io::ErrorKind::InvalidData.into()); }
    s.set_read_timeout(None)?;
    Ok((s, serde_json::from_slice(&b)?))
}
/// The program the keeper runs from. A copy where an update has to replace the file (Windows) or where it goes
/// away with Relay (an AppImage).
fn program() -> io::Result<PathBuf> {
    let exe = crate::m_updater::program().clone();
    if cfg!(target_os = "macos") || cfg!(all(unix, not(target_os = "macos"))) && std::env::var_os("APPIMAGE").is_none() { return Ok(exe); }
    let home = dir().join(build());
    let to = home.join("bin").join(if cfg!(windows) { "relay-keep.exe" } else { "relay-keep" });
    let here = exe.parent().unwrap_or(Path::new("."));
    if !to.exists() {
        // what older versions left, unless it still runs
        for e in std::fs::read_dir(dir()).into_iter().flatten().flatten().filter(|e| e.path().is_dir() && !places().iter().any(|p| e.file_name().to_string_lossy() == p.build)) { let _ = std::fs::remove_dir_all(e.path()); }
        std::fs::create_dir_all(home.join("bin"))?;
        for f in ["conpty.dll", "OpenConsole.exe"] { if here.join(f).is_file() { std::fs::copy(here.join(f), home.join("bin").join(f))?; } }
        // an AppImage brings libraries along, found beside the program
        if let Some(lib) = here.parent().map(|p| p.join("lib")).filter(|l| cfg!(unix) && l.is_dir()) {
            std::fs::create_dir_all(home.join("lib"))?;
            for e in std::fs::read_dir(lib)?.flatten().filter(|e| e.path().is_file()) { std::fs::copy(e.path(), home.join("lib").join(e.file_name()))?; }
        }
        let part = to.with_extension("part");
        std::fs::copy(&exe, &part)?;
        std::fs::rename(&part, &to)?;
    }
    Ok(to)
}
/// The keeper for new sessions; starts one if there is none of this version.
fn keeper() -> Option<Place> { place_now(true) }
/// Makes the program's copy ahead of the first session.
pub(crate) fn prepare() { build(); if !cfg!(test) { place_now(false); } }
fn place_now(start: bool) -> Option<Place> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    let find = || places().into_iter().filter(|p| p.build == build()).find(|p| match call(p, json!({ "op": "list" })) { Ok(_) => true, Err(_) => { let _ = std::fs::remove_file(&p.file); false } });
    if let Some(p) = find() { return Some(p); }
    let _ = std::fs::create_dir_all(dir());
    let exe = program().map_err(|e| log::warn!("[keep] no program: {e}")).ok()?;
    if !start { return None; }
    let id = crate::util::spawn_alone(&exe, &["--keep", &build()]).map_err(|e| log::warn!("[keep] did not start: {e}")).ok()?;
    let file = dir().join(format!("{id}.json"));
    for _ in 0..200 {
        if file.exists() { return find(); }
        std::thread::sleep(Duration::from_millis(25));
    }
    log::warn!("[keep] the keeper did not come up");
    None
}

/// The way to a terminal in the keeper.
#[derive(Clone)]
pub(crate) struct Link(Arc<Mutex<TcpStream>>);
impl Link {
    fn say(&self, kind: u8, b: &[u8]) -> io::Result<()> { put(&mut *self.0.lock(), kind, b) }
    pub fn resize(&self, cols: u16, rows: u16) -> bool { let (c, r) = (cols.to_le_bytes(), rows.to_le_bytes()); self.say(b'R', &[c[0], c[1], r[0], r[1]]).is_ok() }
    pub fn kill(&self) { let _ = self.say(b'K', &[]); }
    /// Lets go of it; it runs on.
    pub fn leave(&self) { let _ = self.0.lock().shutdown(Shutdown::Both); }
    pub fn note(&self, v: &Value) { let _ = self.say(b'M', v.to_string().as_bytes()); }
}
impl Write for Link {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { for part in b.chunks(1 << 20) { self.say(b'I', part)?; } Ok(b.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
struct Output { s: TcpStream, left: usize, end: Option<Sender<(i64, Option<String>)>> }
impl Output {
    fn over(&mut self, code: i64, signal: Option<String>) -> io::Result<usize> {
        let _ = self.s.shutdown(Shutdown::Both);
        if let Some(e) = self.end.take() { let _ = e.send((code, signal)); }
        Ok(0)
    }
}
impl Read for Output {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        while self.left == 0 {
            if self.end.is_none() { return Ok(0); }
            match head(&mut self.s) {
                Ok((b'O', n)) => self.left = n,
                Ok((k, n)) => {
                    let mut v = vec![0u8; n];
                    if self.s.read_exact(&mut v).is_err() { return self.over(1, None); }
                    if k == b'X' { let v: Value = serde_json::from_slice(&v).unwrap_or(Value::Null); return self.over(v["code"].as_i64().unwrap_or(1), v["signal"].as_str().map(String::from)); }
                }
                Err(_) => return self.over(1, None),
            }
        }
        let n = b.len().min(self.left);
        match self.s.read(&mut b[..n]) { Ok(n) if n > 0 => { self.left -= n; Ok(n) } _ => self.over(1, None) }
    }
}
fn spawned(s: TcpStream, pid: Option<u32>, size: (u16, u16)) -> io::Result<Spawned> {
    let (end, wait): (_, Receiver<(i64, Option<String>)>) = channel();
    let s2 = s.try_clone()?;
    alone(&s2);
    let link = Link(Arc::new(Mutex::new(s2)));
    Ok(Spawned { way: super::Way::Kept(link.clone(), Mutex::new(size)), pid, wait: Box::new(move || wait.recv().unwrap_or((1, None))), killer: { let l = link.clone(); Box::new(move || l.kill()) }, reader: Box::new(Output { s, left: 0, end: Some(end) }), writer: Box::new(link), asks: false })
}
fn open_at(p: &Place, id: &str, program: &str, args: &[String], cwd: &str, env: &Env, cols: u16, rows: u16) -> io::Result<Result<Spawned, String>> {
    let env: Vec<Value> = env.0.iter().map(|(k, v)| json!([k, v])).collect();
    let (s, h) = call(p, json!({ "op": "open", "id": id, "program": program, "args": args, "cwd": cwd, "env": env, "cols": cols, "rows": rows }))?;
    if h["ok"] != true { return Ok(Err(text(&h, "error").to_string())); }
    Ok(Ok(spawned(s, h["pid"].as_u64().map(|p| p as u32), (cols, rows))?))
}
/// Whether a keeper has this session, with or without a Relay that shows it.
fn has(p: &Place, id: &str) -> bool { call(p, json!({ "op": "attach", "id": id })).is_ok_and(|(_, h)| h["ok"] == true || h["error"] == "in use") }
/// Starts a terminal in the keeper. `None`: there is no keeper, so it has to live in Relay itself.
pub(crate) fn open(id: &str, program: &str, args: &[String], cwd: &str, env: &Env, cols: u16, rows: u16) -> Option<Result<Spawned, String>> {
    if cfg!(test) || std::env::var_os("RELAY_NO_KEEPER").is_some() { return None; }
    // the keeper of an older version may have it still: never the same session twice
    if places().iter().any(|p| p.build != build() && has(p, id)) { return Some(Err("already open".into())); }
    // a second try: it may just have gone, having had nothing to do
    for _ in 0..2 {
        match open_at(&keeper()?, id, program, args, cwd, env, cols, rows) { Ok(r) => return Some(r), Err(e) => log::warn!("[keep] {id}: {e}") }
    }
    None
}
pub(crate) struct Back { pub id: String, pub notes: Value, pub old: Vec<u8>, pub sp: Spawned }
fn back_at(p: &Place) -> io::Result<Vec<Back>> {
    let mut l = call(p, json!({ "op": "list" }))?.1;
    for _ in 0..100 {
        if l["leaving"].as_u64().unwrap_or(0) == 0 { break; }
        std::thread::sleep(Duration::from_millis(50));
        l = call(p, json!({ "op": "list" }))?.1;
    }
    let mut v = vec![];
    for id in l["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        let r = (|| -> io::Result<Option<Back>> {
            let (mut s, h) = call(p, json!({ "op": "attach", "id": id }))?;
            if h["ok"] != true { return Ok(None); }
            let (_, old) = take(&mut s)?;
            let size = (h["cols"].as_u64().unwrap_or(120) as u16, h["rows"].as_u64().unwrap_or(30) as u16);
            Ok(Some(Back { id: id.into(), notes: h["notes"].clone(), old, sp: spawned(s, h["pid"].as_u64().map(|p| p as u32), size)? }))
        })();
        match r { Ok(Some(b)) => v.push(b), Ok(None) => {} Err(e) => log::warn!("[keep] {id}: {e}") }
    }
    Ok(v)
}
/// The terminals that ran on while Relay was away.
pub(crate) fn back() -> Vec<Back> {
    places().iter().flat_map(|p| back_at(p).unwrap_or_else(|_| { let _ = std::fs::remove_file(&p.file); vec![] })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m_terminal::terminal_env;
    fn wait(what: impl Fn() -> bool) -> bool { for _ in 0..300 { if what() { return true; } std::thread::sleep(Duration::from_millis(50)); } false }
    fn place(k: &Arc<Keeper>) -> Place {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let k2 = k.clone();
        std::thread::spawn(move || k2.serve(l));
        Place { port, key: k.key.clone(), build: String::new(), file: PathBuf::from("none") }
    }
    /// Reads on in the background; what came so far is in the string.
    fn listen(mut r: Box<dyn Read + Send>) -> Arc<Mutex<String>> {
        let t = Arc::new(Mutex::new(String::new()));
        let t2 = t.clone();
        std::thread::spawn(move || { let mut b = [0u8; 4096]; while let Ok(n) = r.read(&mut b) { if n == 0 { break; } t2.lock().push_str(&String::from_utf8_lossy(&b[..n])); } });
        t
    }
    fn shell() -> (&'static str, Vec<String>) { if cfg!(windows) { ("cmd.exe", vec!["/Q".into()]) } else { ("/bin/sh", vec![]) } }

    #[test]
    fn output_is_split_where_relay_left() {
        let mut r = Ring::default();
        r.add(b"one\ntwo\n");
        assert_eq!(r.split(4), (b"one\n".to_vec(), b"two\n".to_vec()));
        assert_eq!(r.split(99), (b"one\ntwo\n".to_vec(), vec![]));
        for _ in 0..RING / 8 { r.add(b"1234567\n"); }
        r.add(b"abc");
        assert_eq!((r.bytes.len(), r.total), (RING, 8 + RING as u64 + 3));
        let (old, new) = r.split(r.total - 3);
        assert!(old.starts_with(b"1234567\n") && new == b"abc");
        // it was away for longer than what is kept
        assert_eq!(r.split(0).0.len(), 0);
        assert_eq!(r.split(0).1.len(), RING);
    }
    #[test]
    fn a_session_outlives_relay() {
        let k = Keeper::new("secret".into());
        let p = place(&k);
        let (prog, args) = shell();
        let tmp = std::env::temp_dir().to_string_lossy().into_owned();
        // a wrong key gets nothing
        assert!(call(&Place { key: "no".into(), ..p.clone() }, json!({ "op": "list" })).is_err());
        let mut a = open_at(&p, "s1", prog, &args, &tmp, &terminal_env(&[]), 90, 30).unwrap().unwrap();
        assert!(open_at(&p, "s1", prog, &args, &tmp, &terminal_env(&[]), 90, 30).unwrap().is_err(), "twice");
        let pid = a.pid;
        let seen = listen(a.reader);
        a.writer.write_all(b"echo before-1\r").unwrap();
        assert!(wait(|| seen.lock().matches("before-1").count() >= 2 || seen.lock().contains("before-1\r\n")), "{}", seen.lock());
        // in use: nobody else gets it
        assert!(back_at(&p).unwrap().is_empty());
        assert!(has(&p, "s1") && !has(&p, "s2"));
        let super::super::Way::Kept(link, _) = &a.way else { panic!() };
        link.note(&json!({ "seen": seen.lock().len(), "name": "x", "stay": true }));
        // something goes on while Relay is away
        a.writer.write_all(if cfg!(windows) { b"ping -n 2 127.0.0.1 >nul & echo while-away-2\r" } else { b"sleep 1; echo while-away-2\r" }).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        // the next Relay asks before this one is quite gone
        let l2 = link.clone();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(400)); let _ = l2.0.lock().shutdown(Shutdown::Both); });
        drop(a.writer);
        let mut b = back_at(&p).unwrap();
        assert_eq!(b.len(), 1);
        let mut b = b.remove(0);
        assert_eq!((b.id.as_str(), b.sp.pid, &b.notes["name"]), ("s1", pid, &json!("x")));
        assert!(String::from_utf8_lossy(&b.old).contains("before-1"));
        let again = listen(b.sp.reader);
        assert!(wait(|| again.lock().contains("while-away-2")), "{}", again.lock());
        assert!(!again.lock().contains("before-1\r\n"), "seen twice");
        b.sp.writer.write_all(b"exit 3\r").unwrap();
        assert_eq!((b.sp.wait)().0, 3);
        assert!(wait(|| k.all.lock().is_empty()));
    }
    #[test]
    fn ends_while_nobody_looks() {
        let k = Keeper::new("k".into());
        let p = place(&k);
        let tmp = std::env::temp_dir().to_string_lossy().into_owned();
        let (prog, args) = shell();
        let gone = |id: &str| {
            let a = open_at(&p, id, prog, &args, &tmp, &terminal_env(&[]), 80, 24).unwrap().unwrap();
            let super::super::Way::Kept(link, _) = &a.way else { panic!() };
            if id == "e1" { let _ = link.clone().write_all(if cfg!(windows) { b"ping -n 2 127.0.0.1 >nul & exit 5\r" } else { b"sleep 1; exit 5\r" }); }
            std::thread::sleep(Duration::from_millis(300));
            let _ = link.0.lock().shutdown(Shutdown::Both);
            let k3 = k.clone();
            let i = id.to_string();
            assert!(wait(move || k3.all.lock()[&i].now.lock().client.is_none()));
        };
        gone("e1");
        assert!(wait(|| k.all.lock()["e1"].now.lock().ended.is_some()));
        let b = back_at(&p).unwrap().remove(0);
        let _all = listen(b.sp.reader);
        assert_eq!((b.sp.wait)().0, 5);
        // left alone for too long: stopped
        gone("e2");
        let pid = k.all.lock()["e2"].pid.unwrap();
        assert!(k.tidy(Duration::from_secs(60)));
        assert!(k.all.lock().contains_key("e2"));
        k.tidy(Duration::ZERO);
        assert!(k.all.lock().is_empty());
        if cfg!(windows) { assert!(wait(|| !crate::util::run("tasklist", &["/FI", &format!("PID eq {pid}"), "/NH"], None).1.contains(&pid.to_string()))); }
    }
}
