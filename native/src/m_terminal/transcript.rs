// Reading bits of Claude transcripts for launching and re-keying sessions:
// main.js lastModelAndEffort, encode-project-path.js, and the signal readers
// of session-transitions.js and harnesses/claude.js.
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// JS String(v) for a JSON value.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// Mirror the Claude CLI's project-folder naming (encode-project-path.js).
pub fn encode_project_path(project_path: &str) -> String {
    // JS replaces per UTF-16 unit, so a character outside the BMP becomes two dashes
    let sanitized: String = project_path
        .encode_utf16()
        .map(|u| if u < 128 && (u as u8).is_ascii_alphanumeric() { u as u8 as char } else { '-' })
        .collect();
    if sanitized.len() <= 200 {
        return sanitized;
    }
    let mut h: i32 = 0;
    for u in project_path.encode_utf16() {
        h = (h << 5).wrapping_sub(h).wrapping_add(u as i32);
    }
    let abs = (h as i64).unsigned_abs();
    format!("{}-{}", &sanitized[..200], to_base36(abs))
}

fn to_base36(mut n: u64) -> String {
    if n == 0 {
        return "0".into();
    }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while n > 0 {
        out.push(digits[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// ~/.claude/projects
pub fn projects_dir() -> PathBuf {
    crate::util::claude_projects_dir()
}

/// harnesses/claude.js transcriptPath({ sessionId, folder, sessionFile })
pub fn claude_transcript_path(row: &Value) -> Option<PathBuf> {
    if let Some(f) = row.get("sessionFile").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(f));
    }
    let folder = row.get("folder").map(js_string).unwrap_or_else(|| "undefined".into());
    let id = row.get("sessionId").map(js_string).unwrap_or_else(|| "undefined".into());
    Some(projects_dir().join(folder).join(format!("{id}.jsonl")))
}

/// The first `max` bytes of a file, decoded lossily ('' when unreadable).
pub fn read_head(p: &Path, max: usize) -> String {
    let Ok(f) = std::fs::File::open(p) else { return String::new() };
    let mut buf = Vec::with_capacity(max.min(1 << 20));
    let _ = f.take(max as u64).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// The model and effort of a transcript's latest assistant turn, read from its tail.
pub fn last_model_and_effort(tp: Option<&Path>) -> (Option<String>, Option<String>) {
    let mut model: Option<String> = None;
    let mut effort: Option<String> = None;
    let Some(tp) = tp else { return (None, None) };
    let Ok(mut f) = std::fs::File::open(tp) else { return (None, None) };
    let Ok(size) = f.metadata().map(|m| m.len()) else { return (None, None) };
    // read backwards in 1 MB chunks; a line cut by a chunk edge is carried into the next
    // (earlier) chunk, so long lines are parsed whole
    let mut carry: Vec<u8> = Vec::new();
    let mut end = size;
    let mut tries = 0;
    while end > 0 && tries < 16 && model.is_none() {
        let len = (1024 * 1024).min(end);
        let mut chunk = vec![0u8; len as usize];
        if f.seek(SeekFrom::Start(end - len)).is_err() || f.read_exact(&mut chunk).is_err() {
            break;
        }
        end -= len;
        let mut buf = chunk;
        buf.extend_from_slice(&carry);
        // bytes before the first newline may belong to a longer line
        let first: Option<usize> = if end > 0 { buf.iter().position(|b| *b == b'\n') } else { None };
        carry = match first {
            Some(i) => buf[..i].to_vec(),
            None => Vec::new(),
        };
        let start = first.map(|i| i + 1).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[start..]);
        for l in text.split('\n').rev() {
            if !l.contains("\"type\":\"assistant\"") {
                continue;
            }
            let Ok(o) = serde_json::from_str::<Value>(l) else { continue };
            if o.get("type").and_then(|v| v.as_str()) != Some("assistant") || o.get("isSidechain").map(crate::util::truthy).unwrap_or(false) {
                continue;
            }
            let m = [o.get("requestedModel"), o.pointer("/message/model")].into_iter().flatten().find(|v| crate::util::truthy(v));
            let Some(m) = m else { continue };
            let m = js_string(m);
            if m == "<synthetic>" {
                continue;
            }
            model = Some(m);
            if let Some(e) = [o.get("perTurnEffort"), o.get("effort")].into_iter().flatten().find(|v| crate::util::truthy(v)) {
                effort = Some(js_string(e));
            }
            break;
        }
        if first.is_none() && end > 0 {
            carry = buf; // no line break in this chunk at all: keep growing it
        }
        tries += 1;
    }
    (model, effort)
}

/// The slug of a session, from the first lines of its transcript (plan-accept detection).
pub fn session_slug(jsonl: &Path) -> Option<String> {
    let head = read_head(jsonl, 8192);
    for line in head.split('\n').filter(|l| !l.is_empty()) {
        // JSON.parse throws on a cut line and the JS gives up there
        let entry: Value = serde_json::from_str(line).ok()?;
        if let Some(s) = entry.get("slug").filter(|v| crate::util::truthy(v)) {
            return Some(js_string(s));
        }
    }
    None
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct NewSignals {
    pub forked_from: Option<String>,
    pub plan_content: bool,
    pub slug: Option<String>,
    pub parent_session_id: Option<String>,
    pub has_snapshots: bool,
}

/// session-transitions.js readNewSessionSignals
pub fn read_new_session_signals(p: &Path) -> NewSignals {
    let head = read_head(p, 524288);
    if head.is_empty() && std::fs::metadata(p).is_err() {
        return NewSignals::default();
    }
    let mut s = NewSignals::default();
    for line in head.split('\n').filter(|l| !l.is_empty()) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            // JSON.parse threw: the whole read counts as nothing found
            return NewSignals::default();
        };
        let ty = entry.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if ty == "file-history-snapshot" {
            s.has_snapshots = true;
            continue;
        }
        if let Some(ff) = entry.get("forkedFrom").filter(|v| crate::util::truthy(v)) {
            s.forked_from = ff.get("sessionId").filter(|v| !v.is_null()).map(js_string);
        }
        if entry.get("planContent").map(crate::util::truthy).unwrap_or(false) {
            s.plan_content = true;
        }
        if s.slug.is_none() {
            if let Some(v) = entry.get("slug").filter(|v| crate::util::truthy(v)) {
                s.slug = Some(js_string(v));
            }
        }
        if s.parent_session_id.is_none() {
            if let Some(v) = entry.get("sessionId").filter(|v| crate::util::truthy(v)) {
                s.parent_session_id = Some(js_string(v));
            }
        }
        if ty == "user" || ty == "assistant" {
            break;
        }
    }
    s
}

static SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#""slug"\s*:\s*"([^"]+)""#).unwrap());

/// session-transitions.js readOldSessionTail: (has ExitPlanMode, last slug)
pub fn read_old_session_tail(p: &Path) -> (bool, Option<String>) {
    let Ok(mut f) = std::fs::File::open(p) else { return (false, None) };
    let Ok(size) = f.metadata().map(|m| m.len()) else { return (false, None) };
    let n = size.min(8192);
    let mut buf = vec![0u8; n as usize];
    if f.seek(SeekFrom::Start(size - n)).is_err() || f.read_exact(&mut buf).is_err() {
        return (false, None);
    }
    let tail = String::from_utf8_lossy(&buf);
    let slug = SLUG_RE.captures_iter(&tail).last().map(|c| c[1].to_string());
    (tail.contains("ExitPlanMode"), slug)
}

/// harnesses/claude.js readLaunchSignals: (sessionId, forkedFrom, startedAt)
pub struct LaunchSignals {
    pub session_id: String,
    pub forked_from: Option<String>,
    pub started_at: Option<String>,
}

pub fn claude_read_launch_signals(p: &Path) -> Option<LaunchSignals> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut buf = vec![0u8; 524288];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    let mut forked_from = None;
    let mut started_at = None;
    for line in head.split('\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
        let ty = entry.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if ty == "file-history-snapshot" {
            continue;
        }
        if forked_from.is_none() {
            if let Some(v) = entry.pointer("/forkedFrom/sessionId").filter(|v| crate::util::truthy(v)) {
                forked_from = Some(js_string(v));
            }
        }
        if started_at.is_none() {
            if let Some(v) = entry.get("timestamp").filter(|v| crate::util::truthy(v)) {
                started_at = Some(js_string(v));
            }
        }
        if ty == "user" || ty == "assistant" {
            break;
        }
    }
    let name = p.file_name()?.to_string_lossy().into_owned();
    let session_id = name.strip_suffix(".jsonl").unwrap_or(&name).to_string();
    Some(LaunchSignals { session_id, forked_from, started_at })
}

const SPAWN_SKEW_MS: i64 = 5000;

/// harnesses/claude.js matchesLaunch: a fork, by the parent id it records and its start time.
pub fn claude_matches_launch(sig: &LaunchSignals, fork_from: Option<&str>, spawned_at: i64) -> bool {
    let Some(ff) = fork_from else { return false };
    if sig.session_id.is_empty() || sig.forked_from.as_deref() != Some(ff) {
        return false;
    }
    let Some(started) = sig.started_at.as_deref().and_then(parse_date_ms) else { return false };
    started >= spawned_at - SPAWN_SKEW_MS
}

/// Date.parse for the ISO timestamps transcripts carry.
pub fn parse_date_ms(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-term-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    #[test]
    fn encode() {
        assert_eq!(encode_project_path(r"C:\Users\x\my proj"), "C--Users-x-my-proj");
        let long = "a/".repeat(150);
        let e = encode_project_path(&long);
        assert!(e.starts_with(&"a-".repeat(100)));
        assert_eq!(e.len() > 201, true);
        assert_eq!(to_base36(36 * 36 + 1), "101");
    }

    #[test]
    fn model_and_effort_from_tail() {
        let p = tmp("model.jsonl");
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"model":"claude-old"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","requestedModel":"opus","effort":"high","message":{{"model":"claude-opus-x"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","isSidechain":true,"message":{{"model":"side"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"model":"<synthetic>"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{}}}}"#).unwrap();
        // a long line larger than nothing in particular, and a final cut line
        write!(f, r#"{{"type":"assistant","message":{{"model":"cut"#).unwrap();
        drop(f);
        assert_eq!(last_model_and_effort(Some(&p)), (Some("opus".into()), Some("high".into())));
        assert_eq!(last_model_and_effort(None), (None, None));
    }

    #[test]
    fn model_across_chunk_edges() {
        // a 1.5 MB line: the reader must carry it across the 1 MB boundary
        let p = tmp("big.jsonl");
        let pad = "x".repeat(1_500_000);
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, r#"{{"type":"assistant","perTurnEffort":"max","message":{{"model":"m1","pad":"{pad}"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","pad":"{pad}"}}"#).unwrap();
        drop(f);
        assert_eq!(last_model_and_effort(Some(&p)), (Some("m1".into()), Some("max".into())));
    }

    #[test]
    fn signals() {
        let p = tmp("sig.jsonl");
        std::fs::write(
            &p,
            "{\"type\":\"file-history-snapshot\"}\n{\"type\":\"user\",\"sessionId\":\"parent\",\"slug\":\"s-1\",\"forkedFrom\":{\"sessionId\":\"src\"},\"timestamp\":\"2026-01-01T00:00:10.000Z\"}\n",
        )
        .unwrap();
        let s = read_new_session_signals(&p);
        assert_eq!(s.forked_from.as_deref(), Some("src"));
        assert_eq!(s.parent_session_id.as_deref(), Some("parent"));
        assert_eq!(s.slug.as_deref(), Some("s-1"));
        assert!(s.has_snapshots);
        let l = claude_read_launch_signals(&p).unwrap();
        assert_eq!(l.session_id, "sig");
        let t = parse_date_ms("2026-01-01T00:00:10.000Z").unwrap();
        assert!(claude_matches_launch(&l, Some("src"), t + 4000));
        assert!(!claude_matches_launch(&l, Some("src"), t + 6000));
        assert!(!claude_matches_launch(&l, Some("other"), t));
        assert_eq!(session_slug(&p).as_deref(), Some("s-1"));
        let (exit, slug) = read_old_session_tail(&p);
        assert!(!exit);
        assert_eq!(slug.as_deref(), Some("s-1"));
    }
}

/// The job id of a live Claude background session (claude --bg) for `session_id`, from
/// Claude's own registry (~/.claude/sessions/<pid>.json, kind "bg"). None when there is no
/// such session or its process is gone.
pub fn background_job(session_id: &str) -> Option<String> {
    let dir = crate::util::claude_home().join("sessions");
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.extension().map(|x| x != "json").unwrap_or(true) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        if v.get("sessionId").and_then(|x| x.as_str()) != Some(session_id) || v.get("kind").and_then(|x| x.as_str()) != Some("bg") {
            continue;
        }
        let Some(pid) = v.get("pid").and_then(|x| x.as_u64()) else { continue };
        if !pid_alive(pid as u32) {
            continue;
        }
        let job = v.get("jobId").and_then(|x| x.as_str()).map(String::from).unwrap_or_else(|| session_id.chars().take(8).collect());
        if job.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Some(job);
        }
    }
    None
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
            || std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false)
    }
}
