// OpenCode harness (port of src/harnesses/opencode.js).
//
// Sessions live in SQLite (opencode.db, read-only here); each session gets a virtual
// transcript path "<db>::<sessionId>" whose stat comes from session.time_updated.
use super::io::{self, tstr, truthy};
use super::{FStat, Harness, Sess};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct OpenCode;
const PREFIX: &str = "opencode/";
const SEP: &str = "::";
static DB_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^opencode(-[\w.-]+)?\.db$").unwrap());
static MATCH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"opencode[^\\/]*\.db::").unwrap());
static WATCH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^opencode(-[\w.-]+)?\.db(-wal)?$").unwrap());

fn data_dir() -> PathBuf {
    io::env_path("XDG_DATA_HOME").unwrap_or_else(|| crate::util::home().join(".local").join("share")).join("opencode")
}
fn db_files() -> Vec<String> {
    if let Some(p) = io::env_path("OPENCODE_DB") {
        return if p.exists() { vec![p.to_string_lossy().into_owned()] } else { vec![] };
    }
    let d = data_dir();
    match std::fs::read_dir(&d) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| DB_RE.is_match(f))
            .map(|f| d.join(f).to_string_lossy().into_owned())
            .collect(),
        Err(_) => vec![],
    }
}

fn pj(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(o) => o.clone(),
    }
}
fn win_path(p: Option<&Value>) -> Option<String> {
    let s = p.filter(|v| truthy(Some(v))).map(io::js_string)?;
    Some(if cfg!(windows) { s.replace('/', "\\") } else { s })
}

#[derive(Clone)]
struct SessRow {
    id: String,
    v: u8,
    directory: Option<String>,
    title: String,
    created: Value,
    updated: Value,
    archived: bool,
    revert: Value,
}

static LIST: Lazy<Mutex<HashMap<String, (Instant, HashMap<String, SessRow>)>>> = Lazy::new(|| Mutex::new(HashMap::new()));

fn sessions_in(file: &str) -> HashMap<String, SessRow> {
    if let Some((at, rows)) = LIST.lock().get(file) {
        if at.elapsed().as_millis() < 1500 {
            return rows.clone();
        }
    }
    let mut out = HashMap::new();
    if let Some(db) = io::open_ro(Path::new(file), 5000) {
        let t = io::tables_of(&db);
        for (table, v) in [("session", 1u8), ("session_v2", 2u8)] {
            if !t.contains(table) {
                continue;
            }
            for r in io::sqlite_rows(&db, &format!("SELECT * FROM {table}"), &[]).unwrap_or_default() {
                if truthy(r.get("parent_id")) {
                    continue;
                }
                let id = io::js_string_or_empty(r.get("id"));
                let updated = if truthy(r.get("time_updated")) { r["time_updated"].clone() } else { r.get("time_created").cloned().unwrap_or(Value::Null) };
                out.insert(
                    id.clone(),
                    SessRow {
                        id,
                        v,
                        directory: win_path(r.get("directory")),
                        title: r.get("title").filter(|x| truthy(Some(x))).map(io::js_string).unwrap_or_default(),
                        created: r.get("time_created").cloned().unwrap_or(Value::Null),
                        updated,
                        archived: truthy(r.get("time_archived")),
                        revert: pj(r.get("revert")),
                    },
                );
            }
        }
    }
    LIST.lock().insert(file.to_string(), (Instant::now(), out.clone()));
    out
}
fn split(p: &str) -> Option<(&str, &str)> {
    let i = p.rfind(SEP)?;
    Some((&p[..i], &p[i + SEP.len()..]))
}
fn session_of(p: &str) -> Option<SessRow> {
    let (f, sid) = split(p)?;
    sessions_in(f).get(sid).cloned()
}

fn content_text(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x.get("type").and_then(|t| t.as_str()) {
                Some("text") => io::js_string_or_empty(x.get("text")),
                Some("file") => format!("[file {}]", if truthy(x.get("uri")) { io::js_string(&x["uri"]) } else { String::new() }),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
fn s_or(v: Option<&Value>, d: &str) -> Value {
    if truthy(v) { v.unwrap().clone() } else { json!(d) }
}
fn part(p: &Value, v2: bool) -> Value {
    match p.get("type").and_then(|t| t.as_str()) {
        Some("text") => json!({ "kind": "text", "text": s_or(p.get("text"), "") }),
        Some("reasoning") => json!({ "kind": "thinking", "text": s_or(p.get("text"), "") }),
        Some("tool") => {
            let st = p.get("state").filter(|x| truthy(Some(x))).cloned().unwrap_or_else(|| json!({}));
            let status = st.get("status").cloned().unwrap_or(Value::Null);
            let is_err = status.as_str() == Some("error");
            let err = || io::js_string(&s_or(st.get("error"), "error"));
            if v2 {
                let input = { let x = pj(st.get("input")); if truthy(Some(&x)) { x } else if truthy(st.get("input")) { st["input"].clone() } else { json!({}) } };
                json!({ "kind": "tool", "id": p.get("id").cloned().unwrap_or(Value::Null), "name": s_or(p.get("name"), "tool"), "input": input,
                    "status": status, "output": if is_err { err() } else { content_text(st.get("content")) } })
            } else {
                let id = if truthy(p.get("callID")) { p["callID"].clone() } else { p.get("id").cloned().unwrap_or(Value::Null) };
                let output = if is_err { err() } else if let Some(s) = st.get("output").and_then(|x| x.as_str()) { s.to_string() } else { content_text(st.get("output")) };
                json!({ "kind": "tool", "id": id, "name": s_or(p.get("tool"), "tool"), "input": if truthy(st.get("input")) { st["input"].clone() } else { json!({}) },
                    "status": status, "output": output })
            }
        }
        _ => json!({ "kind": "other" }),
    }
}

fn read_msgs(p: &str) -> Vec<Value> {
    let Some((file, sid)) = split(p) else { return vec![] };
    let meta = session_of(p);
    let Some(db) = io::open_ro(Path::new(file), 5000) else { return vec![] };
    let t = io::tables_of(&db);
    let mut msgs: Vec<Value> = vec![];
    if meta.as_ref().map(|m| m.v == 2).unwrap_or(false) && t.contains("session_message") {
        let mut parts: HashMap<String, Vec<Value>> = HashMap::new();
        for r in io::sqlite_rows(&db, "SELECT message_id, ordinal, type, data FROM session_part WHERE session_id = ? ORDER BY message_id, ordinal", &[&sid]).unwrap_or_default() {
            let d = pj(r.get("data"));
            parts.entry(io::js_string_or_empty(r.get("message_id"))).or_default().push(if truthy(Some(&d)) { d } else { json!({}) });
        }
        for r in io::sqlite_rows(&db, "SELECT id, type, time_created, data FROM session_message WHERE session_id = ? ORDER BY seq", &[&sid]).unwrap_or_default() {
            let d = { let x = pj(r.get("data")); if truthy(Some(&x)) { x } else { json!({}) } };
            let id = r.get("id").cloned().unwrap_or(Value::Null);
            let time = r.get("time_created").cloned().unwrap_or(Value::Null);
            match r.get("type").and_then(|x| x.as_str()) {
                Some("user") => msgs.push(json!({ "id": id, "role": "user", "time": time, "text": s_or(d.get("text"), "") })),
                Some("assistant") => {
                    let mut ps = parts.get(&io::js_string(&id)).cloned().unwrap_or_default();
                    match d.get("content") {
                        Some(Value::Array(a)) => ps.extend(a.iter().cloned()),
                        Some(Value::String(s)) => ps.push(json!({ "type": "text", "text": s })),
                        _ => {}
                    }
                    let model = d.get("model").filter(|x| truthy(Some(x))).and_then(|m| m.get("id")).cloned().unwrap_or(Value::Null);
                    let model = if truthy(d.get("model")) { model } else { d.get("model").cloned().unwrap_or(Value::Null) };
                    msgs.push(json!({ "id": id, "role": "assistant", "time": time, "model": model, "parts": ps.iter().map(|x| part(x, true)).collect::<Vec<_>>() }));
                }
                _ => {}
            }
        }
    } else if t.contains("message") {
        let mut parts: HashMap<String, Vec<Value>> = HashMap::new();
        for r in io::sqlite_rows(&db, "SELECT id, message_id, data FROM part WHERE session_id = ? ORDER BY id", &[&sid]).unwrap_or_default() {
            let d = pj(r.get("data"));
            parts.entry(io::js_string_or_empty(r.get("message_id"))).or_default().push(if truthy(Some(&d)) { d } else { json!({}) });
        }
        for r in io::sqlite_rows(&db, "SELECT id, time_created, data FROM message WHERE session_id = ? ORDER BY time_created, id", &[&sid]).unwrap_or_default() {
            let d = { let x = pj(r.get("data")); if truthy(Some(&x)) { x } else { json!({}) } };
            let id = r.get("id").cloned().unwrap_or(Value::Null);
            let ps: Vec<Value> = parts.get(&io::js_string(&id)).cloned().unwrap_or_default().iter().map(|x| part(x, false)).collect();
            let time = r.get("time_created").cloned().unwrap_or(Value::Null);
            match d.get("role").and_then(|x| x.as_str()) {
                Some("user") => {
                    let text = ps.iter().filter(|x| x["kind"] == "text").map(|x| io::js_string_or_empty(x.get("text"))).collect::<Vec<_>>().join("\n");
                    msgs.push(json!({ "id": id, "role": "user", "time": time, "text": text }));
                }
                Some("assistant") => {
                    let model = if truthy(d.get("modelID")) { d["modelID"].clone() } else { Value::Null };
                    msgs.push(json!({ "id": id, "role": "assistant", "time": time, "model": model, "parts": ps }));
                }
                _ => {}
            }
        }
    }
    // an undo that hasn't been committed: messages from revert.messageID on are gone
    if let Some(cut) = meta.as_ref().and_then(|m| m.revert.get("messageID")).filter(|x| truthy(Some(x))) {
        if let Some(i) = msgs.iter().position(|m| m.get("id") == Some(cut)) {
            msgs.truncate(i);
        }
    }
    msgs
}

fn ms_iso(v: &Value) -> String {
    let n = io::num(Some(v));
    io::iso_ms(if n.is_finite() && n != 0.0 { n } else { io::now_ms() })
}

impl Harness for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn label(&self) -> &'static str {
        "OpenCode"
    }
    fn binary(&self) -> &'static str {
        "opencode"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        !db_files().is_empty() || io::on_path(&["opencode"])
    }
    fn sessions_root(&self) -> PathBuf {
        match io::env_path("OPENCODE_DB") {
            Some(p) => p.parent().map(|x| x.to_path_buf()).unwrap_or_default(),
            None => data_dir(),
        }
    }
    fn list_folders(&self) -> Vec<String> {
        if db_files().is_empty() { vec![] } else { vec![format!("{PREFIX}db")] }
    }
    fn folder_path(&self, _f: &str) -> PathBuf {
        self.sessions_root()
    }
    fn list_transcripts(&self, _dir: &Path) -> Vec<String> {
        let mut out = vec![];
        for f in db_files() {
            for s in sessions_in(&f).values() {
                if !s.archived {
                    out.push(format!("{f}{SEP}{}", s.id));
                }
            }
        }
        out
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        split(p).map(|(_, s)| s.to_string())
    }
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        if parts.len() == 1 && WATCH_RE.is_match(&parts[0]) { Some(format!("{PREFIX}db")) } else { None }
    }
    fn virtual_stat(&self, p: &str) -> Option<Option<FStat>> {
        if !(p.contains(SEP) && MATCH_RE.is_match(p)) {
            return None;
        }
        Some(session_of(p).map(|s| {
            let m = { let n = io::num(Some(&s.updated)); if n.is_finite() { n } else { 0.0 } };
            let b = { let n = io::num(Some(&s.created)); if n.is_finite() { n } else { 0.0 } };
            FStat { mtime_ms: m, birth_ms: b, size: m.max(0.0) as u64 }
        }))
    }
    fn virtual_folder_mtime(&self, dir: &Path) -> Option<f64> {
        if !io::same_path(dir, &self.sessions_root()) {
            return None;
        }
        let mut m: f64 = 0.0;
        for f in db_files() {
            for x in [f.clone(), format!("{f}-wal")] {
                if let Some(s) = io::fs_stat(Path::new(&x)) {
                    m = m.max(s.mtime_ms);
                }
            }
        }
        Some(m)
    }
    fn read_entries(&self, p: &str) -> Result<Vec<Value>, String> {
        Ok(read_msgs(p))
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let s = session_of(p)?;
        let dir = s.directory.clone()?;
        let msgs = read_msgs(p);
        let users: Vec<&Value> = msgs.iter().filter(|m| m["role"] == "user" && !io::trim(&io::js_string_or_empty(m.get("text"))).is_empty()).collect();
        let first_user = users.first()?;
        let first = io::slice16(io::trim(&io::js_string_or_empty(first_user.get("text"))), 120);
        let text = msgs
            .iter()
            .map(|m| {
                if m["role"] == "user" {
                    io::js_string_or_empty(m.get("text"))
                } else {
                    m.get("parts")
                        .and_then(|x| x.as_array())
                        .map(|ps| ps.iter().filter(|x| x["kind"] == "text").map(|x| io::js_string_or_empty(x.get("text"))).collect::<Vec<_>>().join("\n"))
                        .unwrap_or_default()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        static NEW_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^new session").unwrap());
        Some(Sess {
            session_id: s.id.clone(),
            folder: folder.into(),
            project_path: Some(dir),
            runtime: "opencode".into(),
            session_file: Some(p.into()),
            summary: first.clone(),
            first_prompt: first,
            created: ms_iso(&s.created),
            modified: ms_iso(&s.updated),
            file_mtime: ms_iso(&s.updated),
            message_count: msgs.len() as i64,
            text_content: text,
            ai_title: if !s.title.is_empty() && !NEW_RE.is_match(&s.title) { Some(s.title.clone()) } else { None },
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, msgs: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        for m in &msgs {
            let ts: Option<Value> = if truthy(m.get("time")) { Some(json!(io::iso_ms(io::num(m.get("time"))))) } else { None };
            let put = |mut o: Map<String, Value>, ts: &Option<Value>, ty: &str, message: Value| {
                o.insert("type".into(), json!(ty));
                if let Some(t) = ts {
                    o.insert("timestamp".into(), t.clone());
                }
                o.insert("message".into(), message);
                Value::Object(o)
            };
            if m["role"] == "user" {
                let text = io::js_string_or_empty(m.get("text"));
                if truthy(m.get("text")) && !io::trim(&text).is_empty() {
                    out.push(put(Map::new(), &ts, "user", json!({ "role": "user", "content": [{ "type": "text", "text": text }] })));
                }
                continue;
            }
            let mut content = vec![];
            let mut results = vec![];
            for p in m.get("parts").and_then(|x| x.as_array()).into_iter().flatten() {
                match p.get("kind").and_then(|x| x.as_str()) {
                    Some("text") if truthy(p.get("text")) => content.push(json!({ "type": "text", "text": p["text"] })),
                    Some("thinking") if truthy(p.get("text")) => content.push(json!({ "type": "thinking", "thinking": p["text"] })),
                    Some("tool") => {
                        content.push(json!({ "type": "tool_use", "id": p["id"], "name": p["name"], "input": if truthy(p.get("input")) { p["input"].clone() } else { json!({}) } }));
                        let st = p.get("status").and_then(|x| x.as_str());
                        if st == Some("completed") || st == Some("error") {
                            results.push(json!({ "type": "tool_result", "tool_use_id": p["id"], "content": s_or(p.get("output"), ""), "is_error": st == Some("error") }));
                        }
                    }
                    _ => {}
                }
            }
            if !content.is_empty() {
                let model = if truthy(m.get("model")) { m["model"].clone() } else { Value::Null };
                out.push(put(Map::new(), &ts, "assistant", json!({ "role": "assistant", "model": model, "content": content })));
            }
            if !results.is_empty() {
                out.push(put(Map::new(), &ts, "user", json!({ "role": "user", "content": results })));
            }
        }
        out
    }
    fn launch_args(&self, sid: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut a: Vec<String> = if is_new { vec![] } else { vec!["-s".into(), sid.into()] };
        if truthy(o.get("dangerouslySkipPermissions")) {
            a.push("--auto".into());
        }
        a
    }
    fn needs_id_detection(&self, is_new: bool, _o: &Value) -> bool {
        is_new
    }
    fn has_launch_matcher(&self) -> bool {
        true
    }
    fn read_launch_signals(&self, p: &str) -> Option<Value> {
        let s = session_of(p)?;
        let c = io::num(Some(&s.created));
        Some(json!({ "sessionId": s.id, "cwd": s.directory, "startedAt": io::iso_ms(if c.is_finite() { c } else { 0.0 }) }))
    }
    fn matches_launch(&self, s: &Value, l: &Value) -> bool {
        if tstr(s, "sessionId").is_none() || !io::same_dir(tstr(s, "cwd"), tstr(l, "projectPath")) {
            return false;
        }
        match tstr(s, "startedAt").and_then(io::date_parse) {
            Some(t) => t >= io::num(l.get("spawnedAt")) - 5000.0,
            None => false,
        }
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)permission|needs input|needs response|attention").unwrap());
        static I: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)session done|done|finished").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if I.is_match(msg) {
            Some("idle")
        } else {
            None
        }
    }
}
