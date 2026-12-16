// OpenAI Codex harness (port of src/harnesses/codex.js).
//
// Transcripts live at $CODEX_HOME/sessions/YYYY/MM/DD/rollout-<ts>-<id>.jsonl(.zst), so a
// folder is a DATE and one folder holds sessions from many projects.
use super::io::{self, tstr, truthy};
use super::{Harness, Sess};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Codex;

const PREFIX: &str = "codex/";
static ROLLOUT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^rollout-.*-([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\.jsonl(?:\.zst)?$").unwrap()
});
static INJECTED_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*<[a-z_]+>").unwrap());

pub fn codex_home() -> PathBuf {
    match io::env_path("CODEX_HOME") {
        Some(p) => PathBuf::from(io::norm_abs(&p.to_string_lossy())),
        None => crate::util::home().join(".codex"),
    }
}

struct TitleCache {
    path: PathBuf,
    mtime: f64,
    size: u64,
    titles: HashMap<String, Option<String>>,
}
static TITLES: Mutex<Option<TitleCache>> = Mutex::new(None);

fn subdirs(d: &Path) -> Vec<String> {
    io::ls(d).into_iter().filter(|(_, dir, _)| *dir).map(|(n, _, _)| n).collect()
}
fn all_digits(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_subagent_meta(p: &Value) -> bool {
    p.get("thread_source").and_then(|x| x.as_str()) == Some("subagent")
        || truthy(p.get("parent_thread_id"))
        || truthy(p.get("agent_path"))
        || truthy(p.get("agent_nickname"))
}

fn message_text(p: &Value) -> String {
    match p.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter(|c| {
                matches!(c.get("type").and_then(|t| t.as_str()), Some("text" | "input_text" | "output_text"))
                    && c.get("text").map(|t| t.is_string()).unwrap_or(false)
            })
            .map(|c| c["text"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn parts_text(parts: Option<&Value>) -> String {
    match parts {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(|p| p.get("text").and_then(|t| t.as_str()).unwrap_or("")).collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

fn call_id(p: &Value) -> Value {
    if truthy(p.get("call_id")) {
        p["call_id"].clone()
    } else if truthy(p.get("id")) {
        p["id"].clone()
    } else {
        Value::Null
    }
}

impl Harness for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn label(&self) -> &'static str {
        "Codex"
    }
    fn binary(&self) -> &'static str {
        "codex"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        Some(PREFIX)
    }
    fn groups_by_project(&self) -> bool {
        false
    }
    fn available(&self) -> bool {
        self.sessions_root().exists()
    }
    fn sessions_root(&self) -> PathBuf {
        codex_home().join("sessions")
    }
    fn list_folders(&self) -> Vec<String> {
        let root = self.sessions_root();
        let mut out = vec![];
        for y in subdirs(&root) {
            if !all_digits(&y, 4) {
                continue;
            }
            for m in subdirs(&root.join(&y)) {
                if !all_digits(&m, 2) {
                    continue;
                }
                for d in subdirs(&root.join(&y).join(&m)) {
                    if !all_digits(&d, 2) {
                        continue;
                    }
                    out.push(format!("{PREFIX}{y}/{m}/{d}"));
                }
            }
        }
        out
    }
    fn folder_path(&self, folder: &str) -> PathBuf {
        let mut p = self.sessions_root();
        for part in folder.split('/') {
            p.push(part);
        }
        p
    }
    fn list_transcripts(&self, dir: &Path) -> Vec<String> {
        match std::fs::read_dir(dir) {
            Ok(rd) => rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|f| ROLLOUT_RE.is_match(f))
                .map(|f| dir.join(f).to_string_lossy().into_owned())
                .collect(),
            Err(_) => vec![],
        }
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        let base = Path::new(p).file_name()?.to_string_lossy().into_owned();
        ROLLOUT_RE.captures(&base).map(|c| c[1].to_string())
    }
    fn title_index_path(&self) -> Option<PathBuf> {
        Some(codex_home().join("session_index.jsonl"))
    }
    fn read_session_titles(&self) -> Option<Option<HashMap<String, Option<String>>>> {
        let path = self.title_index_path()?;
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Some(HashMap::new())),
            Err(_) => return Some(None),
        };
        let st = io::meta_stat(&meta);
        {
            let c = TITLES.lock();
            if let Some(c) = c.as_ref() {
                if c.path == path && c.mtime == st.mtime_ms && c.size == st.size {
                    return Some(Some(c.titles.clone()));
                }
            }
        }
        let mut titles = HashMap::new();
        let r = io::for_each_line(&path.to_string_lossy(), |line| {
            if io::trim(line).is_empty() {
                return;
            }
            let Some(e) = io::parse(line) else { return };
            let (Some(id), Some(name)) = (e.get("id").and_then(|x| x.as_str()), e.get("thread_name").and_then(|x| x.as_str())) else { return };
            let t = io::trim(name);
            titles.insert(id.to_string(), if t.is_empty() { None } else { Some(t.to_string()) });
        });
        if r.is_err() {
            return Some(None);
        }
        *TITLES.lock() = Some(TitleCache { path, mtime: st.mtime_ms, size: st.size, titles: titles.clone() });
        Some(Some(titles))
    }
    fn read_session_file(&self, p: &str, folder: &str, _project: Option<&str>, _prev: Option<&Value>) -> Option<Sess> {
        let st = io::fs_stat(Path::new(p))?;
        let session_id = self.session_id_from_path(p)?;
        let mut project: Option<String> = None;
        let mut summary = String::new();
        let mut count = 0i64;
        let mut parts: Vec<String> = vec![];
        let mut first_ts: Option<String> = None;
        let mut last_ts: Option<String> = None;
        let mut subagent = false;
        let mut on_line = |line: &str| -> bool {
            if line.is_empty() {
                return true;
            }
            let Some(e) = io::parse(line) else { return true };
            let ts = tstr(&e, "timestamp").map(String::from);
            if let Some(t) = &ts {
                if first_ts.as_deref().map(|f| t.as_str() < f).unwrap_or(true) {
                    first_ts = Some(t.clone());
                }
            }
            let Some(payload) = e.get("payload").filter(|x| truthy(Some(x))) else { return true };
            let ty = e.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if ty == "session_meta" {
                if is_subagent_meta(payload) {
                    subagent = true;
                    return false;
                }
                if project.is_none() {
                    project = tstr(payload, "cwd").map(String::from);
                }
                return true;
            }
            if ty != "response_item" || payload.get("type").and_then(|t| t.as_str()) != Some("message") {
                return true;
            }
            let role = payload.get("role").and_then(|t| t.as_str()).unwrap_or("");
            if role != "user" && role != "assistant" {
                return true;
            }
            let text = message_text(payload);
            if role == "user" && INJECTED_RE.is_match(&text) {
                return true;
            }
            if let Some(t) = &ts {
                if last_ts.as_deref().map(|l| t.as_str() > l).unwrap_or(true) {
                    last_ts = Some(t.clone());
                }
            }
            count += 1;
            if summary.is_empty() && role == "user" && !text.is_empty() {
                summary = io::slice16(&text, 120);
            }
            if !text.is_empty() {
                parts.push(text);
            }
            true
        };
        if p.to_ascii_lowercase().ends_with(".zst") {
            // forEach ignores the early stop; the result is the same
            io::for_each_line(p, |l| {
                on_line(l);
            })
            .ok()?;
        } else {
            let mut f = std::fs::File::open(p).ok()?;
            let scan = io::scan_lines(&mut f, 0, st.size, &mut on_line).ok()?;
            if !scan.tail.is_empty() && !scan.stopped {
                on_line(&scan.tail);
            }
        }
        if subagent {
            return None;
        }
        let project = project?;
        if summary.is_empty() || count < 1 {
            return None;
        }
        Some(Sess {
            session_id,
            folder: folder.into(),
            project_path: Some(project),
            runtime: "codex".into(),
            session_file: Some(p.into()),
            first_prompt: summary.clone(),
            summary,
            created: first_ts.clone().unwrap_or_else(|| st.birth_iso()),
            modified: last_ts.or(first_ts).unwrap_or_else(|| st.birth_iso()),
            file_mtime: st.mtime_iso(),
            message_count: count,
            text_content: parts.join("\n"),
            ..Default::default()
        })
    }
    fn to_viewer_entries(&self, entries: Vec<Value>) -> Vec<Value> {
        let mut out = vec![];
        for e in entries {
            if e.get("type").and_then(|t| t.as_str()) != Some("response_item") {
                continue;
            }
            let Some(p) = e.get("payload").filter(|x| truthy(Some(x))) else { continue };
            let ts = e.get("timestamp").cloned();
            let mut rec = |v: Value| {
                let mut v = v;
                if let (Some(t), Some(o)) = (&ts, v.as_object_mut()) {
                    // keep `timestamp` second, as in the JS object literal
                    let mut m = serde_json::Map::new();
                    for (k, x) in o.iter() {
                        m.insert(k.clone(), x.clone());
                        if k == "type" {
                            m.insert("timestamp".into(), t.clone());
                        }
                    }
                    *o = m;
                }
                out.push(v);
            };
            match p.get("type").and_then(|t| t.as_str()) {
                Some("message") => {
                    let role = p.get("role").and_then(|t| t.as_str()).unwrap_or("");
                    if role != "user" && role != "assistant" {
                        continue;
                    }
                    let text = parts_text(p.get("content"));
                    if text.is_empty() || (role == "user" && INJECTED_RE.is_match(&text)) {
                        continue;
                    }
                    rec(json!({ "type": role, "message": { "role": role, "content": [{ "type": "text", "text": text }] } }));
                }
                Some("reasoning") => {
                    let text = parts_text(p.get("summary"));
                    if text.is_empty() {
                        continue;
                    }
                    rec(json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "thinking", "thinking": text }] } }));
                }
                Some("custom_tool_call" | "function_call") => {
                    let input = match p.get("input") {
                        Some(v) if !v.is_null() => v.clone(),
                        _ => match p.get("arguments") {
                            Some(v) if !v.is_null() => v.clone(),
                            _ => json!(""),
                        },
                    };
                    let name = if truthy(p.get("name")) { p["name"].clone() } else { json!("tool") };
                    rec(json!({ "type": "assistant", "message": { "role": "assistant", "content": [{
                        "type": "tool_use", "id": call_id(p), "name": name, "input": input }] } }));
                }
                Some("custom_tool_call_output" | "function_call_output") => {
                    rec(json!({ "type": "user", "message": { "role": "user", "content": [{
                        "type": "tool_result", "tool_use_id": call_id(p), "content": parts_text(p.get("output")) }] } }));
                }
                _ => {}
            }
        }
        out
    }
    fn launch_args(&self, session_id: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut args: Vec<String> = [
            "-c", "tui.notifications=true",
            "-c", "tui.notification_method=\"osc9\"",
            "-c", "tui.notification_condition=\"always\"",
            "-c", "tui.terminal_title=[\"activity\",\"project-name\"]",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if truthy(o.get("forkFrom")) {
            args.splice(0..0, ["fork".to_string(), io::js_string(&o["forkFrom"])]);
        } else if !is_new {
            args.splice(0..0, ["resume".to_string(), session_id.to_string()]);
        }
        if truthy(Some(o)) {
            let sandbox = o.get("codexSandbox").and_then(|x| x.as_str()).unwrap_or("");
            if truthy(o.get("dangerouslySkipPermissions")) {
                args.push("--dangerously-bypass-approvals-and-sandbox".into());
            } else {
                if ["read-only", "workspace-write", "danger-full-access"].contains(&sandbox) {
                    args.push("--sandbox".into());
                    args.push(sandbox.into());
                }
                if let Some(a) = o.get("codexApproval").and_then(|x| x.as_str()) {
                    if ["on-request", "never"].contains(&a) {
                        args.push("--ask-for-approval".into());
                        args.push(a.into());
                    }
                }
            }
            if truthy(o.get("codexModel")) {
                args.push("--model".into());
                args.push(io::js_string(&o["codexModel"]));
            }
            if let Some(e) = o.get("codexEffort").and_then(|x| x.as_str()) {
                if ["low", "medium", "high", "xhigh", "max", "ultra"].contains(&e) {
                    args.push("-c".into());
                    args.push(format!("model_reasoning_effort=\"{e}\""));
                }
            }
            let can_add = !truthy(o.get("dangerouslySkipPermissions")) && (sandbox == "workspace-write" || sandbox == "danger-full-access");
            if truthy(o.get("addDirs")) && can_add {
                for d in io::js_string(&o["addDirs"]).split(',').map(io::trim).filter(|d| !d.is_empty()) {
                    args.push("--add-dir".into());
                    args.push(d.into());
                }
            }
        }
        if is_new && !truthy(o.get("forkFrom")) && truthy(o.get("initialPrompt")) {
            args.push(io::js_string(&o["initialPrompt"]));
        }
        args
    }
    fn needs_id_detection(&self, is_new: bool, _o: &Value) -> bool {
        is_new
    }
    fn launch_env(&self, temp_id: &str) -> Option<Value> {
        let tag: String = temp_id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        Some(json!({ "CODEX_INTERNAL_ORIGINATOR_OVERRIDE": format!("relay_{tag}") }))
    }
    fn has_launch_matcher(&self) -> bool {
        true
    }
    fn read_launch_signals(&self, p: &str) -> Option<Value> {
        let head = io::read_head(p, 65536).ok()?;
        let nl = head.find('\n')?;
        let e = io::parse(&head[..nl])?;
        if e.get("type").and_then(|t| t.as_str()) != Some("session_meta") {
            return None;
        }
        let empty = json!({});
        let pl = e.get("payload").filter(|x| truthy(Some(x))).unwrap_or(&empty);
        let or_null = |v: Option<&str>| v.map(|s| json!(s)).unwrap_or(Value::Null);
        Some(json!({
            "sessionId": self.session_id_from_path(p),
            "originator": or_null(tstr(pl, "originator")),
            "forkedFrom": or_null(tstr(pl, "forked_from_id")),
            "cwd": or_null(tstr(pl, "cwd")),
            "startedAt": or_null(tstr(pl, "timestamp").or_else(|| tstr(&e, "timestamp"))),
            "isSubagent": is_subagent_meta(pl),
        }))
    }
    fn matches_launch(&self, s: &Value, l: &Value) -> bool {
        if truthy(s.get("isSubagent")) || tstr(s, "sessionId").is_none() {
            return false;
        }
        let after_spawn = || match tstr(s, "startedAt").and_then(io::date_parse) {
            Some(t) => t >= io::num(l.get("spawnedAt")) - 5000.0,
            None => false,
        };
        if let Some(fork) = tstr(l, "forkFrom") {
            return tstr(s, "forkedFrom") == Some(fork) && after_spawn();
        }
        let orig = tstr(s, "originator");
        if let Some(tag) = tstr(l, "tag") {
            if orig == Some(tag) {
                return true;
            }
        }
        if orig.map(|o| o.starts_with("relay_")).unwrap_or(false) {
            return false;
        }
        match tstr(l, "projectPath") {
            Some(pp) if s.get("cwd").and_then(|c| c.as_str()) == Some(pp) => after_spawn(),
            _ => false,
        }
    }
    fn parse_title_state(&self, title: &str) -> Option<&'static str> {
        if title.is_empty() {
            return None;
        }
        if title.to_lowercase().contains("action required") {
            return Some("attention");
        }
        if title.chars().any(|c| ('\u{2800}'..='\u{28FF}').contains(&c)) {
            return Some("busy");
        }
        Some("idle")
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^approval requested\b").unwrap());
        let t = io::trim(msg);
        if t.is_empty() {
            None
        } else if A.is_match(t) {
            Some("attention")
        } else {
            Some("idle")
        }
    }
    /// Codex's model list, from the cache its own model picker reads.
    fn read_model_catalog(&self) -> Vec<Value> {
        let Some(data) = std::fs::read_to_string(codex_home().join("models_cache.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
            return vec![];
        };
        let mut out = vec![];
        for m in data.get("models").and_then(|x| x.as_array()).into_iter().flatten() {
            let Some(slug) = tstr(m, "slug") else { continue };
            let levels = m.get("supported_reasoning_levels").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            let efforts: Vec<Value> = levels
                .iter()
                .filter_map(|l| match l {
                    Value::String(s) => Some(s.clone()),
                    o => tstr(o, "effort").map(String::from),
                })
                .filter(|e| !e.is_empty())
                .map(Value::String)
                .collect();
            out.push(json!({
                "slug": slug,
                "label": tstr(m, "display_name").unwrap_or(slug),
                "efforts": efforts,
                "defaultEffort": m.get("default_reasoning_level").and_then(|x| x.as_str()),
                "visible": m.get("visibility").and_then(|x| x.as_str()) != Some("hide"),
            }));
        }
        out
    }
}
