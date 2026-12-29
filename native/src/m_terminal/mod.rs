// Terminals: the PTYs behind every session tab. Port of main.js's open-terminal,
// terminal-input, terminal-resize, close-terminal, stop-session,
// get-active-sessions, get-active-terminals, get-shell-profiles and
// mcp-diff-response, with pty-env.js, shell-profiles.js, session-launch.js,
// terminal-activity.js, session-transitions.js and mcp-bridge.js.
//
// Each session runs three threads: a reader (bytes → UTF-8 → OSC parsing →
// replay buffer → batch queue), a flusher (sends the batch as terminal-data
// every few ms) and a waiter (child exit → drain → process-exited).
mod activity;
mod db;
pub(crate) mod keep;
mod mcp;
pub(crate) mod output;
mod peers;
mod shell;
mod signals;
pub(crate) mod transcript;
mod transitions;

use crate::util::{self, ok, truthy, Args, R};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use portable_pty::{CommandBuilder, MasterPty, PtySize};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

// Called by the session watchers (m_sessions / m_harnesses), see the report.
#[allow(unused_imports)]
pub use transitions::{adopt_launch, has_pending_launches, on_claude_folders_changed, pending_launches, sweep_pending_launches};

/// Replay buffer per session for reattaching (main.js MAX_BUFFER_SIZE).
const MAX_BUFFER_SIZE: usize = 256 * 1024;
const TERMINAL_ACTIVITY_INTERVAL: Duration = Duration::from_millis(500);

// ---------------------------------------------------------------------------
// Events to the page. Tests collect them instead.

#[cfg(not(test))]
pub(crate) fn send(channel: &str, args: Value) {
    util::emit(channel, args);
}
#[cfg(test)]
pub(crate) static SENT: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());
#[cfg(test)]
pub(crate) fn send(channel: &str, args: Value) {
    SENT.lock().push((channel.to_string(), args));
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ---------------------------------------------------------------------------
// Sessions

pub(crate) struct PendingLaunch {
    pub tag: Option<String>,
    pub fork_from: Option<String>,
    pub project_path: String,
    pub spawned_at: i64,
}

#[derive(Default)]
pub(crate) struct State {
    pub renderer_attached: bool,
    pub exited: bool,
    pub output_buffer: VecDeque<String>,
    pub output_buffer_size: usize,
    pub alt_screen: bool,
    pub project_path: String,
    pub first_resize: bool,
    pub project_folder: Option<String>,
    pub known_jsonl_files: HashSet<String>,
    pub session_slug: Option<String>,
    pub is_plain_terminal: bool,
    pub runtime: Option<String>,
    pub fork_from: Option<String>,
    pub activity: Option<activity::Activity>,
    pub project_id: Option<String>,
    pub track_id: Option<String>,
    pub former_track_name: Option<String>,
    pub pending_launch: Option<PendingLaunch>,
    pub mcp_active: bool,
    pub opened_at: i64,
    pub real_session_id: Option<String>,
    pub stop_requested: bool,
    pub suppress_buffer: bool,
    pub cli_busy: bool,
    pub osc_idle: bool,
    pub title_busy: bool,
    pub title_attention: bool,
}

pub(crate) struct Session {
    /// The id the session was opened under (main.js's `sessionId` in the closures).
    pub launch_id: String,
    pub pid: Option<u32>,
    pub st: Mutex<State>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    way: Mutex<Option<Way>>,
    killer: Mutex<Box<dyn FnMut() + Send>>,
    /// bytes of output handled so far
    seen: AtomicU64,
    /// The size the page asked for last. Held while resizing, so sizes apply in order.
    size: Mutex<(u16, u16)>,
    out: output::OutQueue,
}

impl Session {
    fn current_id(&self, st: &State) -> String {
        st.real_session_id.clone().unwrap_or_else(|| self.launch_id.clone())
    }
    fn resize(&self, cols: u16, rows: u16) -> bool {
        match self.way.lock().as_ref() {
            Some(Way::Here(m)) => m.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).is_ok(),
            Some(Way::Kept(l, size)) => { *size.lock() = (cols, rows); l.resize(cols, rows) }
            None => false,
        }
    }
    fn write(&self, data: &[u8]) {
        if let Some(w) = self.writer.lock().as_mut() {
            if w.write_all(data).and_then(|_| w.flush()).is_err() {
                log::debug!("[pty] write failed for {}", self.launch_id);
            }
        }
    }
    /// pty.kill(): the whole process tree, by PID.
    fn size_now(&self) -> Option<(u16, u16)> {
        match self.way.lock().as_ref()? { Way::Here(m) => m.get_size().ok().map(|s| (s.cols, s.rows)), Way::Kept(_, s) => Some(*s.lock()) }
    }
    fn kill(&self) {
        if let Some(pid) = self.pid {
            kill_tree(pid);
        }
        (self.killer.lock())();
    }
}

/// activeSessions: insertion-ordered like a JS Map.
static SESSIONS: Lazy<Mutex<Vec<(String, Arc<Session>)>>> = Lazy::new(|| Mutex::new(Vec::new()));
static APP_QUITTING: AtomicBool = AtomicBool::new(false);

pub(crate) fn reg_get(id: &str) -> Option<Arc<Session>> {
    SESSIONS.lock().iter().find(|(k, _)| k == id).map(|(_, s)| s.clone())
}
/// Map.set: replaces in place, or appends.
pub(crate) fn reg_set(id: &str, s: Arc<Session>) {
    let mut m = SESSIONS.lock();
    match m.iter_mut().find(|(k, _)| k == id) {
        Some(e) => e.1 = s,
        None => m.push((id.to_string(), s)),
    }
}
/// Remove `id` if it still names this session.
pub(crate) fn reg_delete(id: &str, s: &Arc<Session>) {
    SESSIONS.lock().retain(|(k, v)| !(k == id && Arc::ptr_eq(v, s)));
}
fn reg_delete_any(id: &str) {
    SESSIONS.lock().retain(|(k, _)| k != id);
}
pub(crate) fn reg_snapshot() -> Vec<(String, Arc<Session>)> {
    SESSIONS.lock().clone()
}

// ---------------------------------------------------------------------------
// Process trees

/// Kill a process and everything it started. By PID only, never by name.
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let p = pid.to_string();
        let (ok, _, err) = util::run("taskkill", &["/T", "/F", "/PID", &p], None);
        if !ok {
            log::debug!("[pty] taskkill {pid}: {}", err.trim());
        }
    }
    #[cfg(unix)]
    {
        // the shell is a session leader (setsid), so its process group is its tree
        let g = format!("-{pid}");
        let _ = util::run("kill", &["-HUP", "--", &g], None);
        let p = pid.to_string();
        let _ = util::run("kill", &["-HUP", &p], None);
    }
}

// ---------------------------------------------------------------------------
// Environment (pty-env.js) and launch decisions (session-launch.js)

/// Ordered env for a child, with Windows' case-insensitive names.
#[derive(Clone, Default)]
pub(crate) struct Env(Vec<(String, String)>);
impl Env {
    fn same(a: &str, b: &str) -> bool {
        if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
    }
    pub fn set(&mut self, k: &str, v: &str) {
        match self.0.iter_mut().find(|(x, _)| Self::same(x, k)) {
            Some(e) => e.1 = v.to_string(),
            None => self.0.push((k.to_string(), v.to_string())),
        }
    }
    pub fn remove(&mut self, k: &str) {
        self.0.retain(|(x, _)| !Self::same(x, k));
    }
    pub fn has(&self, k: &str) -> bool {
        self.0.iter().any(|(x, _)| Self::same(x, k))
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(x, _)| Self::same(x, k)).map(|(_, v)| v.as_str())
    }
}

/// buildPtyEnv: drop Electron internals; guarantee a UTF-8 locale when the parent gave none.
pub(crate) fn build_pty_env(source: impl Iterator<Item = (String, String)>) -> Env {
    let mut env = Env::default();
    for (k, v) in source {
        if k.starts_with("ELECTRON_") || k.starts_with("GOOGLE_API_KEY") || k == "NODE_OPTIONS" || k == "ORIGINAL_XDG_CURRENT_DESKTOP" || k == "WT_SESSION" {
            continue;
        }
        env.set(&k, &v);
    }
    if !["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|k| env.get(k).map(|v| !v.is_empty()).unwrap_or(false)) {
        env.set("LC_CTYPE", "UTF-8");
    }
    env
}

static CLEAN_ENV: Lazy<Env> = Lazy::new(|| build_pty_env(std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))));

fn terminal_env(extra: &[(String, String)]) -> Env {
    let mut env = CLEAN_ENV.clone();
    for (k, v) in [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        // TERM_PROGRAM=iTerm.app: Claude Code checks it before sending OSC 9 notifications
        ("TERM_PROGRAM", "iTerm.app"),
        ("TERM_PROGRAM_VERSION", "3.6.6"),
        ("FORCE_COLOR", "3"),
        ("ITERM_SESSION_ID", "1"),
    ] {
        env.set(k, v);
    }
    for (k, v) in extra {
        env.set(k, v);
    }
    env
}

pub(crate) fn should_start_fresh(is_new: bool, is_plain: bool, has_cached: bool) -> bool {
    if is_new {
        return true;
    }
    if is_plain {
        return false;
    }
    !has_cached
}

pub(crate) fn should_block_archived(is_new: bool, is_plain: bool, archived: bool) -> bool {
    !is_new && !is_plain && archived
}

/// projects.mergeAddDirs: addDirs travels as a comma-separated string.
pub(crate) fn merge_add_dirs(existing: &Value, extra: &[String]) -> String {
    let base = match existing {
        Value::Null => String::new(),
        v => transcript::js_string(v),
    };
    let mut list: Vec<String> = base.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    for d in extra {
        if !list.contains(d) {
            list.push(d.clone());
        }
    }
    list.join(",")
}

// ---------------------------------------------------------------------------
// Spawning

/// Where a terminal lives: in the keeper, or in Relay itself when there is none (it ends with Relay then).
pub(crate) enum Way { Here(Box<dyn MasterPty + Send>), Kept(keep::Link, Mutex<(u16, u16)>) }
pub(crate) struct Spawned {
    way: Way,
    pid: Option<u32>,
    /// waits for the end: exit code and signal
    wait: Box<dyn FnOnce() -> (i64, Option<String>) + Send>,
    killer: Box<dyn FnMut() + Send>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    /// the console's first question (where is the cursor) is still to come
    asks: bool,
}

pub(crate) fn spawn_pty(id: &str, program: &str, args: &[String], cwd: &str, env: &Env, cols: u16, rows: u16) -> Result<Spawned, String> {
    if let Some(r) = keep::open(id, program, args, cwd, env, cols, rows) { return r; }
    let (master, mut child, reader, writer) = spawn_direct(program, args, cwd, env, cols, rows)?;
    let mut killer = child.clone_killer();
    Ok(Spawned {
        way: Way::Here(master),
        pid: child.process_id(),
        wait: Box::new(move || match child.wait() { Ok(st) => (st.exit_code() as i64, st.signal().map(|x| x.to_string())), Err(_) => (1, None) }),
        killer: Box::new(move || { let _ = killer.kill(); }),
        reader, writer, asks: cfg!(windows),
    })
}
type Direct = (Box<dyn MasterPty + Send>, Box<dyn portable_pty::Child + Send + Sync>, Box<dyn Read + Send>, Box<dyn Write + Send>);
pub(crate) fn spawn_direct(program: &str, args: &[String], cwd: &str, env: &Env, cols: u16, rows: u16) -> Result<Direct, String> {
    let pair = portable_pty::native_pty_system()
        .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| e.to_string())?;
    let mut cmd = CommandBuilder::new(program);
    cmd.args(args);
    cmd.cwd(cwd);
    cmd.env_clear();
    for (k, v) in &env.0 {
        cmd.env(k, v);
    }
    let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    // the slave end belongs to the child now; holding it would keep the PTY open after it exits
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    Ok((pair.master, child, reader, writer))
}

/// Register a spawned PTY under `id` and start its threads.
fn start_session(id: &str, state: State, sp: Spawned) -> Arc<Session> { start_session_as(id, id, state, sp, 0) }
/// `launch_id`: what it was started as; `id`: what it is known by now. `seen`: how much output was handled before a restart.
fn start_session_as(launch_id: &str, id: &str, state: State, sp: Spawned, seen: u64) -> Arc<Session> {
    let Spawned { way, pid, wait, killer, reader, writer, asks } = sp;
    if matches!(way, Way::Kept(..)) { start_notes(); }
    let session = Arc::new(Session {
        launch_id: launch_id.to_string(),
        pid,
        seen: AtomicU64::new(seen),
        st: Mutex::new(state),
        writer: Mutex::new(Some(writer)),
        way: Mutex::new(Some(way)),
        killer: Mutex::new(killer),
        size: Mutex::new((0, 0)),
        out: output::OutQueue::default(),
    });
    reg_set(id, session.clone());
    let tracked = session.st.lock().activity.is_some();
    if tracked {
        start_activity_sweep();
    }

    let s = session.clone();
    let _ = std::thread::Builder::new().name(format!("pty-flush-{id}")).spawn(move || s.out.run_flusher());

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let s = session.clone();
    let _ = std::thread::Builder::new().name(format!("pty-read-{id}")).spawn(move || {
        read_loop(&s, reader, asks);
        let _ = done_tx.send(());
    });

    let s = session.clone();
    let _ = std::thread::Builder::new().name(format!("pty-wait-{id}")).spawn(move || {
        let (code, signal) = wait();
        // ConPTY keeps the output pipe open until the pseudoconsole is closed: close it,
        // then let the reader drain what the console still had, so data comes before the exit.
        let way = s.way.lock().take();
        drop(way);
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
        s.writer.lock().take();
        on_exit(&s, code, signal);
    });
    session
}

fn read_loop(s: &Arc<Session>, mut reader: Box<dyn Read + Send>, mut cursor_query: bool) {
    let mut dec = output::Utf8Stream::default();
    let mut buf = vec![0u8; 64 * 1024];
    // portable-pty opens ConPTY with PSEUDOCONSOLE_INHERIT_CURSOR: the console first asks
    // for the cursor position (ESC[6n) and starts nothing until it is answered. node-pty
    // never asks, so the page must not see it: answered here (a fresh screen, 1;1).
    let mut early = String::new();
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut text = dec.push(&buf[..n]);
                if cursor_query {
                    early.push_str(&text);
                    if let Some(i) = early.find("\x1b[6n") {
                        cursor_query = false;
                        s.write(b"\x1b[1;1R");
                        early.replace_range(i..i + 4, "");
                        text = std::mem::take(&mut early);
                    } else if early.len() > 256 {
                        cursor_query = false;
                        text = std::mem::take(&mut early);
                    } else {
                        continue;
                    }
                }
                if !text.is_empty() {
                    on_data(s, &text);
                }
                s.seen.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break, // EIO on unix when the child side closes
        }
    }
    let mut tail = early;
    tail.push_str(&dec.finish());
    if !tail.is_empty() {
        on_data(s, &tail);
    }
}

static OSC_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\x1b\](\d+);([^\x07\x1b]*)(?:\x07|\x1b\\)").unwrap());
static OSC9_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\x1b\]9;([^\x07\x1b]*)(?:\x07|\x1b\\)").unwrap());

/// ptyProcess.onData: one decoded chunk of output.
fn on_data(s: &Arc<Session>, data: &str) {
    let mut st = s.st.lock();
    let current_id = s.current_id(&st);

    // Prompt marks for a plain terminal (cheap unless the chunk has an OSC 133).
    if let Some(a) = st.activity.as_mut() {
        if let Some(busy) = a.feed_data(data, now_ms() as u64) {
            send_terminal_busy(&mut st, &current_id, busy);
        }
    }

    if data.contains("\x1b]") {
        let harness = st.runtime.as_deref().map(signals::harness_id);
        for m in OSC_RE.captures_iter(data) {
            if &m[1] != "0" {
                continue;
            }
            let Some(h) = harness else { continue };
            let payload: String = m[2].chars().take(120).collect();
            // What a title means is the harness's business.
            let title_state = signals::parse_title_state(h, &payload);
            if title_state.is_some() {
                st.title_busy = title_state == Some("busy");
            }
            let is_busy = title_state == Some("busy");
            let is_idle = matches!(title_state, Some("idle") | Some("attention"));
            log::debug!("[OSC 0] session={current_id} state={} wasBusy={}", title_state.unwrap_or("none"), st.cli_busy);
            // The title raises attention on its own (OSC 9 may be off); latched, since the
            // title is rewritten on every repaint.
            if title_state == Some("attention") {
                if !st.title_attention {
                    st.title_attention = true;
                    log::info!("[OSC 0] session={current_id} → ATTENTION \"{payload}\"");
                    send("terminal-notification", json!([current_id, payload, "attention"]));
                }
            } else if title_state.is_some() {
                st.title_attention = false;
            }
            if is_busy && !st.cli_busy {
                st.cli_busy = true;
                st.osc_idle = false;
                log::debug!("[OSC 0] session={current_id} → BUSY");
                send("cli-busy-state", json!([current_id, true]));
            } else if is_idle && st.cli_busy {
                st.cli_busy = false;
                st.osc_idle = true;
                log::debug!("[OSC 0] session={current_id} → IDLE");
                send("cli-busy-state", json!([current_id, false]));
            }
        }
        // iTerm2 OSC 9 (BEL or ST terminated)
        for m in OSC9_RE.captures_iter(data) {
            let payload = &m[1];
            if let Some(rest) = payload.strip_prefix("4;") {
                // OSC 9;4 progress: 4;0 done, 4;1;N running, 4;2;N error, 4;3 indeterminate
                let level = rest.split(';').next().unwrap_or("");
                let progress = signals::progress_busy_state(level, st.title_busy);
                log::debug!("[OSC 9;4] session={current_id} level={level} payload=\"{payload}\" state={} titleBusy={} wasBusy={}", progress.unwrap_or("none"), st.title_busy, st.cli_busy);
                if progress == Some("busy") && !st.cli_busy {
                    st.cli_busy = true;
                    st.osc_idle = false;
                    send("cli-busy-state", json!([current_id, true]));
                } else if progress == Some("idle") && st.cli_busy {
                    // the end of the progress run (a slash command sends no idle title)
                    st.cli_busy = false;
                    st.osc_idle = true;
                    send("cli-busy-state", json!([current_id, false]));
                }
            } else {
                let kind = harness.and_then(|h| signals::classify_notification(h, payload));
                log::info!("[OSC 9] session={current_id} kind={} message=\"{payload}\"", kind.unwrap_or("none"));
                send("terminal-notification", json!([current_id, payload, kind]));
            }
        }
    }

    if data.contains('\x07') && !data.contains("\x1b]") {
        log::info!("[BEL] session={current_id}");
    }

    if data.contains("\x1b[?") {
        if data.contains("\x1b[?1049h") || data.contains("\x1b[?47h") {
            st.alt_screen = true;
            log::info!("[altscreen] session={current_id} ON");
        }
        if data.contains("\x1b[?1049l") || data.contains("\x1b[?47l") {
            st.alt_screen = false;
            log::info!("[altscreen] session={current_id} OFF");
        }
    }

    // Replay buffer (not during a plain terminal's resize redraw)
    if !st.suppress_buffer {
        st.output_buffer.push_back(data.to_string());
        st.output_buffer_size += data.len();
        while st.output_buffer_size > MAX_BUFFER_SIZE && st.output_buffer.len() > 1 {
            if let Some(x) = st.output_buffer.pop_front() {
                st.output_buffer_size -= x.len();
            }
        }
    }
    // queued while the state is locked, so a reattach replay can never overlap it
    s.out.push(&current_id, data);
}

fn send_terminal_busy(st: &mut State, id: &str, busy: bool) {
    st.cli_busy = busy;
    if let Some(a) = &st.activity {
        log::debug!("[terminal-activity] session={id} → {} {}", if busy { "BUSY" } else { "IDLE" }, a.state());
    }
    send("cli-busy-state", json!([id, busy]));
}

/// ptyProcess.onExit
fn on_exit(s: &Arc<Session>, exit_code: i64, signal: Option<String>) {
    let (real_id, stop_requested) = {
        let mut st = s.st.lock();
        st.exited = true;
        st.mcp_active = false;
        (s.current_id(&st), st.stop_requested)
    };
    mcp::shutdown_server(&real_id);
    peers::forget(&s.launch_id);
    // the last output goes out before the exit
    s.out.close();
    // The page tells "the user ended this" from "this died" by the signal and the
    // stop-session flag; a kill can report exit code 0.
    if !APP_QUITTING.load(Ordering::SeqCst) {
        send("process-exited", json!([real_id, exit_code, signal, stop_requested]));
        // re-keyed under real_id before transition detection ran: the old id too
        if real_id != s.launch_id && reg_get(&s.launch_id).is_some() {
            send("process-exited", json!([s.launch_id, exit_code, signal, stop_requested]));
        }
    }
    reg_delete(&real_id, s);
    reg_delete(&s.launch_id, s);
}

// ---------------------------------------------------------------------------
// Plain-terminal activity sweep

static SWEEP_RUNNING: AtomicBool = AtomicBool::new(false);

fn start_activity_sweep() {
    if SWEEP_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("terminal-activity".into()).spawn(|| loop {
        std::thread::sleep(TERMINAL_ACTIVITY_INTERVAL);
        if sweep_terminal_activity() == 0 {
            SWEEP_RUNNING.store(false, Ordering::SeqCst);
            // a terminal may have been added between the sweep and the flag
            if sweep_terminal_activity() == 0 || SWEEP_RUNNING.swap(true, Ordering::SeqCst) {
                return;
            }
        }
    });
}

fn sweep_terminal_activity() -> usize {
    let mut tracked = 0;
    for (id, s) in reg_snapshot() {
        let needs_poll = {
            let st = s.st.lock();
            match &st.activity {
                Some(a) if !st.exited => a.needs_poll(),
                _ => continue,
            }
        };
        tracked += 1;
        let name = if needs_poll { foreground_process_name(&s) } else { None };
        let mut st = s.st.lock();
        let now = now_ms() as u64;
        let Some(a) = st.activity.as_mut() else { continue };
        let mut busy = if needs_poll { a.feed_process(name.as_deref(), now) } else { None };
        if busy.is_none() {
            busy = a.tick(now);
        }
        if let Some(b) = busy {
            send_terminal_busy(&mut st, &id, b);
        }
    }
    tracked
}

/// `pty.process`: the PTY's foreground process name (Linux only; elsewhere activity uses prompt marks).
#[allow(unused_variables)]
fn foreground_process_name(s: &Session) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        // the foreground group of its terminal: the sixth field after the name
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", s.pid?)).ok()?;
        let pid: i32 = stat.rsplit_once(')')?.1.split_whitespace().nth(5)?.parse().ok().filter(|p| *p > 0)?;
        return std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|x| x.trim().to_string());
    }
    #[allow(unreachable_code)]
    None
}
const CAN_POLL_PROCESS: bool = cfg!(target_os = "linux");

// ---------------------------------------------------------------------------
// open-terminal

fn get(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Null)
}
fn tr(v: &Value, k: &str) -> bool {
    v.get(k).map(truthy).unwrap_or(false)
}
/// A truthy option as a string (String(x)), else None.
fn opt_s(v: &Value, k: &str) -> Option<String> {
    v.get(k).filter(|x| truthy(x)).map(transcript::js_string)
}
fn obj_mut(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().unwrap()
}

fn fail(msg: impl Into<String>) -> Value {
    json!({ "ok": false, "error": msg.into() })
}

/// The shell profile id from the settings: a saved null falls through (unlike get-effective-settings).
fn effective_profile_id(project_path: &str) -> String {
    let global = crate::m_db::global();
    let project = if project_path.is_empty() { Value::Null } else { crate::m_db::get_setting(&format!("project:{project_path}")) };
    let mut id = Value::String("auto".into());
    if let Some(v) = global.get("shellProfile").filter(|v| !v.is_null()) {
        id = v.clone();
    }
    if let Some(v) = project.get("shellProfile").filter(|v| !v.is_null()) {
        id = v.clone();
    }
    match id {
        Value::String(s) => s,
        Value::Bool(false) => String::new(),
        v => transcript::js_string(&v),
    }
}

/// The model family an alias or id names, for keeping a resumed session's model.
fn model_family(m: &str) -> &'static str {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new("opus|sonnet|haiku|fable").unwrap());
    let lower = m.to_lowercase();
    match RE.find(&lower).map(|x| x.as_str()) {
        Some("opus") => "opus",
        Some("sonnet") => "sonnet",
        Some("haiku") => "haiku",
        Some("fable") => "fable",
        _ => "",
    }
}

/// Resuming (or forking) a Claude session keeps the model and effort it was last using,
/// unless the launch named them explicitly: switching the model under an existing
/// conversation re-reads it without the prompt cache.
pub(crate) fn keep_model_and_effort(so: &mut Value, last: (Option<String>, Option<String>), from_id: &str) {
    let (last_model, last_effort) = last;
    let so_model = opt_s(so, "model");
    let keep_model = tr(so, "explicitModel")
        || last_model.is_none()
        || so_model
            .as_deref()
            .map(|m| {
                let f = model_family(m);
                !f.is_empty() && Some(f) == last_model.as_deref().map(model_family)
            })
            .unwrap_or(false);
    let keep_effort = tr(so, "explicitEffort") || last_effort.is_none();
    if !keep_model || !keep_effort {
        let o = obj_mut(so);
        if !keep_model {
            o.insert("model".into(), json!(last_model));
        }
        if !keep_effort {
            o.insert("effort".into(), json!(last_effort));
        }
        log::info!("[launch] {from_id}: keeping model {} / effort {}", last_model.as_deref().unwrap_or("-"), last_effort.as_deref().unwrap_or("-"));
    }
}

fn reattach(session_id: &str, s: &Arc<Session>) -> Value {
    let mut st = s.st.lock();
    st.renderer_attached = true;
    st.first_resize = !st.is_plain_terminal;
    let mut replay = String::with_capacity(st.output_buffer_size + 16);
    // TUI in the alternate screen: switch the page's terminal into it first
    if st.alt_screen && !st.is_plain_terminal {
        replay.push_str("\x1b[?1049h");
    }
    for chunk in &st.output_buffer {
        replay.push_str(chunk);
    }
    if !st.is_plain_terminal {
        // hide the cursor after the replay; the live stream or the resize nudge shows it again
        replay.push_str("\x1b[?25l");
    }
    // What was waiting to be sent is in the replay already.
    s.out.discard_and_with(|| {
        if !replay.is_empty() {
            send("terminal-data", json!([session_id, replay, s.size_now()]));
        }
    });
    json!({ "ok": true, "reattached": true, "mcpActive": st.mcp_active })
}

fn open_terminal(session_id: &str, project_path_v: &Value, is_new: bool, options: &Value) -> Value {
    if util::app().is_none() {
        return fail("no window");
    }
    let mut so = options.clone();
    let project_path = match project_path_v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => transcript::js_string(v),
    };
    let is_plain = so.get("type").and_then(|v| v.as_str()) == Some("terminal");
    let meta = db::get_meta(session_id);
    let archived = meta.as_ref().and_then(|m| m.get("archived")).map(truthy).unwrap_or(false);
    if should_block_archived(is_new, is_plain, archived) {
        return fail("Session is archived. Unarchive it before resuming.");
    }

    back_done();
    if let Some(s) = reg_get(session_id) {
        return reattach(session_id, &s);
    }

    if project_path.is_empty() || !Path::new(&project_path).exists() {
        let shown = if project_path_v.is_null() { "undefined".to_string() } else { project_path.clone() };
        return fail(format!("project directory no longer exists: {shown}"));
    }

    // A session that never wrote a transcript cannot be resumed: start it fresh.
    let cached = crate::m_sessions::cached_session(session_id);
    let is_claude_row = |row: &Value| {
        let r = row.get("runtime");
        r.map(|v| !truthy(v)).unwrap_or(true) || r.and_then(|v| v.as_str()) == Some("claude")
    };
    let mut transcript_gone = false;
    if let Some(row) = &cached {
        if !is_new && !is_plain && is_claude_row(row) {
            if let Some(tp) = transcript::claude_transcript_path(row) {
                transcript_gone = !tp.exists();
            }
        }
    }
    let start_fresh = should_start_fresh(is_new, is_plain, cached.is_some() && !transcript_gone);
    if start_fresh && !is_new && !is_plain {
        log::info!("[open-terminal] {session_id} has no transcript; starting a new session instead of resuming");
    }

    // A project session gets the project folder and its attached folders as extra dirs.
    let mut project_env: Vec<(String, String)> = vec![];
    // A fork of a project session belongs to the same project and track.
    if !is_plain && tr(&so, "forkFrom") && !tr(&so, "projectId") {
        let src = db::get_meta(&opt_s(&so, "forkFrom").unwrap_or_default());
        if let Some(pid) = db::meta_field(&src, "projectId") {
            let track = db::meta_field(&src, "trackId");
            let o = obj_mut(&mut so);
            o.insert("projectId".into(), json!(pid));
            o.insert("trackId".into(), json!(track));
        }
    }
    if !is_plain {
        let launch_project_id = opt_s(&so, "projectId").or_else(|| db::meta_field(&meta, "projectId"));
        if let Some(pid) = launch_project_id {
            // { addDirs: [string], env: {NAME: value}, worktree: bool } or None
            if let Some(ctx) = crate::m_projects::launch_context(&pid, &project_path) {
                let add_dirs: Vec<String> = ctx.get("addDirs").and_then(|v| v.as_array()).map(|a| a.iter().map(transcript::js_string).collect()).unwrap_or_default();
                if !add_dirs.is_empty() {
                    let merged = merge_add_dirs(&get(&so, "addDirs"), &add_dirs);
                    obj_mut(&mut so).insert("addDirs".into(), json!(merged));
                    if let Some(env) = ctx.get("env").and_then(|v| v.as_object()) {
                        project_env = env.iter().map(|(k, v)| (k.clone(), transcript::js_string(v))).collect();
                    }
                }
                // a project worktree is already the isolated checkout: no worktree on top
                if tr(&ctx, "worktree") && tr(&so, "worktree") {
                    let o = obj_mut(&mut so);
                    o.remove("worktree");
                    o.remove("worktreeName");
                }
            }
        }
    }

    if !is_plain && (!start_fresh || tr(&so, "forkFrom")) {
        let from_id = opt_s(&so, "forkFrom").unwrap_or_else(|| session_id.to_string());
        if let Some(row) = crate::m_sessions::cached_session(&from_id) {
            if is_claude_row(&row) {
                let last = transcript::last_model_and_effort(transcript::claude_transcript_path(&row).as_deref());
                keep_model_and_effort(&mut so, last, &from_id);
            }
        }
    }

    // Which CLI drives this session: the cached row decides for anything on disk.
    let runtime_id: Option<String> = if is_plain {
        None
    } else {
        Some(
            cached
                .as_ref()
                .and_then(|r| r.get("runtime"))
                .filter(|v| truthy(v))
                .map(transcript::js_string)
                .or_else(|| opt_s(&so, "runtime"))
                .unwrap_or_else(|| signals::DEFAULT_HARNESS.to_string()),
        )
    };
    let harness: Option<&'static str> = runtime_id.as_deref().map(signals::harness_id);
    let is_claude = runtime_id.as_deref() == Some(signals::DEFAULT_HARNESS);

    // The harness builds the argv (quoted below for the shell).
    let mut cli_args: Vec<String> = match harness {
        None => vec![],
        Some(h) => {
            let opts = json!({ "sessionId": session_id, "isNew": start_fresh, "options": so });
            match crate::m_harnesses::build_launch_args(h, &opts) {
                Some(Value::Array(a)) => a.iter().map(|v| if v.is_null() { String::new() } else { transcript::js_string(v) }).collect(),
                _ => return fail(format!("{} sessions cannot be launched yet", signals::label(h))),
            }
        }
    };

    // A Claude background agent (claude --bg) still held by Claude's background service
    // refuses --resume ("That session is running in the background"): open it with attach.
    let mut attaching = false;
    if is_claude && !start_fresh && !tr(&so, "forkFrom") {
        if let Some(job) = transcript::background_job(session_id) {
            log::info!("[launch] {session_id} is background job {job}: attaching");
            cli_args = vec!["attach".into(), job];
            attaching = true;
        }
    }

    // Relay's own MCP server: lets the session see the other sessions and arm the shutdown switch
    if is_claude && !attaching {
        if let Some(cfg) = peers::config_for(session_id) {
            cli_args.push("--mcp-config".into());
            cli_args.push(cfg);
        }
    }

    // Shell from the settings. WSL only for plain terminals: session data lives on Windows.
    let requested = shell::resolve_shell(&effective_profile_id(&project_path));
    let profile = if shell::is_wsl_shell(&requested.path) && !is_plain { shell::resolve_shell("auto") } else { requested };
    let shell_path = profile.path.clone();
    let mut extra_args = profile.args.clone().unwrap_or_default();
    let is_wsl = shell::is_wsl_shell(&shell_path);
    if is_wsl {
        // the spawn cwd stays a Windows path for wsl.exe itself
        extra_args.splice(0..0, ["--cd".to_string(), shell::windows_to_wsl_path(&project_path)]);
    }
    log::info!("[shell] profile={} shell={} args={}", profile.id, shell_path, json!(extra_args));

    let mut known_jsonl: HashSet<String> = HashSet::new();
    let mut session_slug = None;
    let mut project_folder = None;
    if is_claude {
        // the folder's transcripts before the spawn, to recognise a fork's or a plan's new file
        let folder = transcript::encode_project_path(&project_path);
        let dir = transcript::projects_dir().join(&folder);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            known_jsonl = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".jsonl")).collect();
        }
        if !start_fresh {
            session_slug = transcript::session_slug(&dir.join(format!("{session_id}.jsonl")));
        }
        project_folder = Some(folder);
    }

    let cwd = if is_wsl { util::home().to_string_lossy().into_owned() } else { project_path.clone() };
    let mut mcp_active = false;
    let spawned = if is_plain {
        // The user's own shell: no nested-Claude marker if Relay itself was started from Claude.
        let mut env = terminal_env(&[]);
        env.remove("CLAUDECODE");
        spawn_pty(session_id, &shell_path, &shell::shell_args(&shell_path, None, &extra_args), &cwd, &env, 120, 30)
    } else {
        let h = harness.unwrap_or(signals::DEFAULT_HARNESS);
        let mut cmd = signals::launch_binary(h);
        if !cli_args.is_empty() {
            cmd.push(' ');
            cmd.push_str(&shell::quote_argv_for_shell(&shell_path, &cli_args));
        }
        // customArgs and preLaunchCmd are raw shell by design; newlines only are refused
        if let Some(custom) = opt_s(&so, "customArgs") {
            if custom.contains(['\r', '\n']) {
                return fail("customArgs must not contain newlines");
            }
            cmd.push(' ');
            cmd.push_str(&custom);
        }
        if let Some(pre) = opt_s(&so, "preLaunchCmd") {
            if pre.contains(['\r', '\n']) {
                return fail("preLaunchCmd must not contain newlines");
            }
            cmd = format!("{pre} {cmd}");
        }
        // IDE emulation only when the launch asks for it (strictly true)
        let mut mcp_port = None;
        if is_claude && so.get("mcpEmulation") == Some(&Value::Bool(true)) {
            match mcp::start_server(session_id, vec![project_path.clone()]) {
                Ok((port, _)) => {
                    mcp_port = Some(port);
                    mcp_active = true;
                    cmd.push_str(" --ide");
                }
                Err(e) => log::error!("[mcp] Failed to start MCP server for {session_id}: {e}"),
            }
        }
        let mut env = terminal_env(&project_env);
        // a harness that cannot be told its id up front stamps the environment instead
        if start_fresh {
            for (k, v) in signals::launch_env(h, session_id) {
                env.set(&k, &v);
            }
        }
        // classic (non-fullscreen) screen unless the user opted out with a keep-fullscreen file
        if !env.has("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN") && !keep_fullscreen() {
            env.set("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN", "1");
        }
        if let Some(port) = mcp_port {
            env.set("CLAUDE_CODE_SSE_PORT", &port.to_string());
        }
        log::info!("[launch] {}: {cmd}", runtime_id.as_deref().unwrap_or(""));
        let r = spawn_pty(session_id, &shell_path, &shell::shell_args(&shell_path, Some(&cmd), &extra_args), &cwd, &env, 120, 30);
        if r.is_err() && mcp_active {
            mcp::shutdown_server(session_id);
        }
        r
    };
    let sp = match spawned {
        Ok(sp) => sp,
        Err(e) => return fail(format!("Error spawning PTY: {e}")),
    };

    let fork_from = opt_s(&so, "forkFrom");
    let pending_launch = match harness {
        Some(h) if signals::needs_id_detection(h, start_fresh, &so) => Some(PendingLaunch {
            tag: signals::originator_tag(h, session_id),
            // a fork is identified by its parent, not by the env tag
            fork_from: fork_from.clone(),
            project_path: project_path.clone(),
            spawned_at: now_ms(),
        }),
        _ => None,
    };
    let state = State {
        renderer_attached: true,
        project_path: project_path.clone(),
        first_resize: true,
        project_folder: project_folder.clone(),
        known_jsonl_files: known_jsonl,
        session_slug,
        is_plain_terminal: is_plain,
        runtime: runtime_id.clone(),
        fork_from: fork_from.clone(),
        activity: is_plain.then(|| activity::Activity::new(Some(shell::basename(&shell_path)), CAN_POLL_PROCESS, now_ms() as u64)),
        // plain terminals keep their project filing on the live PTY (no transcript row)
        project_id: opt_s(&so, "projectId"),
        track_id: opt_s(&so, "trackId"),
        pending_launch,
        mcp_active,
        opened_at: now_ms(),
        ..Default::default()
    };
    let session = start_session(session_id, state, sp);

    // A session launched from a project is filed there.
    if start_fresh && !is_plain && tr(&so, "projectId") {
        if let Some((pid, tid)) = db::record_launch_assignment(session_id, &so) {
            {
                let mut st = session.st.lock();
                st.project_id = Some(pid.clone());
                st.track_id = tid;
            }
            // started from a phase or a todo on the project page
            let item = get(&so, "planItem");
            if let Some(text) = opt_s(&item, "itemText") {
                let file = item.get("file").map(transcript::js_string).unwrap_or_default();
                db::record_plan_link(&pid, &file, &text, session_id, "started");
            }
        }
    }
    // A resumed project session is a project session too (the plan watcher credits it).
    if !is_plain {
        let mut st = session.st.lock();
        if st.project_id.is_none() {
            let id = session.current_id(&st);
            let m = db::get_meta(&id);
            if let Some(pid) = db::meta_field(&m, "projectId") {
                st.project_id = Some(pid);
                st.track_id = db::meta_field(&m, "trackId");
            }
        }
    }
    if let Some(ff) = &fork_from {
        log::info!("[fork-spawn] tempId={session_id} forkFrom={ff} folder={} knownFiles={}", project_folder.as_deref().unwrap_or("null"), session.st.lock().known_jsonl_files.len());
    }
    json!({ "ok": true, "reattached": false, "mcpActive": mcp_active })
}

/// ~/.relay-session-manager/keep-fullscreen (or the same file in this app's data folder).
fn keep_fullscreen() -> bool {
    util::home().join(".relay-session-manager").join("keep-fullscreen").exists() || util::data_dir().join("keep-fullscreen").exists()
}

// ---------------------------------------------------------------------------
// The small channels

fn terminal_input(id: &str, data: &Value) {
    let Some(s) = reg_get(id) else { return };
    if s.st.lock().exited {
        return;
    }
    match data {
        Value::String(t) => s.write(t.as_bytes()),
        Value::Null => {}
        v => s.write(transcript::js_string(v).as_bytes()),
    }
}

fn terminal_resize(id: &str, cols: i64, rows: i64) {
    let Some(s) = reg_get(id) else { return };
    let (plain, first) = {
        let mut st = s.st.lock();
        if st.exited {
            return;
        }
        // a plain terminal's prompt redraws on resize would pollute the replay
        if st.is_plain_terminal {
            st.suppress_buffer = true;
        }
        let first = st.first_resize && !st.is_plain_terminal;
        if first {
            st.first_resize = false;
        }
        (st.is_plain_terminal, first)
    };
    if cols <= 0 || rows <= 0 || cols > u16::MAX as i64 || rows > u16::MAX as i64 {
        log::warn!("[pty] bad size {cols}x{rows} for {id}");
    } else {
        let mut size = s.size.lock();
        *size = (cols as u16, rows as u16);
        s.resize(size.0, size.1);
    }
    if plain {
        let s2 = s.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            s2.st.lock().suppress_buffer = false;
        });
    }
    // First resize after a (re)attach: nudge the TUI into a full redraw.
    if first && cols > 0 && rows > 0 && cols < u16::MAX as i64 && rows <= u16::MAX as i64 {
        // Always the newest size: the page sends the fitted size a frame after the first one,
        // and going back to the first would leave the program narrower than the terminal.
        std::thread::spawn(move || {
            for extra in [1, 0] {
                std::thread::sleep(Duration::from_millis(50));
                let size = s.size.lock();
                s.resize(size.0.saturating_add(extra), size.1);
            }
        });
    }
}

fn close_terminal(id: &str) {
    if let Some(s) = reg_get(id) {
        let exited = {
            let mut st = s.st.lock();
            st.renderer_attached = false;
            st.exited
        };
        if exited {
            reg_delete_any(id);
        }
    }
}

fn stop_session(id: &str) -> Value {
    let Some(s) = reg_get(id) else { return json!({ "ok": false, "error": "not running" }) };
    {
        let mut st = s.st.lock();
        if st.exited {
            return json!({ "ok": false, "error": "not running" });
        }
        st.stop_requested = true;
    }
    std::thread::spawn(move || s.kill());
    json!({ "ok": true })
}

fn active_sessions() -> Vec<String> {
    reg_snapshot().into_iter().filter(|(_, s)| !s.st.lock().exited).map(|(id, _)| id).collect()
}

fn active_terminals() -> Vec<Value> {
    reg_snapshot()
        .into_iter()
        .filter_map(|(id, s)| {
            let st = s.st.lock();
            (!st.exited && st.is_plain_terminal).then(|| json!({ "sessionId": id, "projectPath": st.project_path, "projectId": st.project_id, "trackId": st.track_id }))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// For other modules

/// Is a live (not exited) PTY registered under this id?
#[allow(dead_code)] // for other modules
pub fn is_running(id: &str) -> bool {
    reg_get(id).map(|s| !s.st.lock().exited).unwrap_or(false)
}

/// Live plain terminals, for the session list (session-cache.js buildProjectsFromCache).
/// Each: { sessionId, projectPath, projectId, trackId, formerTrackName, openedAt (ISO) }.
#[allow(dead_code)] // for other modules
pub fn plain_terminals() -> Vec<Value> {
    reg_snapshot()
        .into_iter()
        .filter_map(|(id, s)| {
            let st = s.st.lock();
            if st.exited || !st.is_plain_terminal || st.project_path.is_empty() {
                return None;
            }
            let opened = chrono::DateTime::from_timestamp_millis(st.opened_at).map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            Some(json!({
                "sessionId": id, "projectPath": st.project_path, "projectId": st.project_id,
                "trackId": st.track_id, "formerTrackName": st.former_track_name, "openedAt": opened,
            }))
        })
        .collect()
}

/// set-session-assignment: keep a live plain terminal's filing in step.
#[allow(dead_code)] // for other modules
pub fn set_terminal_assignment(id: &str, project_id: Option<&str>, track_id: Option<&str>) {
    if let Some(s) = reg_get(id) {
        let mut st = s.st.lock();
        if st.is_plain_terminal {
            st.project_id = project_id.map(String::from);
            st.track_id = if project_id.is_some() { track_id.map(String::from) } else { None };
        }
    }
}

/// delete-track, before the track goes: ids of plain terminals on it (to write their assignment).
#[allow(dead_code)] // for other modules
pub fn plain_terminals_on_track(track_id: &str) -> Vec<String> {
    reg_snapshot()
        .into_iter()
        .filter(|(_, s)| {
            let st = s.st.lock();
            st.is_plain_terminal && st.track_id.as_deref() == Some(track_id)
        })
        .map(|(id, _)| id)
        .collect()
}

/// delete-track, after: live sessions on the track (or in `affected`) lose it; archived ones stop.
#[allow(dead_code)] // for other modules
pub fn after_track_deleted(track_id: &str, track_name: &str, affected: &[String], archive_sessions: bool) {
    for (id, s) in reg_snapshot() {
        let kill = {
            let mut st = s.st.lock();
            if st.track_id.as_deref() != Some(track_id) && !affected.contains(&id) {
                continue;
            }
            st.track_id = None;
            st.former_track_name = Some(track_name.to_string());
            if archive_sessions && !st.exited {
                st.stop_requested = true;
                true
            } else {
                false
            }
        };
        if kill {
            let s2 = s.clone();
            std::thread::spawn(move || s2.kill());
        }
    }
}

/// The running session of a project that started most recently (projects.js runningProjectSession).
#[allow(dead_code)] // for other modules
pub fn running_project_session(project_id: &str) -> Option<String> {
    let mut best: Option<(String, i64)> = None;
    for (id, s) in reg_snapshot() {
        let st = s.st.lock();
        if st.exited || st.is_plain_terminal || st.project_id.as_deref() != Some(project_id) {
            continue;
        }
        if best.as_ref().map(|b| st.opened_at > b.1).unwrap_or(true) {
            best = Some((st.real_session_id.clone().unwrap_or(id), st.opened_at));
        }
    }
    best.map(|b| b.0)
}

// ---------------------------------------------------------------------------

pub fn start() {
    // read the environment once, before anything can change it
    Lazy::force(&CLEAN_ENV);
    std::thread::spawn(|| { take_back(); *BACK.0.lock() = true; BACK.1.notify_all(); keep::prepare(); });
}

// ---------------------------------------------------------------------------
// Sessions run on in the keeper while Relay restarts

/// Relay closes only to open again: the sessions are left running.
static STAY: AtomicBool = AtomicBool::new(false);
pub fn stay(on: bool) { STAY.store(on, Ordering::SeqCst); }
/// The sessions that ran on have been taken back.
static BACK: (Mutex<bool>, parking_lot::Condvar) = (Mutex::new(false), parking_lot::Condvar::new());
fn back_done() {
    if cfg!(test) { return; }
    let mut d = BACK.0.lock();
    if !*d { BACK.1.wait_for(&mut d, Duration::from_secs(20)); }
}

/// What the next Relay has to know about a session to go on with it.
fn notes_of(s: &Session) -> Value {
    // what was seen first: anything newer comes again rather than not at all
    let seen = s.seen.load(Ordering::Relaxed);
    let st = s.st.lock();
    let id = s.current_id(&st);
    json!({
        "stay": STAY.load(Ordering::SeqCst), "seen": seen, "launchId": s.launch_id, "realId": st.real_session_id, "project": st.project_path, "folder": st.project_folder, "slug": st.session_slug,
        "plain": st.is_plain_terminal, "runtime": st.runtime, "forkFrom": st.fork_from, "projectId": st.project_id, "trackId": st.track_id, "formerTrack": st.former_track_name,
        "pending": st.pending_launch.as_ref().map(|p| json!({ "tag": p.tag, "forkFrom": p.fork_from, "project": p.project_path, "at": p.spawned_at })),
        "openedAt": st.opened_at, "alt": st.alt_screen, "busy": st.cli_busy && !st.is_plain_terminal, "oscIdle": st.osc_idle, "titleBusy": st.title_busy, "attention": st.title_attention,
        "mcp": if st.mcp_active { mcp::place_of(&id) } else { None }, "relay": peers::place(),
    })
}
fn state_from(n: &Value, old: &str) -> State {
    let g = |k: &str| n[k].as_str().map(String::from);
    let on = |k: &str| n[k] == true;
    let plain = on("plain");
    let p = &n["pending"];
    State {
        output_buffer: old.split_inclusive('\n').map(String::from).collect(), output_buffer_size: old.len(), alt_screen: on("alt"),
        project_path: g("project").unwrap_or_default(), project_folder: g("folder"), session_slug: g("slug"), is_plain_terminal: plain, runtime: g("runtime"), fork_from: g("forkFrom"),
        activity: plain.then(|| activity::Activity::new(None, CAN_POLL_PROCESS, now_ms() as u64)), project_id: g("projectId"), track_id: g("trackId"), former_track_name: g("formerTrack"),
        pending_launch: p.is_object().then(|| PendingLaunch { tag: p["tag"].as_str().map(String::from), fork_from: p["forkFrom"].as_str().map(String::from), project_path: p["project"].as_str().unwrap_or("").into(), spawned_at: p["at"].as_i64().unwrap_or(0) }),
        opened_at: n["openedAt"].as_i64().unwrap_or_else(now_ms), real_session_id: g("realId"), cli_busy: on("busy"), osc_idle: on("oscIdle"), title_busy: on("titleBusy"), title_attention: on("attention"),
        ..Default::default()
    }
}
fn take_back() {
    let all = keep::back();
    // the same address for the sessions that know it, before anything asks for a new one
    for b in &all { if let (Some(p), Some(k)) = (b.notes["relay"][0].as_u64(), b.notes["relay"][1].as_str()) { peers::same_place(p as u16, k); } }
    for b in all {
        let n = &b.notes;
        let launch = n["launchId"].as_str().unwrap_or(&b.id).to_string();
        let mut st = state_from(n, &String::from_utf8_lossy(&b.old));
        let id = st.real_session_id.clone().unwrap_or_else(|| launch.clone());
        if st.runtime.as_deref() == Some(signals::DEFAULT_HARNESS) {
            if let Some(rd) = st.project_folder.as_ref().and_then(|f| std::fs::read_dir(transcript::projects_dir().join(f)).ok()) {
                st.known_jsonl_files = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".jsonl")).collect();
            }
            let _ = peers::config_for(&launch);
        }
        if let (Some(p), Some(t)) = (n["mcp"][0].as_u64(), n["mcp"][1].as_str()) {
            match mcp::start_at(&id, vec![st.project_path.clone()], p as u16, t.into()) { Ok(_) => st.mcp_active = true, Err(e) => log::warn!("[mcp] {id}: {e}") }
        }
        let (busy, needs) = (st.cli_busy, st.title_attention);
        log::info!("[keep] {id} ran on");
        start_session_as(&launch, &id, st, b.sp, n["seen"].as_u64().unwrap_or(0));
        if busy { send("cli-busy-state", json!([id, true])); }
        if needs { send("terminal-notification", json!([id, "", "attention"])); }
    }
}
/// For the interface: what runs already when it opens.
fn running_on() -> Vec<Value> {
    back_done();
    reg_snapshot().into_iter().filter_map(|(id, s)| {
        let st = s.st.lock();
        (!st.exited && matches!(*s.way.lock(), Some(Way::Kept(..)))).then(|| json!({ "id": id, "dir": st.project_path, "runtime": st.runtime, "shell": st.is_plain_terminal, "busy": st.cli_busy, "attention": st.title_attention }))
    }).collect()
}
fn note_all(last: &mut HashMap<String, Value>) {
    for (id, s) in reg_snapshot() {
        let n = notes_of(&s);
        if last.get(&id) == Some(&n) { continue; }
        if let Some(Way::Kept(l, _)) = s.way.lock().as_ref() { l.note(&n); }
        last.insert(id, n);
    }
}
/// The notes are kept up to date, so that a Relay that crashed finds its sessions too.
fn start_notes() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| { std::thread::spawn(|| { let mut last = HashMap::new(); loop { std::thread::sleep(Duration::from_secs(2)); if !STAY.load(Ordering::SeqCst) { note_all(&mut last); } } }); });
}

/// App quit: no exit reports, every MCP server down, every PTY's process tree killed.
pub fn shutdown() {
    APP_QUITTING.store(true, Ordering::SeqCst);
    let stay = STAY.load(Ordering::SeqCst);
    if stay {
        note_all(&mut HashMap::new());
        for (_, s) in reg_snapshot() { if let Some(Way::Kept(l, _)) = s.way.lock().as_ref() { l.leave(); } }
    }
    mcp::shutdown_all();
    // only what lives in Relay itself ends with it then
    let live: Vec<Arc<Session>> = reg_snapshot().into_iter().map(|(_, s)| s).filter(|s| !s.st.lock().exited && !(stay && matches!(*s.way.lock(), Some(Way::Kept(..))))).collect();
    let handles: Vec<_> = live.into_iter().map(|s| std::thread::spawn(move || s.kill())).collect();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    for h in handles {
        while !h.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "open-terminal" => ok(open_terminal(&a.str(0), a.val(1), a.bool(2), a.val(3))),
        "terminal-input" => {
            terminal_input(&a.str(0), a.val(1));
            ok(Value::Null)
        }
        "terminal-resize" => {
            terminal_resize(&a.str(0), a.i64(1), a.i64(2));
            ok(Value::Null)
        }
        "close-terminal" => {
            close_terminal(&a.str(0));
            ok(Value::Null)
        }
        "stop-session" => ok(stop_session(&a.str(0))),
        "get-active-sessions" => ok(active_sessions()),
        "rl-running-on" => ok(running_on()),
        // the ones that run without a Relay by now (a second one that is gone, a lost connection)
        "rl-take-back" => { back_done(); take_back(); ok(running_on()) }
        "get-active-terminals" => ok(active_terminals()),
        "get-shell-profiles" => ok(shell::refresh_shell_profiles()),
        "rl-shutdown-set" => ok(peers::set_armed(a.bool(0))),
        "rl-shutdown-get" => ok(peers::shutdown_state()),
        "mcp-diff-response" => {
            mcp::resolve_pending_diff(&a.str(0), &a.str(1), &a.str(2), a.val(3));
            ok(Value::Null)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
