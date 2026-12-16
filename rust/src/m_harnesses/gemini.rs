// Gemini CLI harness (port of src/harnesses/gemini.js).
//
// Layout:  <GEMINI_CLI_HOME or ~>/.gemini/tmp/<slug>/chats/session-<date>-<id8>.jsonl
// Format:  append-only JSONL event log: line 1 metadata, then MessageRecords and
//          {$set}, {$rewindTo}, {$patch} ops. Legacy .json files hold {sessionId, messages}.
use super::io::{self, truthy};
use super::{Harness, Sess};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Gemini;
const PREFIX: &str = "gemini/";
static FILE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^session-.*\.jsonl?$").unwrap());

fn gemini_home() -> PathBuf {
    io::env_path("GEMINI_CLI_HOME").unwrap_or_else(crate::util::home).join(".gemini")
}

fn text_of(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|p| match p {
                Value::String(s) => s.clone(),
                o => o.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string(),
            })
            .collect::<Vec<_>>()
            .join(""),
        Some(o) if truthy(Some(o)) => o.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

fn or<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    if truthy(a) { a } else { b }
}

fn assign(target: &mut Value, src: &Value) {
    if let (Some(t), Some(s)) = (target.as_object_mut(), src.as_object()) {
        for (k, v) in s {
            t.insert(k.clone(), v.clone());
        }
    }
}

/// Replay the event log into the conversation as it stands now.
pub fn replay(file: &str) -> Result<(Value, Vec<Value>), String> {
    if file.to_ascii_lowercase().ends_with(".json") {
        let j = io::read_json(Path::new(file)).filter(|v| truthy(Some(v))).unwrap_or_else(|| json!({}));
        let msgs = j.get("messages").and_then(|m| m.as_array()).cloned().unwrap_or_default();
        return Ok((j, msgs));
    }
    let mut meta = Value::Object(Map::new());
    let mut order: Vec<String> = vec![];
    let mut by_id: HashMap<String, Value> = HashMap::new();
    let text = io::read_text(file)?;
    for line in text.split('\n') {
        if io::trim(line).is_empty() {
            continue;
        }
        let Some(o) = io::parse(line) else { continue };
        if !o.is_object() {
            continue;
        }
        if truthy(o.get("$set")) {
            assign(&mut meta, &o["$set"]);
            continue;
        }
        if truthy(o.get("$rewindTo")) {
            let key = o["$rewindTo"].to_string();
            if let Some(i) = order.iter().position(|x| *x == key) {
                for gone in order.split_off(i) {
                    by_id.remove(&gone);
                }
            }
            continue;
        }
        if truthy(o.get("$patch")) {
            let p = &o["$patch"];
            for u in p.get("updates").and_then(|x| x.as_array()).into_iter().flatten() {
                if !truthy(Some(u)) {
                    continue;
                }
                let key = u.get("id").map(|x| x.to_string()).unwrap_or_default();
                let Some(m) = by_id.get_mut(&key) else { continue };
                let mut rest = u.clone();
                let tcs = rest.as_object_mut().and_then(|r| r.remove("toolCalls"));
                assign(m, &rest);
                if let Some(Value::Array(tcs)) = tcs {
                    for tc in tcs {
                        if !m.get("toolCalls").map(|x| x.is_array()).unwrap_or(false) {
                            // (m.toolCalls || []).find(...) then push onto (m.toolCalls = m.toolCalls || [])
                            if !truthy(m.get("toolCalls")) {
                                m["toolCalls"] = json!([]);
                            }
                        }
                        let arr = m["toolCalls"].as_array_mut();
                        let Some(arr) = arr else { continue };
                        match arr.iter_mut().find(|x| x.get("id") == tc.get("id")) {
                            Some(t) => assign(t, &tc),
                            None => arr.push(tc),
                        }
                    }
                }
            }
            for rid in p.get("removeIds").and_then(|x| x.as_array()).into_iter().flatten() {
                let key = rid.to_string();
                by_id.remove(&key);
                if let Some(i) = order.iter().position(|x| *x == key) {
                    order.remove(i);
                }
            }
            if let Some(ids) = p.get("orderIds").and_then(|x| x.as_array()) {
                let keep: Vec<String> = ids.iter().map(|x| x.to_string()).filter(|k| by_id.contains_key(k)).collect();
                let rest: Vec<String> = order.iter().filter(|x| !keep.contains(x)).cloned().collect();
                order = keep.into_iter().chain(rest).collect();
            }
            continue;
        }
        if truthy(o.get("id")) && truthy(o.get("type")) {
            let key = o["id"].to_string();
            if !by_id.contains_key(&key) {
                order.push(key.clone());
            }
            by_id.insert(key, o);
            continue;
        }
        if truthy(o.get("sessionId")) && !truthy(meta.get("sessionId")) {
            assign(&mut meta, &o);
        }
    }
    let msgs = order.iter().filter_map(|k| by_id.get(k).cloned()).collect();
    Ok((meta, msgs))
}

fn result_text(r: Option<&Value>) -> String {
    let arr: Vec<Value> = match r {
        None | Some(Value::Null) => return String::new(),
        Some(Value::String(s)) => return s.clone(),
        Some(Value::Array(a)) => a.clone(),
        Some(o) => vec![o.clone()],
    };
    arr.iter()
        .map(|r| {
            if !truthy(Some(r)) {
                return String::new();
            }
            if let Some(t) = r.get("text").and_then(|t| t.as_str()) {
                return t.to_string();
            }
            if let Some(fr) = r.get("functionResponse").filter(|x| truthy(Some(x))) {
                let resp = fr.get("response").filter(|x| truthy(Some(x))).cloned().unwrap_or_else(|| json!({}));
                if let Some(o) = resp.get("output").and_then(|x| x.as_str()) {
                    return o.to_string();
                }
                if let Some(e) = resp.get("error").and_then(|x| x.as_str()) {
                    return e.to_string();
                }
                return resp.to_string();
            }
            String::new()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn with_ts(mut v: Value, ts: Option<&Value>) -> Value {
    if let (Some(t), Some(o)) = (ts, v.as_object_mut()) {
        let mut m = Map::new();
        for (k, x) in o.iter() {
            m.insert(k.clone(), x.clone());
            if k == "type" {
                m.insert("timestamp".into(), t.clone());
            }
        }
        *o = m;
    }
    v
}

impl Harness for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn label(&self) -> &'static str {
        "Gemini"
    }
    fn binary(&self) -> &'static str {
        "gemini"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        true
    }
    fn available(&self) -> bool {
        self.sessions_root().exists() || io::on_path(&["gemini"])
    }
    fn sessions_root(&self) -> PathBuf {
        gemini_home().join("tmp")
    }
    fn list_folders(&self) -> Vec<String> {
        let root = self.sessions_root();
        io::ls(&root).into_iter().filter(|(n, d, _)| *d && root.join(n).join("chats").exists()).map(|(n, _, _)| format!("{PREFIX}{n}")).collect()
    }
    fn folder_path(&self, folder: &str) -> PathBuf {
        self.sessions_root().join(folder).join("chats")
    }
    fn derive_project_path(&self, dir: &Path) -> Option<String> {
        let t = std::fs::read_to_string(dir.join("..").join(".project_root")).ok()?;
        let t = io::trim(&t);
        if t.is_empty() { None } else { Some(t.to_string()) }
    }
    fn list_transcripts(&self, dir: &Path) -> Vec<String> {
        match std::fs::read_dir(dir) {
            Ok(rd) => rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|f| FILE_RE.is_match(f))
                .map(|f| dir.join(f).to_string_lossy().into_owned())
                .collect(),
            Err(_) => vec![],
        }
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        let head = io::read_head(p, 16384).ok()?;
        let end = match head.find('\n') {
            Some(i) if i > 0 => i,
            _ => head.len(),
        };
        let first = io::parse(&head[..end])?;
        first.get("sessionId").and_then(|s| s.as_str()).map(String::from)
    }
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        if parts.len() == 3 && parts[1] == "chats" && FILE_RE.is_match(&parts[2]) {
            Some(format!("{PREFIX}{}", parts[0]))
        } else {
            None
        }
    }
    fn read_entries(&self, p: &str) -> Result<Vec<Value>, String> {
        Ok(replay(p)?.1)
    }
    fn read_session_file(&self, p: &str, folder: &str, project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let st = io::fs_stat(Path::new(p))?;
        let (meta, messages) = replay(p).ok()?;
        let sid = match meta.get("sessionId") {
            Some(v) if truthy(Some(v)) => Some(io::js_string(v)),
            _ => self.session_id_from_path(p),
        }?;
        let project = project.filter(|s| !s.is_empty())?;
        let conv: Vec<&Value> = messages.iter().filter(|m| matches!(m.get("type").and_then(|t| t.as_str()), Some("user" | "gemini"))).collect();
        let first_user = conv.iter().find(|m| {
            m.get("type").and_then(|t| t.as_str()) == Some("user") && !io::trim(&text_of(or(m.get("displayContent"), m.get("content")))).is_empty()
        })?;
        let first = io::slice16(io::trim(&text_of(or(first_user.get("displayContent"), first_user.get("content")))), 120);
        let mut times: Vec<String> = conv.iter().filter(|m| truthy(m.get("timestamp"))).map(|m| io::js_string(&m["timestamp"])).collect();
        times.sort();
        let tm = |k: &str| meta.get(k).filter(|v| truthy(Some(v))).map(io::js_string);
        Some(Sess {
            session_id: sid,
            folder: folder.into(),
            project_path: Some(project.into()),
            runtime: "gemini".into(),
            session_file: Some(p.into()),
            summary: first.clone(),
            first_prompt: first,
            created: tm("startTime").or_else(|| times.first().cloned()).unwrap_or_else(|| st.birth_iso()),
            modified: times.last().cloned().or_else(|| tm("lastUpdated")).unwrap_or_else(|| st.mtime_iso()),
            file_mtime: st.mtime_iso(),
            message_count: conv.len() as i64,
            text_content: conv.iter().map(|m| text_of(m.get("content"))).collect::<Vec<_>>().join("\n"),
            ai_title: tm("summary"),
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, messages: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        for m in &messages {
            let ts = m.get("timestamp");
            let ty = m.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if ty == "user" {
                let text = text_of(or(m.get("displayContent"), m.get("content")));
                if !io::trim(&text).is_empty() {
                    out.push(with_ts(json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": text }] } }), ts));
                }
                continue;
            }
            if ty == "error" {
                let text = text_of(m.get("content"));
                if !text.is_empty() {
                    out.push(with_ts(json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": format!("⚠ {text}") }] } }), ts));
                }
                continue;
            }
            if ty != "gemini" {
                continue;
            }
            let mut content = vec![];
            let thought = m
                .get("thoughts")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .map(|t| {
                            [t.get("subject"), t.get("description")]
                                .iter()
                                .filter(|x| truthy(**x))
                                .map(|x| io::js_string(x.unwrap()))
                                .collect::<Vec<_>>()
                                .join(": ")
                        })
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            if !thought.is_empty() {
                content.push(json!({ "type": "thinking", "thinking": thought }));
            }
            let text = text_of(m.get("content"));
            if !text.is_empty() {
                content.push(json!({ "type": "text", "text": text }));
            }
            let calls: Vec<Value> = m.get("toolCalls").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            for tc in &calls {
                let name = if truthy(tc.get("displayName")) { tc["displayName"].clone() } else if truthy(tc.get("name")) { tc["name"].clone() } else { json!("tool") };
                let mut o = Map::new();
                o.insert("type".into(), json!("tool_use"));
                if let Some(id) = tc.get("id") {
                    o.insert("id".into(), id.clone());
                }
                o.insert("name".into(), name);
                o.insert("input".into(), if truthy(tc.get("args")) { tc["args"].clone() } else { json!({}) });
                content.push(Value::Object(o));
            }
            if !content.is_empty() {
                let model = if truthy(m.get("model")) { m["model"].clone() } else { Value::Null };
                out.push(with_ts(json!({ "type": "assistant", "message": { "role": "assistant", "model": model, "content": content } }), ts));
            }
            let results: Vec<Value> = calls
                .iter()
                .filter(|tc| {
                    let s = tc.get("status").and_then(|x| x.as_str());
                    tc.get("result").map(|r| !r.is_null()).unwrap_or(false) || s == Some("error") || s == Some("cancelled")
                })
                .map(|tc| {
                    let mut c = result_text(tc.get("result"));
                    if c.is_empty() {
                        c = tc.get("resultDisplay").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    }
                    let content = if c.is_empty() { tc.get("status").cloned().unwrap_or(Value::Null) } else { json!(c) };
                    let mut o = Map::new();
                    o.insert("type".into(), json!("tool_result"));
                    if let Some(id) = tc.get("id") {
                        o.insert("tool_use_id".into(), id.clone());
                    }
                    o.insert("content".into(), content);
                    o.insert("is_error".into(), json!(tc.get("status").and_then(|x| x.as_str()) == Some("error")));
                    Value::Object(o)
                })
                .collect();
            if !results.is_empty() {
                out.push(with_ts(json!({ "type": "user", "message": { "role": "user", "content": results } }), ts));
            }
        }
        out
    }
    fn launch_args(&self, sid: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut args: Vec<String> = if is_new { vec!["--session-id".into(), sid.into()] } else { vec!["--resume".into(), sid.into()] };
        if truthy(Some(o)) {
            let pm = o.get("permissionMode").and_then(|x| x.as_str());
            let ga = o.get("geminiApproval").and_then(|x| x.as_str());
            if truthy(o.get("dangerouslySkipPermissions")) {
                args.extend(["--approval-mode".into(), "yolo".into()]);
            } else if pm == Some("plan") {
                args.extend(["--approval-mode".into(), "plan".into()]);
            } else if pm == Some("acceptEdits") {
                args.extend(["--approval-mode".into(), "auto_edit".into()]);
            } else if let Some(g) = ga.filter(|g| ["default", "auto_edit", "yolo", "plan"].contains(g)) {
                args.extend(["--approval-mode".into(), g.to_string()]);
            }
            if truthy(o.get("geminiModel")) {
                args.extend(["--model".into(), io::js_string(&o["geminiModel"])]);
            }
        }
        args
    }
    fn parse_title_state(&self, title: &str) -> Option<&'static str> {
        let t = io::trim(title);
        if t.is_empty() {
            return None;
        }
        let low = t.to_lowercase();
        if t.starts_with('✋') || low.contains("action required") {
            return Some("attention");
        }
        static READY: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^ready\b").unwrap());
        if t.starts_with('◇') || READY.is_match(t) {
            return Some("idle");
        }
        if t.starts_with('✦') {
            return Some("busy");
        }
        None
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)attention|approval|permission|action required").unwrap());
        static I: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)complete|finished|done").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if I.is_match(msg) {
            Some("idle")
        } else {
            None
        }
    }
}
