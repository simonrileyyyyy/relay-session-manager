// Relay's own MCP server, given to every Claude session it starts (--mcp-config): a session
// can see the other sessions Relay runs, read their last answer, wait for them to finish,
// and arm "shut down when all sessions finish". On its own a Claude session sees only
// itself, so "shut down once everything is done" used to shut down while others still worked.
//
// Streamable HTTP with plain JSON answers, on 127.0.0.1 only. The URL carries a secret made
// at start-up and the launch id, which says which session is asking.
//
// The shutdown switch lives here too: Relay itself watches every session, and only once
// all of them have been quiet for a while does it count down, cancellably, then shut down.
use super::{reg_snapshot, send, Session};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

static SECRET: OnceCell<String> = OnceCell::new();
fn secret() -> &'static str { SECRET.get_or_init(|| uuid::Uuid::new_v4().simple().to_string()) }
/// The port to take, if it is free: sessions that ran on through a restart know the server by it.
static BEFORE: Mutex<Option<u16>> = Mutex::new(None);
pub(crate) fn place() -> Option<(u16, String)> { PORT.get().copied().flatten().map(|p| (p, secret().to_string())) }
pub(crate) fn same_place(port: u16, key: &str) { if PORT.get().is_none() && SECRET.set(key.to_string()).is_ok() { *BEFORE.lock() = Some(port); } }
static PORT: OnceCell<Option<u16>> = OnceCell::new();
/// Sessions inside wait_for_sessions: they count as waiting, not working, so two
/// sessions waiting for each other do not wait forever.
static WAITING: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

const WAIT_MAX_SECS: u64 = 240; // under the MCP client's 5-minute request timeout
const QUIET_SECS: u64 = 5; // how long everything must stay idle before a wait returns

// ---------------------------------------------------------------------------
// What the other sessions are doing

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Peer {
    pub id: String,
    pub name: String,
    pub project: String,
    pub agent: String,
    /// working | needs_you | idle
    pub state: &'static str,
}

fn state_of(id: &str, busy: bool, attention: bool) -> &'static str {
    if attention {
        "needs_you"
    } else if busy && !WAITING.lock().contains(id) {
        "working"
    } else {
        "idle"
    }
}

fn session_name(id: &str, plain: bool) -> String {
    if plain {
        return "Terminal".into();
    }
    let row = crate::m_sessions::cached_session(id);
    let pick = |k: &str| row.as_ref().and_then(|r| r.get(k)).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let name = pick("name").or_else(|| pick("customTitle")).or_else(|| pick("aiTitle")).or_else(|| pick("summary")).or_else(|| pick("firstPrompt"));
    let name = name.unwrap_or_else(|| "New session".into());
    let name: String = name.lines().next().unwrap_or("").chars().take(90).collect();
    name
}

/// Every live session, once each (a re-keyed session is registered under two ids).
pub(crate) fn peers() -> Vec<Peer> {
    let mut seen: Vec<*const Session> = vec![];
    let mut out = vec![];
    for (_, s) in reg_snapshot() {
        let p = Arc::as_ptr(&s);
        if seen.contains(&p) {
            continue;
        }
        seen.push(p);
        let st = s.st.lock();
        if st.exited {
            continue;
        }
        let id = s.current_id(&st);
        let plain = st.is_plain_terminal;
        let agent = if plain { "terminal".to_string() } else { st.runtime.clone().unwrap_or_else(|| "claude".into()) };
        let (busy, attention, project) = (st.cli_busy, st.title_attention, st.project_path.clone());
        drop(st);
        out.push(Peer { state: state_of(&id, busy, attention), name: session_name(&id, plain), project, agent, id });
    }
    out
}

/// The current id of the session started under `launch_id`.
fn caller_id(launch_id: &str) -> Option<String> {
    reg_snapshot().into_iter().find(|(_, s)| s.launch_id == launch_id).map(|(_, s)| {
        let st = s.st.lock();
        s.current_id(&st)
    })
}

fn peer_json(p: &Peer, me: Option<&str>) -> Value {
    let mut v = json!({ "id": p.id, "name": p.name, "project": p.project, "agent": p.agent, "state": p.state });
    if me == Some(p.id.as_str()) {
        v["you"] = json!(true);
    }
    v
}

// ---------------------------------------------------------------------------
// MCP

fn tools() -> Value {
    json!([
        {
            "name": "list_sessions",
            "description": "List every session open in Relay (other Claude Code chats, other agents and terminals) with what each is doing now: working, needs_you (waiting for the user, e.g. a permission prompt) or idle. Your own session is marked you: true.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "read_session",
            "description": "The last answer another Relay session gave, to see what it did or found.",
            "inputSchema": { "type": "object", "properties": { "session_id": { "type": "string", "description": "An id from list_sessions." } }, "required": ["session_id"] }
        },
        {
            "name": "wait_for_sessions",
            "description": "Wait until the other Relay sessions have finished working (all idle or waiting for the user). Use it before anything that must happen after other sessions are done. Waits up to 4 minutes per call; if done is false, call it again.",
            "inputSchema": { "type": "object", "properties": {
                "session_ids": { "type": "array", "items": { "type": "string" }, "description": "Only these sessions. Default: every other session." },
                "max_wait_seconds": { "type": "integer", "description": "At most 240 (the default)." }
            } }
        },
        {
            "name": "shutdown_when_all_finish",
            "description": "Turn on (or off) Relay's 'Shut down when all sessions finish' switch. Relay then watches every session, including this one, and once all have finished it shows the user a 60-second countdown they can cancel, then shuts the computer down. Use this whenever the user asks to shut down, turn off or power off the PC after work is done, instead of running a shutdown command yourself.",
            "inputSchema": { "type": "object", "properties": { "enabled": { "type": "boolean", "description": "true to turn on (default), false to turn off." } } }
        }
    ])
}

fn text_result(text: String, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn describe(list: &[Peer], me: Option<&str>) -> String {
    let rows: Vec<Value> = list.iter().map(|p| peer_json(p, me)).collect();
    serde_json::to_string_pretty(&rows).unwrap_or_default()
}

fn wait_for(me: Option<String>, only: Option<Vec<String>>, max: u64) -> Value {
    if let Some(m) = &me {
        WAITING.lock().insert(m.clone());
    }
    let start = Instant::now();
    let mut quiet_since: Option<Instant> = None;
    let result = loop {
        let others: Vec<Peer> = peers()
            .into_iter()
            .filter(|p| Some(&p.id) != me.as_ref())
            .filter(|p| only.as_ref().map(|o| o.contains(&p.id)).unwrap_or(true))
            .collect();
        let working = others.iter().filter(|p| p.state == "working").count();
        if working == 0 {
            let since = *quiet_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(QUIET_SECS) || others.is_empty() {
                break (true, others);
            }
        } else {
            quiet_since = None;
        }
        if start.elapsed() >= Duration::from_secs(max) {
            break (false, others);
        }
        std::thread::sleep(Duration::from_millis(if cfg!(test) { 20 } else { 1000 }));
    };
    if let Some(m) = &me {
        WAITING.lock().remove(m);
    }
    let (done, others) = result;
    let head = if done {
        "done: true. No other session is working now.".to_string()
    } else {
        format!("done: false. Still working after {}s: call wait_for_sessions again.", start.elapsed().as_secs())
    };
    text_result(format!("{head}\n{}", describe(&others, me.as_deref())), false)
}

fn call_tool(launch_id: &str, name: &str, args: &Value) -> Value {
    let me = caller_id(launch_id);
    match name {
        "list_sessions" => text_result(describe(&peers(), me.as_deref()), false),
        "read_session" => {
            let id = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let Some(row) = crate::m_sessions::cached_session(&id) else {
                return text_result(format!("No session {id:?} with a conversation in Relay."), true);
            };
            match crate::m_harnesses::viewer_entries(&row) {
                Ok(e) => {
                    let (text, cut) = crate::m_sessions::last_assistant_message(&e, 6000);
                    let text = if text.is_empty() { "(no answer yet)".to_string() } else { text };
                    text_result(if cut { format!("{text}\n…(cut)") } else { text }, false)
                }
                Err(e) => text_result(e, true),
            }
        }
        "wait_for_sessions" => {
            let only = args.get("session_ids").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>()).filter(|v| !v.is_empty());
            let max = args.get("max_wait_seconds").and_then(|v| v.as_u64()).unwrap_or(WAIT_MAX_SECS).clamp(1, WAIT_MAX_SECS);
            wait_for(me, only, max)
        }
        "shutdown_when_all_finish" => {
            let on = args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
            set_armed(on);
            let msg = if on {
                "Relay's 'Shut down when all sessions finish' switch is on. Relay shuts the computer down after every session, this one included, has finished and a 60-second countdown the user can cancel. You do not need to do anything else; just finish your work."
            } else {
                "The shutdown switch is off."
            };
            text_result(msg.into(), false)
        }
        _ => text_result(format!("Unknown tool {name}"), true),
    }
}

/// One JSON-RPC message; None for a notification (no answer).
pub(crate) fn handle_rpc(launch_id: &str, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let v = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-03-26");
            json!({ "protocolVersion": v, "capabilities": { "tools": {} }, "serverInfo": { "name": "relay", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Relay runs several agent sessions side by side. Use these tools to see the other sessions, wait for them, or have Relay shut the PC down once all have finished." })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            call_tool(launch_id, name, params.get("arguments").unwrap_or(&Value::Null))
        }
        _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("Method not found: {method}") } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn respond(s: &mut TcpStream, status: &str, body: &str) {
    let ct = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    let _ = write!(s, "HTTP/1.1 {status}\r\n{ct}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = s.flush();
}

fn serve(mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let mut r = BufReader::new(match s.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    });
    let mut line = String::new();
    if r.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    // /mcp/<secret>/<launch id>
    let mut seg = path.trim_start_matches('/').splitn(3, '/');
    let ok_path = seg.next() == Some("mcp") && seg.next() == Some(secret());
    let launch_id = seg.next().unwrap_or("").to_string();
    if !ok_path || launch_id.is_empty() {
        return respond(&mut s, "404 Not Found", "");
    }
    match method.as_str() {
        "POST" => {}
        "DELETE" => return respond(&mut s, "200 OK", ""),
        _ => return respond(&mut s, "405 Method Not Allowed", ""),
    }
    if len > 4 * 1024 * 1024 {
        return respond(&mut s, "413 Payload Too Large", "");
    }
    let mut body = vec![0u8; len];
    if r.read_exact(&mut body).is_err() {
        return;
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return respond(&mut s, "400 Bad Request", r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#);
    };
    let answer = match &msg {
        Value::Array(batch) => {
            let out: Vec<Value> = batch.iter().filter_map(|m| handle_rpc(&launch_id, m)).collect();
            if out.is_empty() { None } else { Some(Value::Array(out)) }
        }
        m => handle_rpc(&launch_id, m),
    };
    match answer {
        Some(a) => respond(&mut s, "200 OK", &a.to_string()),
        None => respond(&mut s, "202 Accepted", ""),
    }
}

fn port() -> Option<u16> {
    *PORT.get_or_init(|| {
        clean_stale();
        let same = BEFORE.lock().take().and_then(|p| (0..20).find_map(|_| TcpListener::bind(("127.0.0.1", p)).map_err(|_| std::thread::sleep(Duration::from_millis(100))).ok()));
        let l = match same.map(Ok).unwrap_or_else(|| TcpListener::bind("127.0.0.1:0")) {
            Ok(l) => l,
            Err(e) => {
                log::error!("[peers] could not listen: {e}");
                return None;
            }
        };
        let port = l.local_addr().ok()?.port();
        let _ = std::thread::Builder::new().name("relay-mcp".into()).spawn(move || {
            for c in l.incoming().flatten() {
                let _ = std::thread::Builder::new().name("relay-mcp-conn".into()).spawn(move || serve(c));
            }
        });
        log::info!("[peers] Relay MCP server on 127.0.0.1:{port}");
        Some(port)
    })
}

fn config_dir() -> PathBuf {
    crate::util::data_dir().join("mcp")
}

/// Leftover config files from earlier runs (their port and secret are dead).
pub(crate) fn clean_stale() {
    let _ = std::fs::remove_dir_all(config_dir());
}

/// The --mcp-config file for a Claude session started under `launch_id`.
pub(crate) fn config_for(launch_id: &str) -> Option<String> {
    if std::env::var_os("RELAY_NO_PEERS_MCP").is_some() || !launch_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let port = port()?;
    let dir = config_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join(format!("{launch_id}.json"));
    let cfg = json!({ "mcpServers": { "relay": { "type": "http", "url": format!("http://127.0.0.1:{port}/mcp/{}/{launch_id}", secret()) } } });
    std::fs::write(&file, cfg.to_string()).ok()?;
    Some(file.to_string_lossy().into_owned())
}

pub(crate) fn forget(launch_id: &str) {
    let _ = std::fs::remove_file(config_dir().join(format!("{launch_id}.json")));
    WAITING.lock().remove(launch_id);
}

// ---------------------------------------------------------------------------
// Shut down when all sessions finish

const SD_QUIET_SECS: u64 = 15;

fn countdown_secs() -> u64 {
    std::env::var("RELAY_SHUTDOWN_COUNTDOWN").ok().and_then(|v| v.parse().ok()).unwrap_or(60)
}

#[derive(Default)]
struct Sd {
    armed: bool,
    quiet_since: Option<Instant>,
    deadline: Option<Instant>,
    last: String,
    ticking: bool,
}
static SD: Lazy<Mutex<Sd>> = Lazy::new(|| Mutex::new(Sd::default()));

fn sd_state(sd: &Sd, list: &[Peer]) -> Value {
    let working = list.iter().filter(|p| p.state == "working").count();
    let needs = list.iter().filter(|p| p.state == "needs_you").count();
    let left = sd.deadline.map(|d| d.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64);
    json!({ "armed": sd.armed, "countdown": left, "working": working, "needsYou": needs })
}

fn emit_state(sd: &mut Sd, v: Value) {
    let s = v.to_string();
    if s != sd.last {
        sd.last = s;
        send("rl-shutdown-state", json!([v]));
    }
}

pub(crate) fn shutdown_state() -> Value {
    let list = peers();
    let sd = SD.lock();
    sd_state(&sd, &list)
}

pub(crate) fn set_armed(on: bool) -> Value {
    let list = peers();
    let mut sd = SD.lock();
    sd.armed = on;
    sd.quiet_since = None;
    sd.deadline = None;
    log::info!("[shutdown] switch {}", if on { "on" } else { "off" });
    let v = sd_state(&sd, &list);
    emit_state(&mut sd, v.clone());
    if on && !sd.ticking {
        sd.ticking = true;
        let _ = std::thread::Builder::new().name("relay-shutdown".into()).spawn(|| loop {
            std::thread::sleep(Duration::from_millis(500));
            if !tick() {
                SD.lock().ticking = false;
                break;
            }
        });
    }
    v
}

/// One step of the switch; false once it is off.
fn tick() -> bool {
    let list = peers();
    let mut sd = SD.lock();
    if !sd.armed {
        return false;
    }
    let busy = list.iter().any(|p| p.state != "idle");
    if busy {
        sd.quiet_since = None;
        sd.deadline = None;
    } else {
        let since = *sd.quiet_since.get_or_insert_with(Instant::now);
        if sd.deadline.is_none() && since.elapsed() >= Duration::from_secs(SD_QUIET_SECS) {
            sd.deadline = Some(Instant::now() + Duration::from_secs(countdown_secs()));
            log::info!("[shutdown] every session finished: counting down");
        }
    }
    let v = sd_state(&sd, &list);
    emit_state(&mut sd, v);
    if sd.deadline.map(|d| Instant::now() >= d).unwrap_or(false) {
        sd.armed = false;
        sd.deadline = None;
        let v = sd_state(&sd, &list);
        emit_state(&mut sd, v);
        drop(sd);
        power_off();
        return false;
    }
    true
}

fn power_off() {
    if std::env::var_os("RELAY_SHUTDOWN_DRY_RUN").is_some() {
        log::info!("[shutdown] dry run: would shut down now");
        send("rl-shutdown-state", json!([{ "armed": false, "countdown": null, "dryRun": true }]));
        return;
    }
    log::info!("[shutdown] shutting the computer down");
    #[cfg(windows)]
    let r = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("shutdown").args(["/s", "/t", "0"]).creation_flags(0x0800_0000).spawn()
    };
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("osascript").args(["-e", "tell application \"System Events\" to shut down"]).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("systemctl").arg("poweroff").spawn();
    if let Err(e) = r {
        log::error!("[shutdown] failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_basics() {
        let init = handle_rpc("x", &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } })).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(handle_rpc("x", &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let list = handle_rpc("x", &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["list_sessions", "read_session", "wait_for_sessions", "shutdown_when_all_finish"]);
        let bad = handle_rpc("x", &json!({ "jsonrpc": "2.0", "id": 3, "method": "nope" })).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
    }

    #[test]
    fn waiting_counts_as_idle() {
        assert_eq!(state_of("w1", true, false), "working");
        WAITING.lock().insert("w1".into());
        assert_eq!(state_of("w1", true, false), "idle");
        WAITING.lock().remove("w1");
        assert_eq!(state_of("w1", false, true), "needs_you");
    }

    #[test]
    fn wait_returns_at_once_with_nothing_else_running() {
        let r = wait_for(Some("me-test".into()), Some(vec!["nobody".into()]), 5);
        assert!(r["content"][0]["text"].as_str().unwrap().starts_with("done: true"));
        assert!(!WAITING.lock().contains("me-test"));
    }

    #[test]
    fn http_round_trip() {
        let port = port().unwrap();
        let body = r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "POST /mcp/{}/abc HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", secret(), body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.contains("shutdown_when_all_finish"));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "POST /mcp/wrong/abc HTTP/1.1\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 404"), "{out}");
    }
}
