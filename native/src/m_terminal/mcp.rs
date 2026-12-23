// Port of src/mcp-bridge.js: a per-session WebSocket MCP server, so the Claude
// CLI (started with --ide) sends openDiff / openFile / close_tab /
// closeAllDiffTabs / getDiagnostics to Relay's file panel instead of an IDE.
//
// One thread accepts connections; each connection gets a thread that reads
// with a short timeout and in between writes what other threads queued for it
// (a diff answered by the user arrives from the page, on another thread).
use super::send;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::handshake::server::{Request, Response};
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::CloseFrame;
use tungstenite::{Error as WsError, Message};

struct Pending {
    diff_id: String,
    rpc_id: Value,
    tab_name: Value,
}

enum Out {
    Text(String),
    Close,
}

struct Inner {
    session_id: String,
    /// The live connection: (its number, where to queue messages for it).
    ws: Option<(u64, Sender<Out>)>,
    /// openDiff calls waiting for the user, in the order they came.
    pending: Vec<Pending>,
}

struct Entry {
    port: u16,
    auth_token: String,
    lock_file: PathBuf,
    stop: AtomicBool,
    inner: Mutex<Inner>,
}

static SERVERS: Lazy<Mutex<HashMap<String, Arc<Entry>>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static CONN_SEQ: AtomicU64 = AtomicU64::new(1);

fn ide_dir() -> PathBuf {
    crate::util::home().join(".claude").join("ide")
}

const PROTOCOL_VERSION: &str = "2025-03-26";

fn mcp_tools() -> Value {
    json!([
        {
            "name": "openDiff",
            "description": "Open a diff view for a file edit",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "old_file_path": { "type": "string" },
                    "new_file_path": { "type": "string" },
                    "new_file_contents": { "type": "string" },
                    "tab_name": { "type": "string" }
                },
                "required": ["old_file_path", "new_file_path", "new_file_contents", "tab_name"]
            }
        },
        {
            "name": "openFile",
            "description": "Open a file in the editor",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filePath": { "type": "string" },
                    "preview": { "type": "boolean" },
                    "startText": { "type": "string" },
                    "endText": { "type": "string" },
                    "selectToEndOfLine": { "type": "boolean" },
                    "makeFrontmost": { "type": "boolean" }
                },
                "required": ["filePath"]
            }
        },
        {
            "name": "close_tab",
            "description": "Close a specific diff tab by name",
            "inputSchema": { "type": "object", "properties": { "tab_name": { "type": "string" } }, "required": ["tab_name"] }
        },
        {
            "name": "closeAllDiffTabs",
            "description": "Close all open diff tabs",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "getDiagnostics",
            "description": "Get diagnostics for a file",
            "inputSchema": { "type": "object", "properties": { "uri": { "type": "string" } } }
        }
    ])
}

fn rpc_result(id: &Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}
fn rpc_error(id: &Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

impl Entry {
    fn session_id(&self) -> String {
        self.inner.lock().session_id.clone()
    }
    /// Queue a message for the connected CLI; dropped when none is connected (JS: readyState !== OPEN).
    fn send_raw(&self, s: String) {
        if let Some((_, tx)) = &self.inner.lock().ws {
            let _ = tx.send(Out::Text(s));
        }
    }
    fn send_result(&self, id: &Value, result: Value) {
        self.send_raw(rpc_result(id, result));
    }
    fn send_error(&self, id: &Value, code: i64, msg: &str) {
        self.send_raw(rpc_error(id, code, msg));
    }
}

fn text_content(t: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": t }] })
}

fn handle_message(entry: &Entry, raw: &str) {
    let msg: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => {
            log::warn!("[mcp] Received invalid JSON");
            return;
        }
    };
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if id.is_null() {
        if method == "notifications/initialized" {
            log::info!("[mcp] session={} CLI initialized", entry.session_id());
        }
        return;
    }
    match method {
        "initialize" => entry.send_result(
            &id,
            json!({ "protocolVersion": PROTOCOL_VERSION, "capabilities": { "tools": {} }, "serverInfo": { "name": "Relay", "version": "1.0.0" } }),
        ),
        "tools/list" => entry.send_result(&id, json!({ "tools": mcp_tools() })),
        "tools/call" => handle_tool_call(entry, &id, msg.get("params").unwrap_or(&Value::Null)),
        _ => {
            log::debug!("[mcp] session={} unhandled method: {method}", entry.session_id());
            entry.send_error(&id, -32601, &format!("Method not found: {method}"));
        }
    }
}

fn arg_str<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(|v| v.as_str())
}

fn handle_tool_call(entry: &Entry, rpc_id: &Value, params: &Value) {
    let tool = params.get("name").and_then(|v| v.as_str());
    let empty = json!({});
    let args = match params.get("arguments") {
        Some(a) if crate::util::truthy(a) => a,
        _ => &empty,
    };
    match tool {
        Some("openDiff") => {
            let old_path = args.get("old_file_path").cloned().unwrap_or(Value::Null);
            let old_content = arg_str(args, "old_file_path").and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_else(|| {
                log::debug!("[mcp] Could not read {old_path} — treating as new file");
                String::new()
            });
            let diff_id = uuid::Uuid::new_v4().to_string();
            let tab_name = args.get("tab_name").cloned().unwrap_or(Value::Null);
            let sid = {
                let mut g = entry.inner.lock();
                g.pending.push(Pending { diff_id: diff_id.clone(), rpc_id: rpc_id.clone(), tab_name: tab_name.clone() });
                g.session_id.clone()
            };
            send(
                "mcp-open-diff",
                json!([sid, diff_id, {
                    "oldFilePath": old_path,
                    "oldContent": old_content,
                    "newContent": args.get("new_file_contents").cloned().unwrap_or(Value::Null),
                    "tabName": tab_name,
                }]),
            );
            // answered by resolve_pending_diff (or close_tab / closeAllDiffTabs)
        }
        Some("openFile") => {
            let fp = args.get("filePath").cloned().unwrap_or(Value::Null);
            let content = arg_str(args, "filePath").and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            let nonempty = |k: &str| match args.get(k) {
                Some(v) if crate::util::truthy(v) => v.clone(),
                _ => json!(""),
            };
            let preview = match args.get("preview") {
                Some(v) if !v.is_null() => v.clone(),
                _ => json!(false),
            };
            send(
                "mcp-open-file",
                json!([entry.session_id(), { "filePath": fp, "content": content, "preview": preview, "startText": nonempty("startText"), "endText": nonempty("endText") }]),
            );
            entry.send_result(rpc_id, text_content("ok"));
        }
        Some("close_tab") => {
            let tab = args.get("tab_name").cloned().unwrap_or(Value::Null);
            log::debug!("[mcp] session={} close_tab: {tab}", entry.session_id());
            let found = {
                let mut g = entry.inner.lock();
                match g.pending.iter().position(|p| p.tab_name == tab) {
                    Some(i) => Some((g.pending.remove(i), g.session_id.clone())),
                    None => None,
                }
            };
            let answer = found.map(|(p, sid)| {
                send("mcp-close-tab", json!([sid, p.diff_id]));
                p.rpc_id
            });
            entry.send_result(rpc_id, text_content("ok"));
            // the diff's own answer (closed as-is) follows, as the awaited promise resumes after this
            if let Some(id) = answer {
                entry.send_result(&id, text_content("TAB_CLOSED"));
            }
        }
        Some("closeAllDiffTabs") => {
            log::debug!("[mcp] session={} closeAllDiffTabs", entry.session_id());
            let (all, sid) = {
                let mut g = entry.inner.lock();
                (std::mem::take(&mut g.pending), g.session_id.clone())
            };
            send("mcp-close-all-diffs", json!([sid]));
            entry.send_result(rpc_id, text_content("ok"));
            for p in all {
                entry.send_result(&p.rpc_id, text_content("TAB_CLOSED"));
            }
        }
        Some("getDiagnostics") => entry.send_result(rpc_id, text_content("[]")),
        other => {
            let name = match other {
                Some(s) => s.to_string(),
                None => "undefined".into(),
            };
            entry.send_error(rpc_id, -32602, &format!("Unknown tool: {name}"));
        }
    }
}

fn diff_answer(action: &str, content: &Value) -> Value {
    match action {
        "accept-edited" => {
            let mut second = json!({ "type": "text" });
            if !content.is_null() {
                second["text"] = content.clone();
            }
            json!({ "content": [{ "type": "text", "text": "FILE_SAVED" }, second] })
        }
        "accept" => text_content("TAB_CLOSED"),
        _ => text_content("DIFF_REJECTED"),
    }
}

/// Start an MCP WebSocket server for a session. Returns (port, authToken).
pub fn start_server(session_id: &str, workspace_folders: Vec<String>) -> Result<(u16, String), String> { start_at(session_id, workspace_folders, 0, uuid::Uuid::new_v4().to_string()) }
/// Where Claude finds the server of a session, to open it there again after a restart.
pub fn place_of(session_id: &str) -> Option<(u16, String)> { SERVERS.lock().get(session_id).map(|e| (e.port, e.auth_token.clone())) }
pub fn start_at(session_id: &str, workspace_folders: Vec<String>, port: u16, auth_token: String) -> Result<(u16, String), String> {
    std::fs::create_dir_all(ide_dir()).map_err(|e| e.to_string())?;
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let lock_file = ide_dir().join(format!("{port}.lock"));
    let lock = json!({
        "pid": std::process::id(),
        "workspaceFolders": workspace_folders,
        "ideName": "Relay",
        "transport": "ws",
        "runningInWindows": false,
        "authToken": auth_token,
    });
    write_private(&lock_file, &lock.to_string()).map_err(|e| e.to_string())?;

    let entry = Arc::new(Entry {
        port,
        auth_token: auth_token.clone(),
        lock_file,
        stop: AtomicBool::new(false),
        inner: Mutex::new(Inner { session_id: session_id.to_string(), ws: None, pending: vec![] }),
    });
    let e2 = entry.clone();
    std::thread::Builder::new()
        .name(format!("mcp-accept-{port}"))
        .spawn(move || accept_loop(listener, e2))
        .map_err(|e| e.to_string())?;
    if let Some(old) = SERVERS.lock().insert(session_id.to_string(), entry) {
        stop_entry(&old);
    }
    log::info!("[mcp] session={session_id} server started on port {port}");
    Ok((port, auth_token))
}

/// The lock file holds the auth token: readable by the user only.
pub(super) fn write_private(path: &std::path::Path, data: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        return f.write_all(data.as_bytes());
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)
    }
}

fn accept_loop(listener: TcpListener, entry: Arc<Entry>) {
    for stream in listener.incoming() {
        if entry.stop.load(Ordering::SeqCst) {
            break;
        }
        match stream {
            Ok(s) => {
                let e = entry.clone();
                let _ = std::thread::Builder::new().name(format!("mcp-conn-{}", entry.port)).spawn(move || connection(s, e));
            }
            Err(err) => log::error!("[mcp] session={} server error: {err}", entry.session_id()),
        }
    }
}

fn connection(stream: TcpStream, entry: Arc<Entry>) {
    let _ = stream.set_nodelay(true);
    let mut authed = false;
    let token = entry.auth_token.clone();
    let cb = |req: &Request, mut resp: Response| {
        authed = req.headers().get("x-claude-code-ide-authorization").and_then(|v| v.to_str().ok()) == Some(token.as_str());
        // handleProtocols: answer 'mcp' when the client offers it
        let offers_mcp = req
            .headers()
            .get_all("sec-websocket-protocol")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>())
            .any(|p| p == "mcp");
        if offers_mcp {
            resp.headers_mut().insert("sec-websocket-protocol", "mcp".parse().unwrap());
        }
        Ok(resp)
    };
    let mut ws = match tungstenite::accept_hdr(stream, cb) {
        Ok(ws) => ws,
        Err(e) => {
            log::debug!("[mcp] handshake failed: {e}");
            return;
        }
    };
    let sid = entry.session_id();
    if !authed {
        log::warn!("[mcp] session={sid} rejected connection: bad auth");
        let _ = ws.close(Some(CloseFrame { code: CloseCode::from(4001), reason: "Unauthorized".into() }));
        let _ = ws.flush();
        return;
    }
    if entry.stop.load(Ordering::SeqCst) {
        return;
    }
    log::info!("[mcp] session={sid} CLI connected on port {}", entry.port);
    let (tx, rx): (Sender<Out>, Receiver<Out>) = channel();
    let me = CONN_SEQ.fetch_add(1, Ordering::SeqCst);
    {
        let mut g = entry.inner.lock();
        // close any previous connection
        if let Some((_, old)) = g.ws.take() {
            let _ = old.send(Out::Close);
        }
        g.ws = Some((me, tx));
    }
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(15)));
    let mut closing = false;
    loop {
        // what other threads queued for the CLI
        loop {
            match rx.try_recv() {
                Ok(Out::Text(s)) => {
                    if !closing && ws.send(Message::text(s)).is_err() {
                        closing = true;
                    }
                }
                Ok(Out::Close) => {
                    if !closing {
                        let _ = ws.close(None);
                        closing = true;
                    }
                }
                Err(_) => break,
            }
        }
        if entry.stop.load(Ordering::SeqCst) && !closing {
            let _ = ws.close(None);
            closing = true;
        }
        let _ = ws.flush();
        match ws.read() {
            Ok(Message::Text(t)) => handle_message(&entry, t.as_str()),
            Ok(Message::Binary(b)) => handle_message(&entry, &String::from_utf8_lossy(&b)),
            Ok(Message::Close(_)) => closing = true,
            Ok(_) => {}
            Err(WsError::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(WsError::ConnectionClosed) | Err(WsError::AlreadyClosed) => break,
            Err(e) => {
                log::debug!("[mcp] session={} ws error: {e}", entry.session_id());
                break;
            }
        }
    }
    let mut g = entry.inner.lock();
    if matches!(&g.ws, Some((n, _)) if *n == me) {
        g.ws = None;
    }
    log::debug!("[mcp] session={} CLI disconnected", g.session_id);
}

fn stop_entry(entry: &Arc<Entry>) {
    entry.stop.store(true, Ordering::SeqCst);
    {
        let mut g = entry.inner.lock();
        // JS resolves them as accepted, but the socket is already closing: nothing reaches the CLI
        g.pending.clear();
        if let Some((_, tx)) = g.ws.take() {
            let _ = tx.send(Out::Close);
        }
    }
    // wake the blocking accept() so its thread ends
    let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], entry.port)), Duration::from_millis(200));
    let _ = std::fs::remove_file(&entry.lock_file);
}

/// Shut down the MCP server for a session.
pub fn shutdown_server(session_id: &str) {
    let e = SERVERS.lock().remove(session_id);
    if let Some(e) = e {
        stop_entry(&e);
    }
}

/// Shut down every MCP server (app quit).
pub fn shutdown_all() {
    let all: Vec<Arc<Entry>> = SERVERS.lock().drain().map(|(_, e)| e).collect();
    for e in all {
        stop_entry(&e);
    }
}

/// The page answered a diff: 'accept' | 'accept-edited' | 'reject'.
pub fn resolve_pending_diff(session_id: &str, diff_id: &str, action: &str, edited: &Value) {
    let Some(entry) = SERVERS.lock().get(session_id).cloned() else { return };
    let p = {
        let mut g = entry.inner.lock();
        match g.pending.iter().position(|p| p.diff_id == diff_id) {
            Some(i) => g.pending.remove(i),
            None => return,
        }
    };
    entry.send_result(&p.rpc_id, diff_answer(action, edited));
}

/// Re-key a server when the session id changes (fork, plan accept).
pub fn rekey(old_id: &str, new_id: &str) {
    let mut m = SERVERS.lock();
    if let Some(e) = m.remove(old_id) {
        e.inner.lock().session_id = new_id.to_string();
        m.insert(new_id.to_string(), e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        assert_eq!(diff_answer("accept", &Value::Null)["content"][0]["text"], "TAB_CLOSED");
        assert_eq!(diff_answer("reject", &Value::Null)["content"][0]["text"], "DIFF_REJECTED");
        let a = diff_answer("accept-edited", &json!("new"));
        assert_eq!(a["content"][1]["text"], "new");
        assert_eq!(rpc_error(&json!(3), -32601, "x"), r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"x"}}"#); // JSON.stringify order
    }

    /// The JSON-RPC handling without a socket: a fake connection collects what is sent.
    #[test]
    fn rpc_flow() {
        let (tx, rx) = channel();
        let e = Entry {
            port: 0,
            auth_token: "t".into(),
            lock_file: PathBuf::new(),
            stop: AtomicBool::new(false),
            inner: Mutex::new(Inner { session_id: "s1".into(), ws: Some((1, tx)), pending: vec![] }),
        };
        let next = || match rx.try_recv() {
            Ok(Out::Text(s)) => serde_json::from_str::<Value>(&s).unwrap(),
            _ => Value::Null,
        };
        handle_message(&e, r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        assert_eq!(next()["result"]["serverInfo"]["name"], "Relay");
        handle_message(&e, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        handle_message(&e, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        assert_eq!(next()["result"]["tools"].as_array().unwrap().len(), 5);
        handle_message(&e, r#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#);
        assert_eq!(next()["error"]["code"], -32601);
        handle_message(&e, r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"openDiff","arguments":{"old_file_path":"Z:/nonexistent/x","new_file_contents":"n","tab_name":"T"}}}"#);
        assert!(next().is_null()); // waits for the user
        assert_eq!(e.inner.lock().pending.len(), 1);
        handle_message(&e, r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"close_tab","arguments":{"tab_name":"T"}}}"#);
        assert_eq!(next()["id"], 5);
        let diff = next();
        assert_eq!(diff["id"], 4);
        assert_eq!(diff["result"]["content"][0]["text"], "TAB_CLOSED");
        handle_message(&e, r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"bogus"}}"#);
        assert_eq!(next()["error"]["message"], "Unknown tool: bogus");
    }

    /// A real socket: wrong token is refused with 4001, the right one gets answers.
    #[test]
    fn websocket_server() {
        let e = Arc::new(Entry {
            port: 0,
            auth_token: "secret".into(),
            lock_file: PathBuf::new(),
            stop: AtomicBool::new(false),
            inner: Mutex::new(Inner { session_id: "s2".into(), ws: None, pending: vec![] }),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let e2 = e.clone();
        std::thread::spawn(move || accept_loop(listener, e2));
        let req = |tok: &str| {
            let mut r = tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{port}")).unwrap();
            r.headers_mut().insert("x-claude-code-ide-authorization", tok.parse().unwrap());
            r.headers_mut().insert("sec-websocket-protocol", "mcp".parse().unwrap());
            r
        };
        let (mut bad, _) = tungstenite::connect(req("wrong")).unwrap();
        match bad.read() {
            Ok(Message::Close(Some(f))) => assert_eq!(u16::from(f.code), 4001),
            other => panic!("expected close, got {other:?}"),
        }
        let (mut ws, resp) = tungstenite::connect(req("secret")).unwrap();
        assert_eq!(resp.headers().get("sec-websocket-protocol").unwrap(), "mcp");
        ws.send(Message::text(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"getDiagnostics"}}"#)).unwrap();
        let m = ws.read().unwrap();
        let v: Value = serde_json::from_str(m.to_text().unwrap()).unwrap();
        assert_eq!(v["id"], 7);
        assert_eq!(v["result"]["content"][0]["text"], "[]");
        e.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", port));
    }
}
