// Antigravity CLI (`agy`) harness (port of src/harnesses/antigravity.js).
//
// Home:  ~/.gemini/antigravity-cli (RELAY_AGY_HOME overrides it)
// Steps: brain/<conversationId>/.system_generated/logs/transcript_full.jsonl (or transcript.jsonl)
// Index: conversation_summaries.db (SQLite, read-only)
use super::io::{self, tstr, truthy};
use super::{Harness, Sess};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct Antigravity;
const PREFIX: &str = "antigravity/";

fn home() -> PathBuf {
    io::env_path("RELAY_AGY_HOME").unwrap_or_else(|| crate::util::home().join(".gemini").join("antigravity-cli"))
}
fn root() -> PathBuf {
    home().join("brain")
}
fn installed_exe() -> PathBuf {
    if !cfg!(windows) {
        return crate::util::home().join(".local").join("bin").join("agy");
    }
    let spots: Vec<PathBuf> = [io::env_path("LOCALAPPDATA"), Some(crate::util::home().join("AppData").join("Local"))]
        .into_iter()
        .flatten()
        .map(|d| d.join("agy").join("bin").join("agy.exe"))
        .collect();
    spots.iter().find(|f| f.exists()).cloned().unwrap_or_else(|| spots[0].clone())
}

fn size(f: &Path) -> i64 {
    std::fs::metadata(f).map(|m| m.len() as i64).unwrap_or(-1)
}
/// The step log for one conversation folder: the full one, else the compact one.
fn log_for(conv: &Path) -> Option<PathBuf> {
    let logs = conv.join(".system_generated").join("logs");
    let full = logs.join("transcript_full.jsonl");
    let compact = logs.join("transcript.jsonl");
    let (a, b) = (size(&full), size(&compact));
    if a < 0 && b < 0 {
        return None;
    }
    Some(if a >= 0 { full } else { compact })
}

pub fn uri_to_path(u: &str) -> Option<String> {
    if !u.to_ascii_lowercase().starts_with("file:") {
        return if u.is_empty() { None } else { Some(u.to_string()) };
    }
    let stripped = if u.len() >= 7 && u[..7].eq_ignore_ascii_case("file://") { &u[7..] } else { u };
    let mut p = io::percent_decode(stripped);
    let b = p.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        p = p[1..].to_string();
    } else if !p.starts_with('/') {
        p = format!("//{p}");
    }
    Some(if cfg!(windows) { p.replace('/', "\\") } else { p })
}

#[derive(Clone, Default)]
struct Summary {
    title: String,
    cwd: Option<String>,
    sub: bool,
    modified: f64,
}
static IDX: Lazy<Mutex<(Option<Instant>, HashMap<String, Summary>)>> = Lazy::new(|| Mutex::new((None, HashMap::new())));

fn summaries() -> HashMap<String, Summary> {
    let prev = {
        let l = IDX.lock();
        if let Some(at) = l.0 {
            if at.elapsed().as_millis() < 1500 {
                return l.1.clone();
            }
        }
        l.1.clone()
    };
    let mut map: HashMap<String, Summary> = HashMap::new();
    let db_file = home().join("conversation_summaries.db");
    if db_file.exists() {
        let r = (|| {
            let db = io::open_ro(&db_file, 200).ok_or(())?;
            let rows = io::sqlite_rows(&db, "SELECT conversation_id, title, preview, status, workspace_uris, nesting_depth, last_modified_time FROM conversation_summaries", &[]).map_err(|_| ())?;
            for r in rows {
                let ws: Vec<Value> = r.get("workspace_uris").and_then(|x| x.as_str()).and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok()).unwrap_or_default();
                let cwd = ws.iter().filter_map(|u| uri_to_path(&io::js_string_or_empty(Some(u)))).find(|s| !s.is_empty());
                static FRAC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\.\d{3})\d+").unwrap());
                let modified = if truthy(r.get("last_modified_time")) {
                    let s = io::js_string(&r["last_modified_time"]).replacen(' ', "T", 1);
                    let s = FRAC.replace(&s, "$1").into_owned();
                    io::date_parse(&s).unwrap_or(f64::NAN)
                } else {
                    0.0
                };
                map.insert(
                    io::js_string_or_empty(r.get("conversation_id")),
                    Summary {
                        title: r.get("title").filter(|x| truthy(Some(x))).map(io::js_string).unwrap_or_default(),
                        cwd,
                        sub: io::num(r.get("nesting_depth")) > 0.0,
                        modified,
                    },
                );
            }
            Ok::<(), ()>(())
        })();
        if r.is_err() && !prev.is_empty() {
            return prev; // locked or changed: keep what we had
        }
    }
    // cwd fallback: cache/last_conversations.json maps folder → its latest conversation
    if let Some(Value::Object(last)) = io::read_json(&home().join("cache").join("last_conversations.json")) {
        for (dir, cid) in last {
            let cid = io::js_string(&cid);
            match map.get_mut(&cid) {
                Some(s) if s.cwd.is_none() => s.cwd = Some(dir),
                Some(_) => {}
                None => {
                    map.insert(cid, Summary { cwd: Some(dir), ..Default::default() });
                }
            }
        }
    }
    *IDX.lock() = (Some(Instant::now()), map.clone());
    map
}

fn still_saved(cid: &str) -> bool {
    let dir = home().join("conversations");
    if !dir.exists() {
        return true;
    }
    dir.join(format!("{cid}.db")).exists()
}

fn user_text(c: Option<&Value>) -> String {
    static REQ: Lazy<Regex> = Lazy::new(|| Regex::new(r"<USER_REQUEST>\s*([\s\S]*?)\s*</USER_REQUEST>").unwrap());
    static META: Lazy<Regex> = Lazy::new(|| Regex::new(r"<ADDITIONAL_METADATA>[\s\S]*?</ADDITIONAL_METADATA>|<USER_SETTINGS_CHANGE>[\s\S]*?</USER_SETTINGS_CHANGE>").unwrap());
    let s = if truthy(c) { io::js_string(c.unwrap()) } else { String::new() };
    if let Some(m) = REQ.captures(&s) {
        return m[1].to_string();
    }
    io::trim(&META.replace_all(&s, "")).to_string()
}
fn plain_links(t: &str) -> String {
    static L: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[([^\]\n]*)\]\((file://[^)\s]+)\)").unwrap());
    L.replace_all(t, |c: &regex::Captures| format!("`{}`", uri_to_path(&c[2]).unwrap_or_default())).into_owned()
}
fn result_text(c: Option<&Value>) -> String {
    static H: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(?:(?:Created|Completed) At: [^\n]*\n)+").unwrap());
    let s = if truthy(c) { io::js_string(c.unwrap()) } else { String::new() };
    io::trim(&H.replace(&s, "")).to_string()
}

fn map_tool(name: &Value, a: Option<&Value>) -> (Value, Value) {
    let empty = json!({});
    let a = a.filter(|x| truthy(Some(x))).unwrap_or(&empty);
    let g = |k: &str| a.get(k).cloned();
    let first = |ks: &[&str]| ks.iter().find_map(|k| a.get(*k).filter(|v| truthy(Some(v))).cloned());
    let nn = |ks: &[&str]| ks.iter().find_map(|k| a.get(*k).filter(|v| !v.is_null()).cloned());
    let file = first(&["AbsolutePath", "Path", "TargetFile", "FilePath"]);
    let obj = |pairs: Vec<(&str, Option<Value>)>| {
        let mut m = Map::new();
        for (k, v) in pairs {
            if let Some(v) = v {
                m.insert(k.into(), v);
            }
        }
        Value::Object(m)
    };
    let n = name.as_str().unwrap_or("");
    match n {
        "run_command" => (
            json!("Bash"),
            obj(vec![
                ("command", Some(first(&["CommandLine", "Command"]).unwrap_or(json!("")))),
                ("description", g("toolSummary").filter(|v| truthy(Some(v)))),
                ("cwd", g("Cwd").filter(|v| truthy(Some(v)))),
            ]),
        ),
        "read_file" | "view_file" => (json!("Read"), obj(vec![("file_path", file)])),
        "write_file" | "write_to_file" => (json!("Write"), obj(vec![("file_path", file), ("content", nn(&["Content"]).or_else(|| g("CodeContent")))])),
        "edit_file" | "replace_file_content" => (
            json!("Edit"),
            obj(vec![("file_path", file), ("old_string", nn(&["Target"]).or_else(|| g("TargetContent"))), ("new_string", nn(&["Replacement"]).or_else(|| g("ReplacementContent")))]),
        ),
        "grep_search" => (json!("Grep"), obj(vec![("pattern", first(&["Query"]).or_else(|| g("Pattern"))), ("path", first(&["SearchPath"]).or_else(|| g("SearchDirectory")))])),
        "list_dir" => (json!("LS"), obj(vec![("path", first(&["DirectoryPath"]).or(file))])),
        "search_web" => (json!("WebSearch"), obj(vec![("query", first(&["query"]).or_else(|| g("Query")))])),
        "read_url_content" => (json!("WebFetch"), obj(vec![("url", first(&["Url"]).or_else(|| g("url")))])),
        "update_steps" => {
            static DONE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^(done|completed?)$").unwrap());
            static RUN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^(in_progress|running|active)$").unwrap());
            let steps = a.get("steps").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            let todos: Vec<Value> = steps
                .iter()
                .map(|s| {
                    let c = s.get("title").filter(|v| truthy(Some(v))).or_else(|| s.get("content").filter(|v| truthy(Some(v))));
                    let st = s.get("status").map(io::js_string).unwrap_or_else(|| "undefined".into());
                    let st = if truthy(Some(s)) { st } else { "false".into() };
                    json!({ "content": c.map(io::js_string).unwrap_or_default(),
                        "status": if DONE.is_match(&st) { "completed" } else if RUN.is_match(&st) { "in_progress" } else { "pending" } })
                })
                .collect();
            (json!("TodoWrite"), json!({ "todos": todos }))
        }
        _ => (name.clone(), a.clone()),
    }
}

impl Harness for Antigravity {
    fn id(&self) -> &'static str {
        "antigravity"
    }
    fn label(&self) -> &'static str {
        "Antigravity"
    }
    fn binary(&self) -> &'static str {
        "agy"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        home().exists() || installed_exe().exists() || io::on_path(&["agy"])
    }
    fn launch_binary(&self) -> Option<String> {
        let exe = installed_exe();
        let s = exe.to_string_lossy();
        Some(if exe.exists() && !s.chars().any(char::is_whitespace) { s.replace('\\', "/") } else { "agy".into() })
    }
    fn sessions_root(&self) -> PathBuf {
        root()
    }
    fn list_folders(&self) -> Vec<String> {
        if root().exists() { vec![format!("{PREFIX}brain")] } else { vec![] }
    }
    fn folder_path(&self, _f: &str) -> PathBuf {
        root()
    }
    fn list_transcripts(&self, _dir: &Path) -> Vec<String> {
        io::ls(&root())
            .into_iter()
            .filter(|(n, d, _)| *d && still_saved(n))
            .filter_map(|(n, _, _)| log_for(&root().join(n)))
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        let abs = io::norm_abs(p);
        let parts: Vec<&str> = abs.split(['\\', '/']).collect();
        let i = parts.iter().rposition(|x| *x == ".system_generated")?;
        if i > 0 { Some(parts[i - 1].to_string()) } else { None }
    }
    fn transcript_path(&self, row: &Value) -> Option<String> {
        if let Some(f) = tstr(row, "sessionFile") {
            return Some(f.into());
        }
        let sid = tstr(row, "sessionId")?;
        log_for(&root().join(sid)).map(|p| p.to_string_lossy().into_owned())
    }
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        if parts.len() == 4 && parts[1] == ".system_generated" && parts[2] == "logs" && (parts[3] == "transcript.jsonl" || parts[3] == "transcript_full.jsonl") {
            Some(format!("{PREFIX}brain"))
        } else {
            None
        }
    }
    fn virtual_folder_mtime(&self, dir: &Path) -> Option<f64> {
        if !io::same_path(dir, &root()) {
            return None;
        }
        let mut m: f64 = 0.0;
        for (n, d, _) in io::ls(&root()) {
            if d {
                if let Some(f) = log_for(&root().join(n)) {
                    if let Some(s) = io::fs_stat(&f) {
                        m = m.max(s.mtime_ms);
                    }
                }
            }
        }
        Some(m)
    }
    /// Steps in order, one per step_index (the last copy written wins).
    fn read_entries(&self, p: &str) -> Result<Vec<Value>, String> {
        let compact = p.ends_with("transcript.jsonl");
        let mut by: Vec<(f64, Value)> = vec![];
        let mut pos: HashMap<String, usize> = HashMap::new();
        for mut s in io::read_jsonl(p)? {
            let Some(idx) = s.get("step_index").and_then(|x| x.as_f64()) else { continue };
            if compact {
                if let Some(calls) = s.get_mut("tool_calls").and_then(|x| x.as_array_mut()) {
                    for c in calls.iter_mut() {
                        if let Some(args) = c.get_mut("args").filter(|x| truthy(Some(x))).and_then(|x| x.as_object_mut()) {
                            for (_, v) in args.iter_mut() {
                                if let Value::String(st) = v {
                                    if let Ok(parsed) = serde_json::from_str::<Value>(st) {
                                        *v = parsed;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let key = io::js_num_string(idx);
            match pos.get(&key) {
                Some(&i) => by[i].1 = s,
                None => {
                    pos.insert(key, by.len());
                    by.push((idx, s));
                }
            }
        }
        by.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(by.into_iter().map(|x| x.1).collect())
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let sid = self.session_id_from_path(p)?;
        let meta = summaries().get(&sid).cloned().unwrap_or_default();
        if meta.sub {
            return None;
        }
        let steps = self.read_entries(p).ok()?;
        let ty = |s: &Value| s.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
        let users: Vec<&Value> = steps.iter().filter(|s| ty(s) == "USER_INPUT" && !io::trim(&user_text(s.get("content"))).is_empty()).collect();
        let first_user = users.first()?;
        let mut cwd = meta.cwd.clone();
        if cwd.is_none() {
            'o: for s in &steps {
                for c in s.get("tool_calls").and_then(|x| x.as_array()).into_iter().flatten() {
                    // the first non-empty one: an empty Cwd leaves the JS `!cwd` check open
                    if let Some(cw) = c.get("args").and_then(|a| a.get("Cwd")).and_then(|x| x.as_str()).filter(|x| !x.is_empty()) {
                        cwd = Some(cw.to_string());
                        break 'o;
                    }
                }
            }
        }
        let cwd = cwd?;
        let st = io::fs_stat(Path::new(p))?;
        let first = io::slice16(io::trim(&user_text(first_user.get("content"))), 120);
        let talk: Vec<&Value> = steps.iter().filter(|s| ty(s) == "USER_INPUT" || (ty(s) == "PLANNER_RESPONSE" && truthy(s.get("content")))).collect();
        let times: Vec<String> = steps.iter().filter(|s| truthy(s.get("created_at"))).map(|s| io::js_string(&s["created_at"])).collect();
        let mm = if meta.modified.is_finite() { meta.modified } else { 0.0 };
        Some(Sess {
            session_id: sid,
            folder: folder.into(),
            project_path: Some(cwd),
            runtime: "antigravity".into(),
            session_file: Some(p.into()),
            summary: first.clone(),
            first_prompt: first,
            created: times.first().cloned().unwrap_or_else(|| st.birth_iso()),
            modified: io::iso_ms(mm.max(st.mtime_ms)),
            file_mtime: st.mtime_iso(),
            message_count: talk.len() as i64,
            text_content: talk.iter().map(|s| if ty(s) == "USER_INPUT" { user_text(s.get("content")) } else { io::js_string(&s["content"]) }).collect::<Vec<_>>().join("\n"),
            ai_title: if meta.title.is_empty() { None } else { Some(meta.title.clone()) },
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, steps: Vec<Value>) -> Vec<Value> {
        static EXIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^Command exited with code (-?\d+)").unwrap());
        let mut out = vec![];
        let mut pending: std::collections::VecDeque<String> = Default::default();
        let mut n = 0;
        for s in &steps {
            let ts = s.get("created_at");
            let put = |t: &str, msg: Value| {
                let mut o = Map::new();
                o.insert("type".into(), json!(t));
                if let Some(x) = ts {
                    o.insert("timestamp".into(), x.clone());
                }
                o.insert("message".into(), msg);
                Value::Object(o)
            };
            let ty = s.get("type").and_then(|t| t.as_str()).unwrap_or("");
            let src = s.get("source").and_then(|t| t.as_str()).unwrap_or("");
            if ty == "USER_INPUT" {
                pending.clear();
                let text = user_text(s.get("content"));
                if !io::trim(&text).is_empty() {
                    out.push(put("user", json!({ "role": "user", "content": [{ "type": "text", "text": text }] })));
                }
                continue;
            }
            if ty == "PLANNER_RESPONSE" {
                let mut content = vec![];
                if truthy(s.get("thinking")) {
                    content.push(json!({ "type": "thinking", "thinking": s["thinking"] }));
                }
                if truthy(s.get("content")) {
                    content.push(json!({ "type": "text", "text": plain_links(&io::js_string(&s["content"])) }));
                }
                for c in s.get("tool_calls").and_then(|x| x.as_array()).into_iter().flatten() {
                    n += 1;
                    let tid = format!("agy-{}-{}", io::js_string_or_empty(s.get("step_index")), n);
                    let (name, input) = map_tool(c.get("name").unwrap_or(&Value::Null), c.get("args"));
                    content.push(json!({ "type": "tool_use", "id": tid, "name": name, "input": input }));
                    pending.push_back(tid);
                }
                if !content.is_empty() {
                    let model = if truthy(s.get("model")) { s["model"].clone() } else { Value::Null };
                    out.push(put("assistant", json!({ "role": "assistant", "model": model, "content": content })));
                }
                continue;
            }
            if ty == "ERROR_MESSAGE" {
                let t = if truthy(s.get("error")) { s.get("error") } else { s.get("content") };
                if truthy(t) {
                    out.push(put("assistant", json!({ "role": "assistant", "content": [{ "type": "text", "text": format!("⚠ {}", io::js_string(t.unwrap())) }] })));
                }
                continue;
            }
            if matches!(ty, "CHECKPOINT" | "SYSTEM_MESSAGE" | "EPHEMERAL_MESSAGE" | "CONVERSATION_HISTORY") || src == "SYSTEM" || src == "SYSTEM_SDK" {
                continue;
            }
            if pending.is_empty() {
                continue;
            }
            let status = s.get("status").and_then(|t| t.as_str()).unwrap_or("");
            if status == "RUNNING" {
                continue;
            }
            let tid = pending.pop_front().unwrap();
            let text = result_text(s.get("content"));
            let exit: Option<f64> = match s.get("exit_code") {
                Some(Value::Number(x)) => x.as_f64(),
                _ => EXIT.captures(&text).and_then(|c| c[1].parse().ok()),
            };
            let content = if status == "ERROR" {
                if truthy(s.get("error")) { io::js_string(&s["error"]) } else if !text.is_empty() { text.clone() } else { "Failed".into() }
            } else {
                text.clone()
            };
            out.push(put("user", json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": tid, "content": content,
                "is_error": status == "ERROR" || exit.map(|e| e != 0.0).unwrap_or(false) }] })));
        }
        out
    }
    fn launch_args(&self, sid: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut a: Vec<String> = if is_new { vec![] } else { vec!["--conversation".into(), sid.into()] };
        if truthy(Some(o)) {
            let pm = o.get("permissionMode").and_then(|x| x.as_str());
            if truthy(o.get("dangerouslySkipPermissions")) {
                a.push("--dangerously-skip-permissions".into());
            } else if pm == Some("plan") {
                a.extend(["--mode".into(), "plan".into()]);
            } else if pm == Some("acceptEdits") {
                a.extend(["--mode".into(), "accept-edits".into()]);
            } else if pm == Some("auto") {
                a.extend(["--mode".into(), "auto".into()]);
            }
            if truthy(o.get("agyModel")) {
                a.extend(["--model".into(), io::js_string(&o["agyModel"])]);
            }
            if let Some(e) = o.get("effort").and_then(|x| x.as_str()) {
                if ["none", "low", "medium", "high", "xhigh", "max"].contains(&e) {
                    a.extend(["--effort".into(), e.into()]);
                }
            }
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
        let sid = self.session_id_from_path(p)?;
        let m = summaries().get(&sid).cloned().unwrap_or_default();
        let mut updated = if m.modified.is_finite() { m.modified } else { 0.0 };
        if let Some(s) = io::fs_stat(Path::new(p)) {
            updated = updated.max(s.mtime_ms);
        }
        let created = self
            .read_entries(p)
            .ok()
            .and_then(|e| e.first().cloned())
            .map(|f| tstr(&f, "created_at").and_then(io::date_parse).unwrap_or(f64::NAN))
            .unwrap_or(0.0);
        Some(json!({ "sessionId": sid, "cwd": m.cwd, "createdAt": io::jnum(created), "updatedAt": io::jnum(updated) }))
    }
    fn matches_launch(&self, s: &Value, l: &Value) -> bool {
        if tstr(s, "sessionId").is_none() || !io::same_dir(tstr(s, "cwd"), tstr(l, "projectPath")) {
            return false;
        }
        let c = io::num(s.get("createdAt"));
        let t = if c.is_finite() && c != 0.0 { c } else { io::num(s.get("updatedAt")) };
        t >= io::num(l.get("spawnedAt")) - 5000.0
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)input|approval|approve|permission|allow").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if msg.is_empty() {
            None
        } else {
            Some("idle")
        }
    }
}
