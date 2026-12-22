// Kiro CLI harness (port of src/harnesses/kiro.js).
//
// Conversations are ConversationState JSON in <data_local_dir>/kiro-cli/data.sqlite3,
// table conversations_v2 (key = cwd, conversation_id, value, created_at, updated_at).
// The database is opened read-only, and only conversations_v2 is ever queried: the same
// file holds auth tokens (auth_kv), which are never touched.
use super::io::{self, tstr, truthy};
use super::{FStat, Harness, Sess};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct Kiro;
const PREFIX: &str = "kiro/";
const SEP: &str = "::";

fn data_local() -> PathBuf {
    if cfg!(windows) {
        io::local_app_data()
    } else if cfg!(target_os = "macos") {
        crate::util::home().join("Library").join("Application Support")
    } else {
        io::env_path("XDG_DATA_HOME").unwrap_or_else(|| crate::util::home().join(".local").join("share"))
    }
}
fn root() -> PathBuf {
    data_local().join("kiro-cli")
}
fn db_file() -> PathBuf {
    root().join("data.sqlite3")
}

fn ms(v: Option<&Value>) -> f64 {
    let n = io::num(v);
    if !n.is_finite() || n <= 0.0 {
        let d = v.and_then(|x| x.as_str()).and_then(io::date_parse);
        return d.unwrap_or(0.0);
    }
    if n < 1e12 { n * 1000.0 } else { n }
}

#[derive(Clone)]
struct Conv {
    id: String,
    dir: Option<String>,
    created: f64,
    updated: f64,
}
static LIST: Lazy<Mutex<(Option<Instant>, HashMap<String, Conv>)>> = Lazy::new(|| Mutex::new((None, HashMap::new())));

fn conversations() -> HashMap<String, Conv> {
    {
        let l = LIST.lock();
        if let Some(at) = l.0 {
            if at.elapsed().as_millis() < 1500 {
                return l.1.clone();
            }
        }
    }
    let rows = (|| {
        let db = io::open_ro(&db_file(), 5000)?;
        let mut out = HashMap::new();
        if !io::tables_of(&db).contains("conversations_v2") {
            return Some(out);
        }
        for r in io::sqlite_rows(&db, "SELECT key, conversation_id, created_at, updated_at FROM conversations_v2", &[]).ok()? {
            if !truthy(r.get("conversation_id")) {
                continue;
            }
            let id = io::js_string(&r["conversation_id"]);
            let created = ms(r.get("created_at"));
            let u = ms(r.get("updated_at"));
            out.insert(id.clone(), Conv { id, dir: r.get("key").filter(|x| truthy(Some(x))).map(io::js_string), created, updated: if u != 0.0 { u } else { created } });
        }
        Some(out)
    })();
    let mut l = LIST.lock();
    if let Some(r) = rows {
        *l = (Some(Instant::now()), r);
    }
    l.1.clone()
}
fn sid(p: &str) -> Option<&str> {
    p.rfind(SEP).map(|i| &p[i + SEP.len()..])
}

fn state_of(p: &str) -> Option<Value> {
    let c = sid(p)?;
    let db = io::open_ro(&db_file(), 5000)?;
    let rows = io::sqlite_rows(&db, "SELECT value FROM conversations_v2 WHERE conversation_id = ?", &[&c]).ok()?;
    let v = rows.first()?.get("value")?.as_str()?.to_string();
    serde_json::from_str(&v).ok()
}

fn result_text(content: Option<&Value>) -> String {
    let Some(Value::Array(a)) = content else { return String::new() };
    a.iter()
        .map(|c| {
            if !truthy(Some(c)) {
                return String::new();
            }
            if let Some(t) = c.get("Text").and_then(|x| x.as_str()) {
                return t.to_string();
            }
            if let Some(j) = c.get("Json").filter(|x| truthy(Some(x))) {
                let s = [j.get("stdout"), j.get("stderr")].iter().filter(|x| truthy(**x)).map(|x| io::js_string(x.unwrap())).collect::<Vec<_>>().join("\n");
                return if s.is_empty() { j.to_string() } else { s };
            }
            c.as_str().unwrap_or("").to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn prompt_of(turn: &Value) -> Option<&Value> {
    turn.get("user")?.get("content")?.get("Prompt")?.get("prompt").filter(|x| truthy(Some(x)))
}

impl Harness for Kiro {
    fn id(&self) -> &'static str {
        "kiro"
    }
    fn label(&self) -> &'static str {
        "Kiro"
    }
    fn binary(&self) -> &'static str {
        "kiro-cli"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        db_file().exists() || io::on_path(&["kiro-cli"])
    }
    fn sessions_root(&self) -> PathBuf {
        root()
    }
    fn list_folders(&self) -> Vec<String> {
        if db_file().exists() { vec![format!("{PREFIX}db")] } else { vec![] }
    }
    fn folder_path(&self, _f: &str) -> PathBuf {
        root()
    }
    fn list_transcripts(&self, _dir: &Path) -> Vec<String> {
        let f = db_file().to_string_lossy().into_owned();
        conversations().values().map(|c| format!("{f}{SEP}{}", c.id)).collect()
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        sid(p).map(String::from)
    }
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        static W: Lazy<Regex> = Lazy::new(|| Regex::new(r"^data\.sqlite3(-wal)?$").unwrap());
        if parts.len() == 1 && W.is_match(&parts[0]) { Some(format!("{PREFIX}db")) } else { None }
    }
    fn virtual_stat(&self, p: &str) -> Option<Option<FStat>> {
        let pre = format!("{}{SEP}", db_file().to_string_lossy());
        if !p.starts_with(&pre) {
            return None;
        }
        Some(conversations().get(sid(p).unwrap_or("")).map(|c| FStat {
            mtime_ms: c.updated,
            birth_ms: if c.created != 0.0 { c.created } else { c.updated },
            size: c.updated.max(0.0) as u64,
        }))
    }
    fn virtual_folder_mtime(&self, dir: &Path) -> Option<f64> {
        if !io::same_path(dir, &root()) {
            return None;
        }
        let f = db_file().to_string_lossy().into_owned();
        let mut m: f64 = 0.0;
        for x in [f.clone(), format!("{f}-wal")] {
            if let Some(s) = io::fs_stat(Path::new(&x)) {
                m = m.max(s.mtime_ms);
            }
        }
        Some(m)
    }
    fn read_entries(&self, p: &str) -> Result<Vec<Value>, String> {
        Ok(state_of(p).and_then(|s| s.get("history").and_then(|h| h.as_array()).cloned()).unwrap_or_default())
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let c = conversations().get(sid(p)?).cloned()?;
        let dir = c.dir.clone()?;
        let hist = self.read_entries(p).ok()?;
        let prompts: Vec<String> = hist.iter().filter_map(prompt_of).map(io::js_string).collect();
        let first = io::slice16(io::trim(prompts.first()?), 120);
        Some(Sess {
            session_id: c.id.clone(),
            folder: folder.into(),
            project_path: Some(dir),
            runtime: "kiro".into(),
            session_file: Some(p.into()),
            summary: first.clone(),
            first_prompt: first,
            created: io::iso_ms(if c.created != 0.0 { c.created } else { c.updated }),
            modified: io::iso_ms(c.updated),
            file_mtime: io::iso_ms(c.updated),
            message_count: hist.len() as i64 * 2,
            text_content: prompts.join("\n"),
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, history: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        let put = |ts: Option<&Value>, ty: &str, msg: Value| {
            let mut o = serde_json::Map::new();
            o.insert("type".into(), json!(ty));
            if let Some(t) = ts {
                o.insert("timestamp".into(), t.clone());
            }
            o.insert("message".into(), msg);
            Value::Object(o)
        };
        for turn in &history {
            let u = turn.get("user").filter(|x| truthy(Some(x)));
            let a = turn.get("assistant").filter(|x| truthy(Some(x)));
            let ts = u.and_then(|u| u.get("timestamp"));
            let empty = json!({});
            let c = u.and_then(|u| u.get("content")).filter(|x| truthy(Some(x))).unwrap_or(&empty);
            if let Some(p) = c.get("Prompt").filter(|x| truthy(Some(x))).and_then(|p| p.get("prompt")).filter(|x| truthy(Some(x))) {
                out.push(put(ts, "user", json!({ "role": "user", "content": [{ "type": "text", "text": p }] })));
            }
            let results: Vec<Value> = c
                .get("ToolUseResults")
                .filter(|x| truthy(Some(x)))
                .and_then(|r| r.get("tool_use_results"))
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            if !results.is_empty() {
                let rs: Vec<Value> = results
                    .iter()
                    .map(|r| {
                        let st = r.get("status");
                        let is_error = if truthy(st) { json!(st.and_then(|s| s.as_str()) != Some("Success")) } else { st.cloned().unwrap_or(Value::Null) };
                        json!({ "type": "tool_result", "tool_use_id": r.get("tool_use_id").cloned().unwrap_or(Value::Null), "content": result_text(r.get("content")), "is_error": is_error })
                    })
                    .collect();
                out.push(put(ts, "user", json!({ "role": "user", "content": rs })));
            }
            if let Some(a) = a {
                let body = a.get("Response").filter(|x| truthy(Some(x))).or_else(|| a.get("ToolUse").filter(|x| truthy(Some(x)))).cloned().unwrap_or_else(|| json!({}));
                let mut content = vec![];
                if truthy(body.get("content")) {
                    content.push(json!({ "type": "text", "text": body["content"] }));
                }
                for t in body.get("tool_uses").and_then(|x| x.as_array()).into_iter().flatten() {
                    let name = if truthy(t.get("orig_name")) { t["orig_name"].clone() } else if truthy(t.get("name")) { t["name"].clone() } else { json!("tool") };
                    let input = if truthy(t.get("args")) { t["args"].clone() } else if truthy(t.get("orig_args")) { t["orig_args"].clone() } else { json!({}) };
                    content.push(json!({ "type": "tool_use", "id": t.get("id").cloned().unwrap_or(Value::Null), "name": name, "input": input }));
                }
                let model = turn.get("request_metadata").filter(|x| truthy(Some(x))).and_then(|m| m.get("model_id")).filter(|x| truthy(Some(x))).cloned().unwrap_or(Value::Null);
                if !content.is_empty() {
                    out.push(put(ts, "assistant", json!({ "role": "assistant", "model": model, "content": content })));
                }
            }
        }
        out
    }
    fn launch_args(&self, sid: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut a: Vec<String> = if is_new { vec!["chat".into()] } else { vec!["chat".into(), "--resume-id".into(), sid.into()] };
        if truthy(o.get("dangerouslySkipPermissions")) {
            a.push("--trust-all-tools".into());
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
        let c = conversations().get(sid(p)?).cloned()?;
        Some(json!({ "sessionId": c.id, "cwd": c.dir, "created": io::jnum(if c.created != 0.0 { c.created } else { c.updated }) }))
    }
    fn matches_launch(&self, s: &Value, l: &Value) -> bool {
        tstr(s, "sessionId").is_some() && io::same_dir(tstr(s, "cwd"), tstr(l, "projectPath")) && io::num(s.get("created")) >= io::num(l.get("spawnedAt")) - 5000.0
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)approval|permission|attention").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if msg.is_empty() {
            None
        } else {
            Some("idle")
        }
    }
}
