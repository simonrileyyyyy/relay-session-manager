// Claude Code harness (port of src/harnesses/claude.js).
//
//   - transcript layout: ~/.claude/projects/<encoded-project>/<sessionId>.jsonl
//   - transcript format: one JSON object per line
//   - launch flags: --session-id / --resume / --fork-session / ...
use super::io::{self, tstr, truthy};
use super::lite;
use super::{Harness, Sess};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub struct Claude;

/// ~/.claude (RELAY_CLAUDE_HOME overrides it, for tests).
pub fn claude_home() -> PathBuf {
    io::env_path("RELAY_CLAUDE_HOME").unwrap_or_else(|| crate::util::home().join(".claude"))
}
/// ~/.claude/projects (RELAY_CLAUDE_PROJECTS_DIR overrides it, for tests).
pub fn projects_dir() -> PathBuf {
    io::env_path("RELAY_CLAUDE_PROJECTS_DIR").unwrap_or_else(|| match io::env_path("RELAY_CLAUDE_HOME") {
        Some(h) => h.join("projects"),
        None => crate::util::claude_projects_dir(),
    })
}

const HEAD_BYTES: u64 = 4096;
static BASH_RE: Lazy<Regex> = Lazy::new(|| Regex::new("<bash-input>|<bash-stdout>|<local-command-caveat>").unwrap());
static TASK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"<scheduled-task\s+name="([^"]+)""#).unwrap());
const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn extract_cwd_from_jsonl(p: &Path) -> Option<String> {
    let mut cwd: Option<String> = None;
    let mut f = File::open(p).ok()?;
    let end = f.metadata().ok()?.len();
    let mut read_cwd = |line: &str| -> bool {
        // a line can only have a top-level "cwd" key if its text has `"cwd"` in it, or spells
        // the key with a \u escape: the rest (a long session's big snapshot lines) is not parsed
        if !io::may_have_key(line.as_bytes(), b"\"cwd\"") {
            return true;
        }
        if let Some(e) = io::parse(line) {
            if let Some(c) = tstr(&e, "cwd") {
                cwd = Some(c.to_string());
                return false;
            }
            if truthy(e.get("cwd")) {
                cwd = Some(io::js_string(&e["cwd"]));
                return false;
            }
        }
        true
    };
    let scan = io::scan_lines(&mut f, 0, end, &mut read_cwd).ok()?;
    if !scan.stopped && !scan.tail.is_empty() {
        read_cwd(&scan.tail);
    }
    drop(read_cwd);
    cwd
}

/// Text of a transcript entry's message (string, content string, or text blocks).
#[cfg(test)]
fn entry_text(msg: Option<&Value>) -> String {
    match msg {
        Some(Value::String(s)) => s.clone(),
        Some(m) => match m.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(a)) => a
                .iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text") && b.get("text").map(|t| t.is_string()).unwrap_or(false))
                .map(|b| b["text"].as_str().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        },
        None => String::new(),
    }
}

#[derive(Default)]
struct St {
    summary: String,
    message_count: i64,
    text_parts: Vec<String>,
    slug: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    first_ts: Option<String>,
    last_ts: Option<String>,
}

fn opt_s(v: &Value, k: &str) -> Option<String> {
    tstr(v, k).map(String::from)
}

fn state_from(prev: &Value) -> St {
    let tc = tstr(prev, "textContent");
    St {
        summary: tstr(prev, "summary").unwrap_or("").to_string(),
        message_count: prev.get("messageCount").and_then(|x| x.as_i64()).unwrap_or(0),
        text_parts: tc.map(|t| vec![t.to_string()]).unwrap_or_default(),
        slug: opt_s(prev, "slug"),
        custom_title: opt_s(prev, "customTitle"),
        ai_title: opt_s(prev, "aiTitle"),
        first_ts: opt_s(prev, "firstTimestamp"),
        last_ts: opt_s(prev, "lastTimestamp"),
    }
}

/// The text of a line's message, as entry_text gives it.
fn lite_text(msg: &Option<lite::Message>) -> String {
    match msg {
        Some(lite::Message::Str(s)) => s.to_string(),
        Some(lite::Message::Obj(Some(lite::Content::Str(s)))) => s.to_string(),
        Some(lite::Message::Obj(Some(lite::Content::Texts(t)))) => t.join("\n"),
        _ => String::new(),
    }
}

/// One transcript line into the running state. Reads only the fields it needs (see lite.rs):
/// the same result as `apply_line_value`, without copying a screenshot's megabyte of base64.
fn apply_line(line: &str, st: &mut St) {
    let Some(e) = lite::parse_claude_line(line) else { return };
    if let Some(ts) = lite::tstr(&e.timestamp) {
        if st.first_ts.as_deref().map(|f| ts < f).unwrap_or(true) {
            st.first_ts = Some(ts.to_string());
        }
        if st.last_ts.as_deref().map(|l| ts > l).unwrap_or(true) {
            st.last_ts = Some(ts.to_string());
        }
    }
    if st.slug.is_none() {
        if let Some(s) = lite::tstr(&e.slug) {
            st.slug = Some(s.to_string());
        }
    }
    let ty = lite::sstr(&e.ty).unwrap_or("");
    if ty == "custom-title" {
        if let Some(t) = lite::tstr(&e.custom_title) {
            st.custom_title = Some(t.to_string());
        }
    }
    if ty == "ai-title" {
        if let Some(t) = lite::tstr(&e.ai_title) {
            st.ai_title = Some(t.to_string());
        }
    }
    let role = lite::sstr(&e.role).unwrap_or("");
    let is_conv = ty == "user" || ty == "assistant" || (ty == "message" && (role == "user" || role == "assistant"));
    if is_conv {
        st.message_count += 1;
    }
    let wants_summary = st.summary.is_empty() && (ty == "user" || (ty == "message" && role == "user"));
    if !is_conv && !wants_summary {
        return; // the text would not be used
    }
    let text = lite_text(&e.message);
    if wants_summary && !text.is_empty() && !BASH_RE.is_match(&text) {
        st.summary = match TASK_RE.captures(&text) {
            Some(c) => format!("Scheduled: {}", &c[1]),
            None => io::slice16(&text, 120),
        };
    }
    if is_conv && !text.is_empty() {
        st.text_parts.push(text);
    }
}

/// The reference implementation (a full parse into a Value), for the tests.
#[cfg(test)]
fn apply_line_value(line: &str, st: &mut St) {
    let Some(entry) = io::parse(line) else { return };
    if let Some(ts) = tstr(&entry, "timestamp") {
        if st.first_ts.as_deref().map(|f| ts < f).unwrap_or(true) {
            st.first_ts = Some(ts.to_string());
        }
        if st.last_ts.as_deref().map(|l| ts > l).unwrap_or(true) {
            st.last_ts = Some(ts.to_string());
        }
    }
    if st.slug.is_none() {
        if let Some(s) = tstr(&entry, "slug") {
            st.slug = Some(s.to_string());
        }
    }
    let ty = entry.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if ty == "custom-title" {
        if let Some(t) = tstr(&entry, "customTitle") {
            st.custom_title = Some(t.to_string());
        }
    }
    if ty == "ai-title" {
        if let Some(t) = tstr(&entry, "aiTitle") {
            st.ai_title = Some(t.to_string());
        }
    }
    let role = entry.get("role").and_then(|t| t.as_str()).unwrap_or("");
    let is_conv = ty == "user" || ty == "assistant" || (ty == "message" && (role == "user" || role == "assistant"));
    if is_conv {
        st.message_count += 1;
    }
    let text = entry_text(entry.get("message"));
    if st.summary.is_empty() && (ty == "user" || (ty == "message" && role == "user")) {
        if !text.is_empty() && !BASH_RE.is_match(&text) {
            st.summary = match TASK_RE.captures(&text) {
                Some(c) => format!("Scheduled: {}", &c[1]),
                None => io::slice16(&text, 120),
            };
        }
    }
    if is_conv && !text.is_empty() {
        st.text_parts.push(text);
    }
}

fn hash_head(f: &mut File, size: u64) -> Result<String, String> {
    use sha1::{Digest, Sha1};
    use std::io::{Seek, SeekFrom};
    let n = HEAD_BYTES.min(size) as usize;
    if n == 0 {
        return Ok(String::new());
    }
    let mut buf = vec![0u8; n];
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    f.read_exact(&mut buf).map_err(|_| "JSONL head changed during read".to_string())?;
    let mut h = Sha1::new();
    h.update(format!("{}:", io::dev_ino(f)).as_bytes());
    h.update(&buf);
    Ok(format!("v3:{}", hex::encode(h.finalize())))
}

/// Parse metadata in bounded chunks, resuming an append-only transcript from the cached row.
pub fn read_claude_file(file_path: &str, folder: &str, project_path: Option<&str>, prev: Option<&Value>) -> Option<Sess> {
    let session_id = Claude.session_id_from_path(file_path)?;
    let mut f = File::open(file_path).ok()?;
    let m = f.metadata().ok()?;
    let stat = io::meta_stat(&m);
    let file_mtime = stat.mtime_iso();
    let head_hash = hash_head(&mut f, stat.size).ok()?;
    let can_resume = match prev {
        Some(p) if !head_hash.is_empty() => {
            let ib = p.get("indexedBytes").and_then(|x| x.as_i64()).unwrap_or(0);
            tstr(p, "runtime") == Some("claude")
                && tstr(p, "sessionId") == Some(session_id.as_str())
                && tstr(p, "sessionFile") == Some(file_path)
                && tstr(p, "headHash") == Some(head_hash.as_str())
                && ib > 0
                && (ib as u64) <= stat.size
                && ((ib as u64) < stat.size || tstr(p, "fileMtime") == Some(file_mtime.as_str()))
        }
        _ => false,
    };
    let mut st = if can_resume { state_from(prev.unwrap()) } else { St::default() };
    let start = if can_resume { prev.unwrap()["indexedBytes"].as_i64().unwrap_or(0) as u64 } else { 0 };
    let scan = io::scan_lines(&mut f, start, stat.size, |line| {
        apply_line(line, &mut st);
        true
    })
    .ok()?;
    if !scan.tail.is_empty() {
        apply_line(&scan.tail, &mut st);
    }
    let after = io::meta_stat(&f.metadata().ok()?);
    if after.size < stat.size || (after.size == stat.size && after.mtime_ms != stat.mtime_ms) {
        return None;
    }
    if st.summary.is_empty() || st.message_count < 1 {
        return None;
    }
    Some(Sess {
        session_id,
        folder: folder.to_string(),
        project_path: project_path.map(String::from),
        runtime: "claude".into(),
        session_file: Some(file_path.to_string()),
        first_prompt: st.summary.clone(),
        summary: st.summary,
        created: st.first_ts.clone().unwrap_or_else(|| stat.birth_iso()),
        modified: st.last_ts.clone().unwrap_or_else(|| file_mtime.clone()),
        file_mtime,
        message_count: st.message_count,
        text_content: st.text_parts.join("\n"),
        slug: st.slug,
        custom_title: st.custom_title,
        ai_title: st.ai_title,
        first_timestamp: st.first_ts,
        last_timestamp: st.last_ts,
        head_hash: Some(head_hash),
        indexed_bytes: if scan.tail.is_empty() { scan.consumed as i64 } else { 0 },
    })
}

impl Harness for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn label(&self) -> &'static str {
        "Claude"
    }
    fn binary(&self) -> &'static str {
        "claude"
    }
    fn folder_prefix(&self) -> Option<&'static str> {
        None
    }
    fn groups_by_project(&self) -> bool {
        true
    }
    fn available(&self) -> bool {
        self.sessions_root().exists()
    }
    fn sessions_root(&self) -> PathBuf {
        projects_dir()
    }
    fn list_folders(&self) -> Vec<String> {
        io::ls(&self.sessions_root()).into_iter().filter(|(n, d, _)| *d && n != ".git").map(|(n, _, _)| n).collect()
    }
    fn folder_path(&self, folder: &str) -> PathBuf {
        self.sessions_root().join(folder)
    }
    /// The project a folder belongs to, read out of any transcript it contains.
    fn derive_project_path(&self, dir: &Path) -> Option<String> {
        let entries = io::ls(dir);
        if entries.is_empty() && std::fs::read_dir(dir).is_err() {
            return None;
        }
        // a session that was moved here still starts with its old folder: one that fits the name wins
        let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut other = None;
        for (name, _, is_file) in &entries {
            if *is_file && name.ends_with(".jsonl") {
                if let Some(c) = extract_cwd_from_jsonl(&dir.join(name)) {
                    if crate::m_projects::encode_project_path(&c).eq_ignore_ascii_case(&folder) {
                        return Some(c);
                    }
                    other.get_or_insert(c);
                }
            }
        }
        if other.is_some() {
            return other;
        }
        // session subdirectories (UUID folders with subagent .jsonl files)
        for (name, is_dir, _) in &entries {
            if !is_dir {
                continue;
            }
            let sub = dir.join(name);
            for (sf, sd, sfile) in io::ls(&sub) {
                let mut jsonl: Option<PathBuf> = None;
                if sfile && sf.ends_with(".jsonl") {
                    jsonl = Some(sub.join(&sf));
                } else if sd && sf == "subagents" {
                    if let Ok(rd) = std::fs::read_dir(sub.join("subagents")) {
                        let files: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".jsonl")).collect();
                        if let Some(first) = files.first() {
                            jsonl = Some(sub.join("subagents").join(first));
                        }
                    }
                }
                if let Some(j) = jsonl {
                    if let Some(c) = extract_cwd_from_jsonl(&j) {
                        return Some(c);
                    }
                }
            }
        }
        None
    }
    fn list_transcripts(&self, dir: &Path) -> Vec<String> {
        match std::fs::read_dir(dir) {
            Ok(rd) => rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|f| f.ends_with(".jsonl"))
                .map(|f| dir.join(f).to_string_lossy().into_owned())
                .collect(),
            Err(_) => vec![],
        }
    }
    fn session_id_from_path(&self, p: &str) -> Option<String> {
        let base = Path::new(p).file_name()?.to_string_lossy().into_owned();
        Some(base.strip_suffix(".jsonl").map(String::from).unwrap_or(base))
    }
    fn transcript_path(&self, row: &Value) -> Option<String> {
        if let Some(f) = tstr(row, "sessionFile") {
            return Some(f.to_string());
        }
        let folder = io::js_string_or_empty(row.get("folder"));
        let sid = io::js_string_or_empty(row.get("sessionId"));
        Some(self.folder_path(&folder).join(format!("{sid}.jsonl")).to_string_lossy().into_owned())
    }
    fn read_session_file(&self, p: &str, folder: &str, project: Option<&str>, prev: Option<&Value>) -> Option<Sess> {
        read_claude_file(p, folder, project, prev)
    }
    fn to_viewer_entries(&self, entries: Vec<Value>) -> Vec<Value> {
        entries
    }
    fn launch_args(&self, session_id: &str, is_new: bool, o: &Value) -> Vec<String> {
        let mut args: Vec<String> = vec![];
        let s = |k: &str| io::js_string_or_empty(o.get(k));
        if truthy(o.get("allowedTools")) {
            args.push("--allowedTools".into());
            args.push(s("allowedTools"));
        }
        if truthy(o.get("addDirs")) {
            for d in s("addDirs").split(',').map(io::trim).filter(|d| !d.is_empty()) {
                args.push("--add-dir".into());
                args.push(d.to_string());
            }
        }
        if truthy(o.get("forkFrom")) {
            args.extend(["--resume".to_string(), s("forkFrom"), "--fork-session".to_string()]);
        } else if is_new {
            args.extend(["--session-id".to_string(), session_id.to_string()]);
        } else {
            args.extend(["--resume".to_string(), session_id.to_string()]);
        }
        if truthy(Some(o)) {
            if truthy(o.get("dangerouslySkipPermissions")) {
                args.push("--dangerously-skip-permissions".into());
            } else if truthy(o.get("permissionMode")) {
                args.push("--permission-mode".into());
                args.push(s("permissionMode"));
            }
            if truthy(o.get("model")) {
                args.push("--model".into());
                args.push(s("model"));
            }
            if let Some(e) = o.get("effort").and_then(|x| x.as_str()) {
                if EFFORT_LEVELS.contains(&e) {
                    args.push("--effort".into());
                    args.push(e.into());
                }
            }
            if o.get("remoteControl").and_then(|x| x.as_str()) == Some("on") {
                args.push("--remote-control".into());
            }
            if is_new && truthy(o.get("worktree")) {
                args.push("--worktree".into());
                if truthy(o.get("worktreeName")) {
                    args.push(s("worktreeName"));
                }
            }
            if truthy(o.get("chrome")) {
                args.push("--chrome".into());
            }
        }
        if truthy(o.get("appendSystemPrompt")) {
            args.push("--append-system-prompt".into());
            args.push(s("appendSystemPrompt"));
        }
        if is_new && !truthy(o.get("forkFrom")) && truthy(o.get("initialPrompt")) {
            args.push(s("initialPrompt"));
        }
        args
    }
    fn needs_id_detection(&self, _is_new: bool, o: &Value) -> bool {
        truthy(o.get("forkFrom"))
    }
    fn has_launch_matcher(&self) -> bool {
        true
    }
    fn read_launch_signals(&self, p: &str) -> Option<Value> {
        let head = {
            let mut f = File::open(p).ok()?;
            let mut buf = Vec::new();
            (&mut f).take(524_288).read_to_end(&mut buf).ok()?;
            String::from_utf8_lossy(&buf).into_owned()
        };
        let (mut forked, mut cwd, mut started): (Option<String>, Option<String>, Option<String>) = (None, None, None);
        for line in head.split('\n') {
            if line.is_empty() {
                continue;
            }
            let Some(e) = io::parse(line) else { continue };
            let ty = e.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if ty == "file-history-snapshot" {
                continue;
            }
            if forked.is_none() {
                if let Some(s) = e.get("forkedFrom").and_then(|f| tstr(f, "sessionId")) {
                    forked = Some(s.to_string());
                }
            }
            if cwd.is_none() {
                cwd = tstr(&e, "cwd").map(String::from);
            }
            if started.is_none() {
                started = tstr(&e, "timestamp").map(String::from);
            }
            if ty == "user" || ty == "assistant" {
                break;
            }
        }
        Some(json!({
            "sessionId": self.session_id_from_path(p), "originator": null, "forkedFrom": forked,
            "cwd": cwd, "startedAt": started, "isSubagent": false,
        }))
    }
    fn matches_launch(&self, s: &Value, l: &Value) -> bool {
        let Some(fork) = tstr(l, "forkFrom") else { return false };
        if tstr(s, "sessionId").is_none() {
            return false;
        }
        if tstr(s, "forkedFrom") != Some(fork) {
            return false;
        }
        let Some(st) = tstr(s, "startedAt") else { return false };
        match io::date_parse(st) {
            Some(t) => t >= io::num(l.get("spawnedAt")) - 5000.0,
            None => false,
        }
    }
    fn parse_title_state(&self, title: &str) -> Option<&'static str> {
        let first = title.encode_utf16().next()?;
        if (0x2800..=0x28FF).contains(&first) || (0x25D0..=0x25D3).contains(&first) {
            return Some("busy");
        }
        if first == 0x2733 {
            return Some("idle");
        }
        None
    }
    fn classify_notification(&self, msg: &str) -> Option<&'static str> {
        static A: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)attention|approval|permission|needs your|wants to enter").unwrap());
        static I: Lazy<Regex> = Lazy::new(|| Regex::new("(?i)waiting for your input").unwrap());
        if A.is_match(msg) {
            Some("attention")
        } else if I.is_match(msg) {
            Some("idle")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod lite_tests {
    use super::*;

    fn run(lines: &[String], f: fn(&str, &mut St)) -> String {
        let mut st = St::default();
        for l in lines {
            f(l, &mut st);
        }
        format!("{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}", st.summary, st.message_count, st.text_parts, st.slug, st.custom_title, st.ai_title, st.first_ts, st.last_ts)
    }

    /// The field reader gives the same state as a full parse into a Value, on ordinary lines and
    /// on the odd ones: duplicate keys, escaped keys, wrong types, invalid JSON, out-of-range
    /// numbers, lone surrogates, deep nesting, non-object lines.
    #[test]
    fn lite_reader_matches_value_parse() {
        let mut lines: Vec<String> = vec![
            json!({ "type": "user", "timestamp": "2026-01-02T00:00:00Z", "message": { "role": "user", "content": "hello <b>" } }).to_string(),
            json!({ "type": "assistant", "timestamp": "2026-01-01T00:00:00Z", "slug": "s-1", "message": { "content": [{ "type": "text", "text": "a" }, { "type": "tool_use", "text": "no" }, "str", null, { "type": "text", "text": 5 }, { "type": "text", "text": "b\nc" }] } }).to_string(),
            json!({ "type": "custom-title", "customTitle": "Mine" }).to_string(),
            json!({ "type": "ai-title", "aiTitle": "" }).to_string(),
            json!({ "type": "ai-title", "aiTitle": "AI" }).to_string(),
            json!({ "type": "message", "role": "user", "message": "plain string message" }).to_string(),
            json!({ "type": "message", "role": "assistant", "message": 42 }).to_string(),
            json!({ "type": "user", "message": { "content": { "not": "array" } } }).to_string(),
            json!({ "type": "user", "message": [1, 2] }).to_string(),
            json!({ "type": "user", "message": { "content": [{ "type": "image", "source": { "data": "QUJD".repeat(5000) } }, { "type": "tool_result", "content": [{ "type": "text", "text": "inner" }] }] } }).to_string(),
            json!({ "type": "user", "isMeta": true, "message": { "content": "<bash-input>ls</bash-input>" } }).to_string(),
            json!({ "type": "user", "message": { "content": "<scheduled-task name=\"nightly\"> run" } }).to_string(),
            json!({ "type": 7, "timestamp": 5, "slug": ["x"], "role": {} }).to_string(),
            json!({ "type": "user", "timestamp": "", "slug": "", "message": { "content": "" } }).to_string(),
            json!([{ "type": "user" }]).to_string(),
            json!("just a string").to_string(),
            "null".into(),
            "12".into(),
            String::new(),
            "   ".into(),
            "{bad json".into(),
            r#"{"type":"user","message":{"content":"x"}} trailing"#.into(),
            r#"  {"type":"user","message":{"content":"spaces around"}}  "#.into(),
            // duplicate keys: the last one counts
            r#"{"type":"assistant","type":"user","message":{"content":"first"},"message":{"content":"second","content":"third"}}"#.into(),
            r#"{"type":"user","message":{"content":[{"type":"text","text":"a","type":"image"},{"type":"image","type":"text","text":"b","text":"c"}]}}"#.into(),
            // keys and values spelled with escapes
            r#"{"t\u0079pe":"user","message":{"cont\u0065nt":"esc\u00e9 \ud83d\ude00 \"q\" \\ \/"}}"#.into(),
            r#"{"type":"user","message":{"content":"lone \ud800 surrogate"}}"#.into(),
            r#"{"type":"user","message":{"content":"bad escape \x"}}"#.into(),
            // numbers: out of range is a parse error for a Value, also inside skipped parts
            r#"{"type":"user","n":1e400,"message":{"content":"big number"}}"#.into(),
            r#"{"type":"user","n":-1e308,"m":18446744073709551616,"message":{"content":"ok numbers"}}"#.into(),
            r#"{"type":"user","n":01,"message":{"content":"leading zero"}}"#.into(),
            "{\"type\":\"user\",\"message\":{\"content\":\"raw\u{1}control\"}}".into(),
            format!(r#"{{"type":"user","deep":{}1{},"message":{{"content":"deep"}}}}"#, "[".repeat(200), "]".repeat(200)),
            format!(r#"{{"type":"user","deep":{}1{},"message":{{"content":"ok deep"}}}}"#, "[".repeat(100), "]".repeat(100)),
            json!({ "type": "user", "timestamp": "2025-12-31T00:00:00Z", "message": { "role": "user", "content": [{ "type": "text", "text": "é".repeat(300) }] } }).to_string(),
        ];
        // the same set in another order (the summary comes from the first user line)
        let mut rev = lines.clone();
        rev.reverse();
        assert_eq!(run(&lines, apply_line), run(&lines, apply_line_value));
        assert_eq!(run(&rev, apply_line), run(&rev, apply_line_value));
        lines.retain(|l| l.contains("message"));
        assert_eq!(run(&lines, apply_line), run(&lines, apply_line_value));
    }
}
