// Amp harness (port of src/harnesses/amp.js).
//
// Threads live on Amp's servers; the CLI reads them (`amp threads list --json`,
// `amp threads export <id>`, `amp threads markdown <id>`). Sessions get virtual paths
// "amp::<T-id>"; the CLI's local logs are what the watcher sees.
use super::io::{self, tstr, truthy};
use super::{FStat, Harness, Sess};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct Amp;
const PREFIX: &str = "amp/";
const PFX: &str = "amp::";

fn cache_dir() -> PathBuf {
    if cfg!(windows) {
        io::local_app_data().join("amp")
    } else {
        io::env_path("XDG_CACHE_HOME").unwrap_or_else(|| crate::util::home().join(".cache")).join("amp")
    }
}
fn amp_home() -> PathBuf {
    io::env_path("AMP_HOME").unwrap_or_else(|| crate::util::home().join(".amp"))
}
fn amp_exe() -> String {
    let names: &[&str] = if cfg!(windows) { &["amp.exe", "amp.cmd"] } else { &["amp"] };
    for f in names {
        let p = amp_home().join("bin").join(f);
        if p.exists() {
            return p.to_string_lossy().into_owned();
        }
    }
    "amp".into()
}
fn run_amp(args: &[&str], timeout: u64) -> Option<String> {
    let exe = amp_exe();
    let shell = exe.to_ascii_lowercase().ends_with(".cmd") || (exe == "amp" && cfg!(windows));
    io::run_timeout(&exe, args, shell, timeout)
}

#[derive(Clone)]
struct Thread {
    id: String,
    title: String,
    updated: f64,
    dir: Option<String>,
    count: i64,
}
static LIST: Lazy<Mutex<(Option<Instant>, HashMap<String, Thread>)>> = Lazy::new(|| Mutex::new((None, HashMap::new())));

fn threads() -> HashMap<String, Thread> {
    {
        let l = LIST.lock();
        if let Some(at) = l.0 {
            if at.elapsed().as_millis() < 10000 {
                return l.1.clone();
            }
        }
    }
    let out = run_amp(&["threads", "list", "--json", "--limit", "500"], 20000);
    let mut rows = HashMap::new();
    let mut arr = out.as_deref().and_then(|o| serde_json::from_str::<Value>(o).ok());
    if let Some(a) = &arr {
        if !a.is_array() {
            arr = a.get("threads").filter(|x| truthy(Some(x))).or_else(|| a.get("items").filter(|x| truthy(Some(x)))).cloned();
        }
    }
    for t in arr.as_ref().and_then(|a| a.as_array()).into_iter().flatten() {
        if !truthy(t.get("id")) {
            continue;
        }
        let id = io::js_string(&t["id"]);
        let dir = t.get("tree").filter(|x| truthy(Some(x))).and_then(|tree| {
            let s = io::js_string(tree);
            if s.starts_with("file:") { io::file_url_to_path(&s) } else { Some(s) }
        });
        rows.insert(
            id.clone(),
            Thread {
                id,
                title: t.get("title").filter(|x| truthy(Some(x))).map(io::js_string).unwrap_or_default(),
                updated: tstr(t, "updated").and_then(io::date_parse).unwrap_or(0.0),
                dir,
                count: t.get("messageCount").and_then(|x| x.as_i64()).unwrap_or(0),
            },
        );
    }
    let mut l = LIST.lock();
    if out.is_some() {
        *l = (Some(Instant::now()), rows);
    }
    l.1.clone()
}
fn sid(p: &str) -> Option<&str> {
    p.strip_prefix(PFX)
}

fn find_messages(o: &Value, depth: u32) -> Option<Vec<Value>> {
    if !o.is_object() || depth > 4 {
        return None;
    }
    if let Some(m) = o.get("messages").and_then(|x| x.as_array()) {
        return Some(m.clone());
    }
    for k in ["thread", "data", "payload"] {
        if let Some(v) = o.get(k) {
            if let Some(m) = find_messages(v, depth + 1) {
                return Some(m);
            }
        }
    }
    None
}

fn block_text(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                o if truthy(Some(o)) => {
                    let t = o.get("text").filter(|v| truthy(Some(v))).or_else(|| o.get("content").filter(|v| truthy(Some(v))));
                    t.map(io::js_string).unwrap_or_default()
                }
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(o @ Value::Object(_)) => o.to_string(),
        _ => String::new(),
    }
}

fn put(ts: &Option<Value>, ty: &str, message: Value) -> Value {
    let mut o = Map::new();
    o.insert("type".into(), json!(ty));
    if let Some(t) = ts {
        o.insert("timestamp".into(), t.clone());
    }
    o.insert("message".into(), message);
    Value::Object(o)
}

impl Harness for Amp {
    fn id(&self) -> &'static str {
        "amp"
    }
    fn label(&self) -> &'static str {
        "Amp"
    }
    fn binary(&self) -> &'static str {
        "amp"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        self.sessions_root().exists() || amp_home().join("bin").exists() || io::on_path(&["amp"])
    }
    fn sessions_root(&self) -> PathBuf {
        cache_dir().join("logs")
    }
    fn list_folders(&self) -> Vec<String> {
        if self.available() { vec![format!("{PREFIX}threads")] } else { vec![] }
    }
    fn folder_path(&self, _f: &str) -> PathBuf {
        self.sessions_root()
    }
    fn list_transcripts(&self, _dir: &Path) -> Vec<String> {
        threads().values().map(|t| format!("{PFX}{}", t.id)).collect()
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        sid(p).map(String::from)
    }
    fn transcript_path(&self, row: &Value) -> Option<String> {
        if let Some(f) = tstr(row, "sessionFile") {
            return Some(f.into());
        }
        tstr(row, "sessionId").map(|s| format!("{PFX}{s}"))
    }
    fn folder_for_watch_path(&self, _parts: &[String]) -> Option<String> {
        Some(format!("{PREFIX}threads"))
    }
    fn virtual_stat(&self, p: &str) -> Option<Option<FStat>> {
        let id = sid(p)?;
        Some(threads().get(id).map(|t| FStat { mtime_ms: t.updated, birth_ms: t.updated, size: t.count.max(0) as u64 }))
    }
    fn virtual_folder_mtime(&self, dir: &Path) -> Option<f64> {
        if !io::same_path(dir, &self.sessions_root()) {
            return None;
        }
        let mut m: f64 = 0.0;
        let d = self.sessions_root().join("threads");
        for (n, _, _) in io::ls(&d) {
            if let Some(s) = io::fs_stat(&d.join(n)) {
                m = m.max(s.mtime_ms);
            }
        }
        if let Some(s) = io::fs_stat(&self.sessions_root().join("cli.log")) {
            m = m.max(s.mtime_ms);
        }
        Some(m)
    }
    fn read_entries(&self, p: &str) -> Result<Vec<Value>, String> {
        let Some(t) = sid(p) else { return Ok(vec![]) };
        let j = run_amp(&["threads", "export", t], 30000).and_then(|o| serde_json::from_str::<Value>(&o).ok());
        if let Some(m) = j.as_ref().and_then(|j| find_messages(j, 0)) {
            return Ok(m);
        }
        Ok(match run_amp(&["threads", "markdown", t], 30000) {
            Some(md) if !md.is_empty() => vec![json!({ "role": "assistant", "content": [{ "type": "text", "text": md }], "markdownFallback": true })],
            _ => vec![],
        })
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let t = threads().get(sid(p)?).cloned()?;
        let dir = t.dir.clone()?;
        let title = { let x = io::trim(&t.title); if x.is_empty() { "Amp thread".to_string() } else { x.to_string() } };
        let iso = io::iso_ms(if t.updated != 0.0 { t.updated } else { io::now_ms() });
        let s = io::slice16(&title, 120);
        Some(Sess {
            session_id: t.id.clone(),
            folder: folder.into(),
            project_path: Some(dir),
            runtime: "amp".into(),
            session_file: Some(p.into()),
            summary: s.clone(),
            first_prompt: s,
            created: iso.clone(),
            modified: iso.clone(),
            file_mtime: iso,
            message_count: t.count,
            text_content: title,
            ai_title: if t.title.is_empty() { None } else { Some(t.title.clone()) },
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, msgs: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        for m in &msgs {
            let ts = if truthy(m.get("createdAt")) {
                let c = &m["createdAt"];
                let ms = match c {
                    Value::String(s) => io::date_parse(s).unwrap_or(f64::NAN),
                    v => io::num(Some(v)),
                };
                Some(json!(io::iso_ms(ms)))
            } else {
                None
            };
            let blocks: Vec<Value> = match m.get("content") {
                Some(Value::String(s)) => vec![json!({ "type": "text", "text": s })],
                Some(Value::Array(a)) => a.clone(),
                _ => vec![],
            };
            match m.get("role").and_then(|x| x.as_str()) {
                Some("user") => {
                    let text = blocks.iter().filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text")).map(|b| io::js_string_or_empty(b.get("text"))).collect::<Vec<_>>().join("\n");
                    let results: Vec<Value> = blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result"))
                        .map(|b| {
                            let run = b.get("run").filter(|x| truthy(Some(x))).cloned().unwrap_or_else(|| json!({}));
                            let id = if truthy(b.get("toolUseID")) { b["toolUseID"].clone() } else { b.get("tool_use_id").cloned().unwrap_or(Value::Null) };
                            let src = if run.get("result").map(|r| !r.is_null()).unwrap_or(false) { run.get("result") } else { b.get("content") };
                            json!({ "type": "tool_result", "tool_use_id": id, "content": block_text(src),
                                "is_error": run.get("status").and_then(|x| x.as_str()) == Some("error") || truthy(b.get("is_error")) })
                        })
                        .collect();
                    if !io::trim(&text).is_empty() {
                        out.push(put(&ts, "user", json!({ "role": "user", "content": [{ "type": "text", "text": text }] })));
                    }
                    if !results.is_empty() {
                        out.push(put(&ts, "user", json!({ "role": "user", "content": results })));
                    }
                }
                Some("assistant") => {
                    let mut content = vec![];
                    for b in &blocks {
                        match b.get("type").and_then(|t| t.as_str()) {
                            Some("text") if truthy(b.get("text")) => content.push(json!({ "type": "text", "text": b["text"] })),
                            Some("thinking") if truthy(b.get("thinking")) || truthy(b.get("text")) => {
                                let t = if truthy(b.get("thinking")) { b["thinking"].clone() } else { b["text"].clone() };
                                content.push(json!({ "type": "thinking", "thinking": t }));
                            }
                            Some("tool_use") => content.push(json!({ "type": "tool_use", "id": b.get("id").cloned().unwrap_or(Value::Null),
                                "name": if truthy(b.get("name")) { b["name"].clone() } else { json!("tool") },
                                "input": if truthy(b.get("input")) { b["input"].clone() } else { json!({}) } })),
                            _ => {}
                        }
                    }
                    if !content.is_empty() {
                        out.push(put(&ts, "assistant", json!({ "role": "assistant", "content": content })));
                    }
                }
                _ => {}
            }
        }
        out
    }
    fn launch_args(&self, sid: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut a: Vec<String> = if is_new { vec![] } else { vec!["threads".into(), "continue".into(), sid.into()] };
        if truthy(o.get("dangerouslySkipPermissions")) {
            a.push("--dangerously-allow-all".into());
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
        let t = threads().get(sid(p)?).cloned()?;
        Some(json!({ "sessionId": t.id, "cwd": t.dir, "updatedAt": io::jnum(t.updated) }))
    }
    fn matches_launch(&self, s: &Value, l: &Value) -> bool {
        if tstr(s, "sessionId").is_none() || !io::same_dir(tstr(s, "cwd"), tstr(l, "projectPath")) {
            return false;
        }
        io::num(s.get("updatedAt")) >= io::num(l.get("spawnedAt")) - 5000.0
    }
    fn parse_title_state(&self, title: &str) -> Option<&'static str> {
        if title.is_empty() {
            return None;
        }
        static A: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*◆|input needed").unwrap());
        if A.is_match(title) {
            return Some("attention");
        }
        let head: Vec<u16> = title.encode_utf16().take(3).collect();
        for c in String::from_utf16_lossy(&head).chars() {
            if ('\u{2800}'..='\u{28FF}').contains(&c) {
                return Some("busy");
            }
        }
        if title.contains("- amp -") { Some("idle") } else { None }
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)waiting for approval|input needed").unwrap());
        static I: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)agent is ready").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if I.is_match(msg) {
            Some("idle")
        } else {
            None
        }
    }
}
