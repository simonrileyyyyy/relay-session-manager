// GitHub Copilot CLI harness (port of src/harnesses/copilot.js).
//
// Layout: <COPILOT_HOME or ~/.copilot>/session-state/<sessionId>/{events.jsonl, workspace.yaml}
use super::io::{self, tstr, truthy};
use super::{Harness, Sess};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Copilot;
const PREFIX: &str = "copilot/";

fn home() -> PathBuf {
    io::env_path("COPILOT_HOME").unwrap_or_else(|| crate::util::home().join(".copilot"))
}
fn root() -> PathBuf {
    home().join("session-state")
}
fn has_chats() -> bool {
    match std::fs::read_dir(root()) {
        Ok(rd) => rd.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.')),
        Err(_) => false,
    }
}
fn session_dirs() -> Vec<PathBuf> {
    io::ls(&root()).into_iter().filter(|(_, d, _)| *d).map(|(n, _, _)| root().join(n)).collect()
}

/// The flat key: value pairs of workspace.yaml.
fn workspace(file: &str) -> HashMap<String, String> {
    static KV: Lazy<Regex> = Lazy::new(|| Regex::new(r"^([a-z_]+):\s*(.*)$").unwrap());
    let mut out = HashMap::new();
    let Some(dir) = Path::new(file).parent() else { return out };
    if let Ok(t) = std::fs::read_to_string(dir.join("workspace.yaml")) {
        for line in t.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let Some(m) = KV.captures(line) else { continue };
            let mut v = io::trim(&m[2]).to_string();
            let b = v.as_bytes();
            if b.len() >= 2 && (b[0] == b'\'' || b[0] == b'"') && b[b.len() - 1] == b[0] {
                v = v[1..v.len() - 1].to_string();
            }
            out.insert(m[1].to_string(), v);
        }
    }
    out
}

fn str_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(|x| str_of(Some(x))).collect::<Vec<_>>().join("\n"),
        Some(o) => match o.get("text").and_then(|t| t.as_str()) {
            Some(t) => t.to_string(),
            None => o.to_string(),
        },
    }
}
fn data(e: &Value) -> Option<&Value> {
    e.get("data").filter(|x| truthy(Some(x)))
}
fn ty(e: &Value) -> &str {
    e.get("type").and_then(|t| t.as_str()).unwrap_or("")
}

impl Harness for Copilot {
    fn id(&self) -> &'static str {
        "copilot"
    }
    fn label(&self) -> &'static str {
        "Copilot"
    }
    fn binary(&self) -> &'static str {
        "copilot"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        if has_chats() {
            return true;
        }
        if cfg!(windows) {
            if let Some(a) = io::env_path("APPDATA") {
                if a.join("npm").join("copilot.cmd").exists() {
                    return true;
                }
            }
            return false;
        }
        io::on_path(&["copilot"])
    }
    fn sessions_root(&self) -> PathBuf {
        root()
    }
    fn list_folders(&self) -> Vec<String> {
        if root().exists() { vec![format!("{PREFIX}state")] } else { vec![] }
    }
    fn folder_path(&self, _f: &str) -> PathBuf {
        root()
    }
    fn list_transcripts(&self, _dir: &Path) -> Vec<String> {
        session_dirs().into_iter().map(|d| d.join("events.jsonl")).filter(|f| f.exists()).map(|f| f.to_string_lossy().into_owned()).collect()
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        let s = Path::new(p).parent()?.file_name()?.to_string_lossy().into_owned();
        if s.is_empty() { None } else { Some(s) }
    }
    fn transcript_path(&self, row: &Value) -> Option<String> {
        if let Some(f) = tstr(row, "sessionFile") {
            return Some(f.into());
        }
        tstr(row, "sessionId").map(|s| root().join(s).join("events.jsonl").to_string_lossy().into_owned())
    }
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        if parts.len() == 2 && (parts[1] == "events.jsonl" || parts[1] == "workspace.yaml") { Some(format!("{PREFIX}state")) } else { None }
    }
    fn virtual_folder_mtime(&self, dir: &Path) -> Option<f64> {
        if !io::same_path(dir, &root()) {
            return None;
        }
        let mut m = io::fs_stat(&root()).map(|s| s.mtime_ms).unwrap_or(0.0);
        for d in session_dirs() {
            if let Some(s) = io::fs_stat(&d.join("events.jsonl")) {
                m = m.max(s.mtime_ms);
            }
        }
        Some(m)
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let st = io::fs_stat(Path::new(p))?;
        let ev = self.read_entries(p).ok()?;
        let ws = workspace(p);
        let start = ev.iter().find(|e| ty(e) == "session.start" || ty(e) == "session.resume");
        let cwd = ws.get("cwd").filter(|s| !s.is_empty()).cloned().or_else(|| {
            start
                .and_then(data)
                .and_then(|d| d.get("context"))
                .filter(|x| truthy(Some(x)))
                .and_then(|c| c.get("cwd"))
                .filter(|x| truthy(Some(x)))
                .map(io::js_string)
        })?;
        let users: Vec<&Value> = ev.iter().filter(|e| ty(e) == "user.message" && !io::trim(&str_of(data(e).and_then(|d| d.get("content")))).is_empty()).collect();
        let first_user = users.first()?;
        let first = io::slice16(io::trim(&str_of(first_user.get("data").and_then(|d| d.get("content")))), 120);
        let conv: Vec<&Value> = ev.iter().filter(|e| ty(e) == "user.message" || ty(e) == "assistant.message").collect();
        let mut times: Vec<String> = conv.iter().filter(|e| truthy(e.get("timestamp"))).map(|e| io::js_string(&e["timestamp"])).collect();
        times.sort();
        let w = |k: &str| ws.get(k).filter(|s| !s.is_empty()).cloned();
        Some(Sess {
            session_id: self.session_id_from_path(p).unwrap_or_default(),
            folder: folder.into(),
            project_path: Some(cwd),
            runtime: "copilot".into(),
            session_file: Some(p.into()),
            summary: first.clone(),
            first_prompt: first,
            created: w("created_at").or_else(|| times.first().cloned()).unwrap_or_else(|| st.birth_iso()),
            modified: times.last().cloned().or_else(|| w("updated_at")).unwrap_or_else(|| st.mtime_iso()),
            file_mtime: st.mtime_iso(),
            message_count: conv.len() as i64,
            text_content: conv.iter().map(|e| str_of(data(e).and_then(|d| d.get("content")))).collect::<Vec<_>>().join("\n"),
            ai_title: w("name").or_else(|| w("summary")),
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, events: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        let empty = json!({});
        for e in &events {
            let d = data(e).unwrap_or(&empty);
            let ts = e.get("timestamp");
            let put = |t: &str, msg: Value| {
                let mut o = serde_json::Map::new();
                o.insert("type".into(), json!(t));
                if let Some(x) = ts {
                    o.insert("timestamp".into(), x.clone());
                }
                o.insert("message".into(), msg);
                Value::Object(o)
            };
            match ty(e) {
                "user.message" => {
                    let text = str_of(d.get("content"));
                    if !io::trim(&text).is_empty() {
                        out.push(put("user", json!({ "role": "user", "content": [{ "type": "text", "text": text }] })));
                    }
                }
                "assistant.message" => {
                    let mut content = vec![];
                    if truthy(d.get("reasoningText")) {
                        content.push(json!({ "type": "thinking", "thinking": str_of(d.get("reasoningText")) }));
                    }
                    let c = str_of(d.get("content"));
                    if !c.is_empty() {
                        content.push(json!({ "type": "text", "text": c }));
                    }
                    for t in d.get("toolRequests").and_then(|x| x.as_array()).into_iter().flatten() {
                        let mut input = t.get("arguments").cloned().unwrap_or(Value::Null);
                        if let Value::String(s) = &input {
                            input = serde_json::from_str(s).unwrap_or_else(|_| json!({ "arguments": s }));
                        }
                        let name = if truthy(t.get("toolTitle")) { t["toolTitle"].clone() } else if truthy(t.get("name")) { t["name"].clone() } else { json!("tool") };
                        content.push(json!({ "type": "tool_use", "id": t.get("toolCallId").cloned().unwrap_or(Value::Null), "name": name,
                            "input": if truthy(Some(&input)) { input } else { json!({}) } }));
                    }
                    if !content.is_empty() {
                        let model = if truthy(d.get("model")) { d["model"].clone() } else { Value::Null };
                        out.push(put("assistant", json!({ "role": "assistant", "model": model, "content": content })));
                    }
                }
                "tool.execution_complete" => {
                    let r = d.get("result").filter(|x| truthy(Some(x))).cloned().unwrap_or_else(|| json!({}));
                    let err = d.get("error").filter(|x| truthy(Some(x)));
                    let content = match err {
                        Some(er) => str_of(er.get("message")),
                        None => str_of(if r.get("content").map(|c| !c.is_null()).unwrap_or(false) { r.get("content") } else { r.get("detailedContent") }),
                    };
                    out.push(put("user", json!({ "role": "user", "content": [{
                        "type": "tool_result", "tool_use_id": d.get("toolCallId").cloned().unwrap_or(Value::Null),
                        "content": content, "is_error": d.get("success") == Some(&json!(false)) || err.is_some() }] })));
                }
                _ => {}
            }
        }
        out
    }
    fn launch_args(&self, sid: &str, _is_new: bool, o: &Value) -> Vec<String> {
        let mut a: Vec<String> = vec!["--session-id".into(), sid.into()];
        if truthy(o.get("dangerouslySkipPermissions")) {
            a.push("--allow-all".into());
        } else if o.get("permissionMode").and_then(|x| x.as_str()) == Some("plan") {
            a.push("--plan".into());
        }
        a
    }
    fn parse_title_state(&self, title: &str) -> Option<&'static str> {
        let t = io::trim(title);
        if t.is_empty() {
            return None;
        }
        Some(if t.starts_with('🤖') { "busy" } else { "idle" })
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)permission|approval|attention|input").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if msg.is_empty() {
            None
        } else {
            Some("idle")
        }
    }
}
