//! Agents Claude started from a session (the Agent tool: subagents, forks), for the chat's agent
//! cards. Claude Code keeps each one's transcript next to the session:
//! `<id>/subagents/agent-<agentId>.jsonl`, with a `.meta.json` holding the tool call it came from,
//! its description, type, model and whether it finished. Each transcript is read once, then only
//! from where it was last read, and lines are searched as bytes before any JSON parsing.
use crate::util::{ok, Args, R};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
struct Progress {
    size: u64,
    steps: u64,
    /// what the agent used so far, counted the way Claude Code shows it
    tokens: u64,
    last: Option<(String, String)>,
    first_at: Option<String>,
    last_at: Option<String>,
}

static SCAN: Lazy<Mutex<HashMap<PathBuf, Progress>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static FILES: Lazy<Mutex<HashMap<String, PathBuf>>> = Lazy::new(|| Mutex::new(HashMap::new()));

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "cl-agents" => ok(Value::Array(agents(&a.str(0)))),
        _ => None,
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn timestamp(line: &[u8]) -> Option<String> {
    const K: &[u8] = b"\"timestamp\":\"";
    let i = line.windows(K.len()).position(|w| w == K)? + K.len();
    let end = line[i..].iter().position(|&b| b == b'"')?;
    Some(String::from_utf8_lossy(&line[i..i + end]).into_owned())
}

fn progress(file: &Path) -> Option<Progress> {
    let len = fs::metadata(file).ok()?.len();
    let mut c = SCAN.lock().get(file).cloned().unwrap_or_default();
    if len < c.size {
        c = Progress::default();
    }
    if len > c.size {
        let mut f = fs::File::open(file).ok()?;
        f.seek(SeekFrom::Start(c.size)).ok()?;
        let mut buf = Vec::with_capacity((len - c.size) as usize);
        f.take(len - c.size).read_to_end(&mut buf).ok()?;
        if let Some(end) = buf.iter().rposition(|&b| b == b'\n') {
            for line in buf[..end].split(|&b| b == b'\n') {
                if line.is_empty() {
                    continue;
                }
                if let Some(ts) = timestamp(line) {
                    if c.first_at.is_none() {
                        c.first_at = Some(ts.clone());
                    }
                    c.last_at = Some(ts);
                }
                if !contains(line, b"\"assistant\"") {
                    continue;
                }
                let Ok(o) = serde_json::from_slice::<Value>(line) else { continue };
                if o.get("type").and_then(|t| t.as_str()) != Some("assistant") {
                    continue;
                }
                if let Some(u) = o.pointer("/message/usage") {
                    let n: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"].iter().filter_map(|k| u.get(*k)?.as_u64()).sum();
                    if n > 0 { c.tokens = n; }
                }
                for b in o.pointer("/message/content").and_then(|v| v.as_array()).into_iter().flatten() {
                    if b.get("type").and_then(|t| t.as_str()) != Some("tool_use") {
                        continue;
                    }
                    c.steps += 1;
                    let inp = b.get("input").cloned().unwrap_or(Value::Null);
                    let what = ["command", "file_path", "pattern", "url", "query", "description", "skill"]
                        .iter()
                        .find_map(|k| inp.get(*k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
                        .unwrap_or("");
                    let first: String = what.lines().next().unwrap_or("").chars().take(200).collect();
                    c.last = Some((b.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(), first));
                }
            }
            c.size += end as u64 + 1;
        }
    }
    SCAN.lock().insert(file.to_path_buf(), c.clone());
    Some(c)
}

fn session_file(id: &str) -> Option<PathBuf> {
    if let Some(f) = FILES.lock().get(id).filter(|f| f.exists()) {
        return Some(f.clone());
    }
    let root = crate::util::claude_projects_dir();
    let name = format!("{id}.jsonl");
    for e in fs::read_dir(&root).ok()?.flatten() {
        let f = e.path().join(&name);
        if f.is_file() {
            FILES.lock().insert(id.to_string(), f.clone());
            return Some(f);
        }
    }
    None
}

pub fn agents(id: &str) -> Vec<Value> {
    let valid = (8..=80).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return vec![];
    }
    let Some(file) = session_file(id) else { return vec![] };
    agents_in(&file.with_extension("").join("subagents"))
}

fn agents_in(dir: &Path) -> Vec<Value> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    let mut out = vec![];
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let Some(agent) = n.strip_prefix("agent-").and_then(|r| r.strip_suffix(".meta.json")) else { continue };
        let Ok(meta) = fs::read(e.path()).map_err(|_| ()).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| ())) else { continue };
        let s = |k: &str| meta.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let tool = s("toolUseId");
        if tool.is_empty() {
            continue;
        }
        let file = dir.join(format!("agent-{agent}.jsonl"));
        let p = progress(&file).unwrap_or_default();
        // seconds since anything was written for it: one left over from before a restart is not running
        let idle = [e.path(), file].iter().filter_map(|f| fs::metadata(f).ok()?.modified().ok()?.elapsed().ok()).min().map(|d| d.as_secs());
        let secs = p.first_at.as_deref().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|t| (chrono::Utc::now().timestamp() - t.timestamp()).max(0));
        let finished = ["finished", "stoppedByUser"].iter().any(|k| meta.get(*k).and_then(|v| v.as_bool()) == Some(true));
        out.push(json!({
            "agentId": agent, "toolUseId": tool, "type": s("agentType"), "description": s("description"),
            "model": s("model"), "finished": finished,
            "stopped": meta.get("stoppedByUser").and_then(|v| v.as_bool()).unwrap_or(false), "tokens": p.tokens, "idle": idle, "secs": secs,
            "depth": meta.get("spawnDepth").and_then(|v| v.as_i64()).unwrap_or(1),
            "steps": p.steps, "last": p.last.map(|(name, what)| json!({ "name": name, "what": what })),
            "startedAt": p.first_at, "updatedAt": p.last_at,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_agents_incrementally() {
        let dir = std::env::temp_dir().join(format!("rl-agents-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("agent-a1.meta.json"), r#"{"agentType":"fork","description":"Fix the bug","toolUseId":"toolu_1","model":"claude-opus-5-5","finished":false,"spawnDepth":1}"#).unwrap();
        let j = dir.join("agent-a1.jsonl");
        fs::write(&j, concat!(
            r#"{"type":"user","timestamp":"2026-12-16T10:00:00.000Z","message":{"content":"go"}}"#, "\n",
            r#"{"type":"assistant","timestamp":"2026-12-16T10:00:05.000Z","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"C:\\a.txt"}}]}}"#, "\n",
        )).unwrap();
        let a = agents_in(&dir);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0]["type"], "fork");
        assert_eq!(a[0]["steps"], 1);
        assert_eq!(a[0]["last"]["name"], "Read");
        assert_eq!(a[0]["startedAt"], "2026-12-16T10:00:00.000Z");
        // appended, including a partial line that must wait for its newline
        let mut f = fs::OpenOptions::new().append(true).open(&j).unwrap();
        use std::io::Write;
        f.write_all(br#"{"type":"assistant","timestamp":"2026-12-16T10:01:00.000Z","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"cargo test\nmore"}}]}}"#).unwrap();
        f.write_all(b"\n{\"type\":\"assistant\",\"timest").unwrap();
        drop(f);
        let a = agents_in(&dir);
        assert_eq!(a[0]["steps"], 2);
        assert_eq!(a[0]["last"]["what"], "cargo test");
        assert_eq!(a[0]["updatedAt"], "2026-12-16T10:01:00.000Z");
        let _ = fs::remove_dir_all(&dir);
    }
}
