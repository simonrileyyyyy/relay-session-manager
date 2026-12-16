// Cursor CLI harness (port of src/harnesses/cursor.js).
//
// Chats:       <CURSOR_CONFIG_DIR or ~/.cursor>/chats/<md5(cwd)>/<chatId>/meta.json
// Transcripts: <CURSOR_DATA_DIR or ~/.cursor>/projects/<slug>/agent-transcripts/<chatId>/<chatId>.jsonl
use super::io::{self, truthy};
use super::{Harness, Sess};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct Cursor;
const PREFIX: &str = "cursor/";

fn config_dir() -> PathBuf {
    if let Some(p) = io::env_path("CURSOR_CONFIG_DIR") {
        return p;
    }
    match io::env_path("XDG_CONFIG_HOME") {
        Some(x) => x.join("cursor"),
        None => crate::util::home().join(".cursor"),
    }
}
fn data_dir() -> PathBuf {
    io::env_path("CURSOR_DATA_DIR").unwrap_or_else(|| crate::util::home().join(".cursor"))
}

#[derive(Clone)]
struct Chat {
    meta: Value,
    transcript: Option<String>,
}
static CACHE: Lazy<Mutex<(Option<Instant>, HashMap<String, Chat>)>> = Lazy::new(|| Mutex::new((None, HashMap::new())));

fn chats() -> HashMap<String, Chat> {
    {
        let c = CACHE.lock();
        if let Some(at) = c.0 {
            if at.elapsed().as_millis() < 1500 {
                return c.1.clone();
            }
        }
    }
    let mut map: HashMap<String, Chat> = HashMap::new();
    let cd = config_dir().join("chats");
    for (h, hd, _) in io::ls(&cd) {
        if !hd {
            continue;
        }
        for (c, cdir, _) in io::ls(&cd.join(&h)) {
            if !cdir {
                continue;
            }
            let meta = std::fs::read_to_string(cd.join(&h).join(&c).join("meta.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
            if let Some(m) = meta {
                if truthy(Some(&m)) && !truthy(m.get("isSubagent")) {
                    map.insert(c, Chat { meta: m, transcript: None });
                }
            }
        }
    }
    let root = data_dir().join("projects");
    for (p, pd, _) in io::ls(&root) {
        if !pd {
            continue;
        }
        let at = root.join(&p).join("agent-transcripts");
        for (c, cdir, _) in io::ls(&at) {
            if cdir && map.contains_key(&c) {
                let f = at.join(&c).join(format!("{c}.jsonl"));
                if f.exists() {
                    map.get_mut(&c).unwrap().transcript = Some(f.to_string_lossy().into_owned());
                }
            }
        }
    }
    *CACHE.lock() = (Some(Instant::now()), map.clone());
    map
}

fn text_of(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
            .map(|b| if truthy(b.get("text")) { io::js_string(&b["text"]) } else { String::new() })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
fn msg_content(l: &Value) -> Option<&Value> {
    l.get("message").filter(|m| truthy(Some(m))).and_then(|m| m.get("content"))
}

impl Harness for Cursor {
    fn id(&self) -> &'static str {
        "cursor"
    }
    fn label(&self) -> &'static str {
        "Cursor"
    }
    fn binary(&self) -> &'static str {
        "cursor-agent"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        if cfg!(windows) && io::local_app_data().join("cursor-agent").exists() && io::env_path("LOCALAPPDATA").is_some() {
            return true;
        }
        config_dir().join("chats").exists() || io::on_path(&["cursor-agent"])
    }
    fn sessions_root(&self) -> PathBuf {
        data_dir().join("projects")
    }
    fn list_folders(&self) -> Vec<String> {
        if self.sessions_root().exists() { vec![format!("{PREFIX}projects")] } else { vec![] }
    }
    fn folder_path(&self, _f: &str) -> PathBuf {
        self.sessions_root()
    }
    fn list_transcripts(&self, _dir: &Path) -> Vec<String> {
        chats().into_values().filter(|c| c.transcript.is_some() && truthy(c.meta.get("cwd"))).filter_map(|c| c.transcript).collect()
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        let base = Path::new(p).file_name()?.to_string_lossy().into_owned();
        let s = base.strip_suffix(".jsonl").map(String::from).unwrap_or(base);
        if s.is_empty() { None } else { Some(s) }
    }
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        if parts.len() == 4 && parts[1] == "agent-transcripts" && parts[3].ends_with(".jsonl") { Some(format!("{PREFIX}projects")) } else { None }
    }
    fn virtual_folder_mtime(&self, dir: &Path) -> Option<f64> {
        if !io::same_path(dir, &self.sessions_root()) {
            return None;
        }
        let mut m: f64 = 0.0;
        for c in chats().values() {
            if let Some(t) = &c.transcript {
                if let Some(s) = io::fs_stat(Path::new(t)) {
                    m = m.max(s.mtime_ms);
                }
            }
        }
        Some(m)
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let sid = self.session_id_from_path(p)?;
        let c = chats().get(&sid).cloned()?;
        let cwd = c.meta.get("cwd").filter(|x| truthy(Some(x))).map(io::js_string)?;
        let st = io::fs_stat(Path::new(p))?;
        let lines: Vec<Value> = self.read_entries(p).ok()?.into_iter().filter(|l| matches!(l.get("role").and_then(|r| r.as_str()), Some("user" | "assistant"))).collect();
        let first_user = lines.iter().find(|l| l["role"] == "user" && !io::trim(&text_of(msg_content(l))).is_empty())?;
        let first = io::slice16(io::trim(&text_of(msg_content(first_user))), 120);
        let m = &c.meta;
        let tm = |k: &str, d: f64| {
            let n = io::num(m.get(k));
            if truthy(m.get(k)) && n.is_finite() { n } else { d }
        };
        Some(Sess {
            session_id: sid,
            folder: folder.into(),
            project_path: Some(cwd),
            runtime: "cursor".into(),
            session_file: Some(p.into()),
            summary: first.clone(),
            first_prompt: first,
            created: io::iso_ms(tm("createdAtMs", st.birth_ms)),
            modified: io::iso_ms(tm("updatedAtMs", st.mtime_ms)),
            file_mtime: st.mtime_iso(),
            message_count: lines.len() as i64,
            text_content: lines.iter().map(|l| text_of(msg_content(l))).collect::<Vec<_>>().join("\n"),
            ai_title: m.get("title").filter(|x| truthy(Some(x))).map(io::js_string),
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, lines: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        let mut n = 0;
        for l in &lines {
            let content = msg_content(l);
            match l.get("role").and_then(|r| r.as_str()) {
                Some("user") => {
                    let text = text_of(content);
                    if !io::trim(&text).is_empty() {
                        out.push(json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": text }] } }));
                    }
                }
                Some("assistant") => {
                    let blocks: Vec<Value> = match content {
                        Some(Value::Array(a)) => a.clone(),
                        c => vec![json!({ "type": "text", "text": if truthy(c) { io::js_string(c.unwrap()) } else { String::new() } })],
                    };
                    let mut bs = vec![];
                    let mut results = vec![];
                    for b in &blocks {
                        match b.get("type").and_then(|t| t.as_str()) {
                            Some("text") if truthy(b.get("text")) => bs.push(json!({ "type": "text", "text": b["text"] })),
                            Some("tool_use") => {
                                let tid = if truthy(b.get("id")) {
                                    b["id"].clone()
                                } else {
                                    n += 1;
                                    json!(format!("cursor-tool-{n}"))
                                };
                                bs.push(json!({ "type": "tool_use", "id": tid, "name": if truthy(b.get("name")) { b["name"].clone() } else { json!("tool") },
                                    "input": if truthy(b.get("input")) { b["input"].clone() } else { json!({}) } }));
                                results.push(json!({ "type": "tool_result", "tool_use_id": tid, "content": "" }));
                            }
                            _ => {}
                        }
                    }
                    if !bs.is_empty() {
                        out.push(json!({ "type": "assistant", "message": { "role": "assistant", "content": bs } }));
                    }
                    if !results.is_empty() {
                        out.push(json!({ "type": "user", "message": { "role": "user", "content": results } }));
                    }
                }
                _ => {}
            }
        }
        out
    }
    fn launch_args(&self, sid: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut a: Vec<String> = if is_new { vec!["--new-session-id".into(), sid.into()] } else { vec!["--resume".into(), sid.into()] };
        if truthy(o.get("dangerouslySkipPermissions")) {
            a.push("--force".into());
        } else if o.get("permissionMode").and_then(|x| x.as_str()) == Some("plan") {
            a.extend(["--mode".into(), "plan".into()]);
        }
        a
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)input|approval|permission").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if msg.is_empty() {
            None
        } else {
            Some("idle")
        }
    }
}
