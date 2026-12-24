// The chat view's transcript reads (main.js cl-transcript, cl-transcript-before,
// otherTranscript) and the Files panel's "what this session changed" (rl-session-changes,
// rl-change-original, rl-change-undo, rl-open-in-editor).
//
// Offsets returned to the page are byte positions in the real file: the page passes them
// back to read only what was appended since.
use crate::m_harnesses::{self as harnesses, claude, io};
use crate::util::{ok, Args, R};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub mod share;

// ---------- clIsPrompt / clSlim ----------

fn t(v: Option<&Value>) -> bool {
    io::truthy(v)
}
fn ty(o: &Value) -> &str {
    o.get("type").and_then(|x| x.as_str()).unwrap_or("")
}

/// A message you typed (not a tool result, meta note or subagent turn).
pub fn is_prompt(o: &Value) -> bool {
    if ty(o) != "user" || t(o.get("isMeta")) || t(o.get("isSidechain")) || !t(o.get("message")) {
        return false;
    }
    match o["message"].get("content") {
        Some(Value::String(_)) => true,
        Some(Value::Array(a)) => a.iter().any(|b| b.get("type").and_then(|x| x.as_str()) == Some("text")),
        _ => false,
    }
}

fn cut(v: Option<&Value>, n: usize) -> String {
    let s = io::js_string_or_empty(v);
    if io::len16(&s) > n { format!("{}\n…", io::slice16(&s, n)) } else { s }
}
fn cut_s(s: &str, n: usize) -> String {
    if io::len16(s) > n { format!("{}\n…", io::slice16(s, n)) } else { s.to_string() }
}
fn num_or0(v: Option<&Value>) -> Value {
    if t(v) { v.unwrap().clone() } else { json!(0) }
}
fn img(b: &Value) -> Option<Value> {
    let src = b.get("source").filter(|x| t(Some(x)))?;
    if src.get("type").and_then(|x| x.as_str()) != Some("base64") {
        return None;
    }
    let data = if t(src.get("data")) { io::js_string(&src["data"]) } else { String::new() };
    if io::len16(&data) >= 5_000_000 {
        return None;
    }
    let mt = src.get("media_type").map(io::js_string).unwrap_or_else(|| "undefined".into());
    Some(json!({ "t": "img", "src": format!("data:{mt};base64,{data}") }))
}
fn with_opt(mut m: Map<String, Value>, k: &str, v: Option<&Value>) -> Map<String, Value> {
    if let Some(v) = v {
        m.insert(k.into(), v.clone());
    }
    m
}

/// Keep only what the chat view draws; tool output and inputs are capped.
pub fn slim(o: &Value) -> Option<Value> {
    if !o.is_object() || t(o.get("isSidechain")) {
        return None;
    }
    let sub = o.get("subtype").and_then(|x| x.as_str());
    let ty = ty(o);
    if ty == "system" && sub == Some("turn_duration") {
        let mut r = json!({ "k": "dur", "ms": num_or0(o.get("durationMs")) });
        if let Some(at) = o.get("timestamp").filter(|a| a.is_string()) { r["at"] = at.clone(); }
        return Some(r);
    }
    if ty == "system" && sub == Some("compact_boundary") {
        let empty = json!({});
        let cm = o.get("compactMetadata").filter(|x| t(Some(x))).unwrap_or(&empty);
        return Some(json!({ "k": "compact", "auto": cm.get("trigger").and_then(|x| x.as_str()) == Some("auto"),
            "pre": num_or0(cm.get("preTokens")), "post": num_or0(cm.get("postTokens")) }));
    }
    // /config, /context … and what they printed: Claude Code saves these as system lines, not as messages
    if ty == "system" && sub == Some("local_command") {
        let c = o.get("content").and_then(|x| x.as_str()).filter(|c| c.contains("<command-name>") || c.contains("<local-command-stdout>"))?;
        let v = match c.strip_prefix("<local-command-stdout>") {
            Some(rest) => format!("<local-command-stdout>{}</local-command-stdout>", cut_s(rest.trim_end_matches("</local-command-stdout>"), 20_000)),
            None => c.to_string(),
        };
        return Some(json!({ "k": "user", "parts": [{ "t": "text", "v": v }], "uuid": Value::Null }));
    }
    // Up took the waiting messages back into the box
    if ty == "queue-operation" && o.get("operation").and_then(|x| x.as_str()) == Some("popAll") {
        return Some(json!({ "k": "unqueue" }));
    }
    // a command that ran in the background is over (one that only has something to say gives no status)
    if ty == "queue-operation" && o.get("operation").and_then(|x| x.as_str()) == Some("enqueue") {
        let c = o.get("content").and_then(|x| x.as_str()).filter(|c| c.trim_start().starts_with("<task-notification>") && c.contains("<status>"))?;
        let id = c.split_once("<task-id>")?.1.split_once("</task-id>")?.0.trim();
        return Some(json!({ "k": "over", "id": id }));
    }
    let uuid = if t(o.get("uuid")) { o["uuid"].clone() } else { Value::Null };
    if ty == "attachment" {
        if let Some(att) = o.get("attachment").filter(|x| t(Some(x))) {
            let origin_ok = match att.get("origin").filter(|x| t(Some(x))) {
                None => true,
                Some(or) => or.get("kind").and_then(|x| x.as_str()) == Some("human"),
            };
            if att.get("type").and_then(|x| x.as_str()) == Some("queued_command") && origin_ok {
                let mut parts = vec![];
                match att.get("prompt") {
                    Some(Value::String(q)) => parts.push(json!({ "t": "text", "v": q })),
                    Some(Value::Array(q)) => {
                        for b in q {
                            match b.get("type").and_then(|x| x.as_str()) {
                                Some("text") => parts.push(json!({ "t": "text", "v": if t(b.get("text")) { b["text"].clone() } else { json!("") } })),
                                Some("image") => {
                                    if let Some(i) = img(b) {
                                        parts.push(i);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                return if parts.is_empty() { None } else { Some(json!({ "k": "user", "parts": parts, "uuid": uuid, "queued": true })) };
            }
        }
    }
    if ty == "user" && t(o.get("message")) && !t(o.get("isMeta")) && !t(o.get("isCompactSummary")) && !t(o.get("isVisibleInTranscriptOnly")) {
        let mut parts = vec![];
        match o["message"].get("content") {
            Some(Value::String(c)) => parts.push(json!({ "t": "text", "v": c })),
            Some(Value::Array(c)) => {
                for b in c {
                    if !t(Some(b)) {
                        continue;
                    }
                    match b.get("type").and_then(|x| x.as_str()) {
                        Some("text") => parts.push(json!({ "t": "text", "v": if t(b.get("text")) { b["text"].clone() } else { json!("") } })),
                        Some("image") => {
                            if let Some(i) = img(b) {
                                parts.push(i);
                            }
                        }
                        Some("tool_result") => {
                            let v = match b.get("content") {
                                Some(Value::Array(a)) => Some(Value::String(
                                    a.iter()
                                        .map(|x| {
                                            if x.get("type").and_then(|y| y.as_str()) == Some("text") {
                                                match x.get("text") {
                                                    None | Some(Value::Null) => String::new(),
                                                    Some(v) => io::js_string(v),
                                                }
                                            } else {
                                                let tt = if t(Some(x)) { x.get("type").map(io::js_string).unwrap_or_else(|| "undefined".into()) } else { io::js_string(x) };
                                                format!("[{tt}]")
                                            }
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                )),
                                other => other.cloned(),
                            };
                            let m = Map::new();
                            let mut m = with_opt(with_opt(m, "t", Some(&json!("result"))), "id", b.get("tool_use_id"));
                            m.insert("v".into(), json!(cut(v.as_ref(), 6000)));
                            m.insert("err".into(), json!(t(b.get("is_error"))));
                            // when a command that stays in the background was started
                            if let Some(at) = o.get("timestamp").filter(|_| m["v"].as_str().is_some_and(|v| crate::ui::shell_started(v).is_some())) { m.insert("at".into(), at.clone()); }
                            parts.push(Value::Object(m));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let mode = if t(o.get("permissionMode")) { o["permissionMode"].clone() } else { Value::Null };
        if !parts.is_empty() {
            return Some(json!({ "k": "user", "parts": parts, "mode": mode, "uuid": uuid }));
        }
        return if t(o.get("permissionMode")) { Some(json!({ "k": "meta", "mode": mode })) } else { None };
    }
    if ty == "assistant" && t(o.get("message")) {
        let msg = &o["message"];
        let Some(content) = msg.get("content").and_then(|c| c.as_array()) else { return None };
        let mut parts = vec![];
        for b in content {
            if !t(Some(b)) {
                continue;
            }
            match b.get("type").and_then(|x| x.as_str()) {
                Some("text") if t(b.get("text")) => parts.push(json!({ "t": "text", "v": b["text"] })),
                // what the terminal shows with "· summary" behind it: said to you, but saved as thinking
                Some("thinking") if t(b.get("thinking")) && o.get("thinkingDisplay").and_then(|x| x.as_str()) == Some("updates") => parts.push(json!({ "t": "text", "v": b["thinking"] })),
                Some("tool_use") => {
                    let todo = b.get("name").and_then(|x| x.as_str()) == Some("TodoWrite");
                    let limit = if todo { 20000 } else { 4000 };
                    let mut input = Map::new();
                    let entries: Vec<(String, Value)> = match b.get("input").filter(|x| t(Some(x))) {
                        Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                        Some(Value::String(s)) => {
                            // Object.entries of a string: one entry per UTF-16 unit
                            let u: Vec<u16> = s.encode_utf16().collect();
                            u.iter().enumerate().map(|(i, c)| (i.to_string(), json!(String::from_utf16_lossy(&[*c])))).collect()
                        }
                        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
                        _ => vec![],
                    };
                    for (k, v) in entries {
                        let nv = match &v {
                            Value::String(s) => json!(cut_s(s, 4000)),
                            other => {
                                if io::len16(&other.to_string()) > limit { json!("[…]") } else { other.clone() }
                            }
                        };
                        input.insert(k, nv);
                    }
                    let m = with_opt(Map::new(), "t", Some(&json!("tool")));
                    let m = with_opt(m, "id", b.get("id"));
                    let mut m = with_opt(m, "name", b.get("name"));
                    m.insert("input".into(), Value::Object(input));
                    parts.push(Value::Object(m));
                }
                _ => {}
            }
        }
        let model = match msg.get("model") {
            Some(m) if t(Some(m)) && m.as_str() != Some("<synthetic>") => m.clone(),
            _ => Value::Null,
        };
        let effort = if t(o.get("perTurnEffort")) { o["perTurnEffort"].clone() } else if t(o.get("effort")) { o["effort"].clone() } else { Value::Null };
        let ctx = match msg.get("usage").filter(|x| t(Some(x))) {
            Some(u) => {
                let n = |k: &str| { let x = io::num(u.get(k)); if t(u.get(k)) && x.is_finite() { x } else { 0.0 } };
                io::jnum(n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens"))
            }
            None => json!(0),
        };
        return if !parts.is_empty() || !model.is_null() { Some(json!({ "k": "assistant", "parts": parts, "model": model, "effort": effort, "ctx": ctx })) } else { None };
    }
    None
}

// ---------- reading windows of a transcript ----------

#[derive(Default)]
struct Chain {
    last: Option<String>,
    known: HashSet<String>,
    head_parent: Option<String>,
}
static TX_FILES: Lazy<Mutex<HashMap<String, PathBuf>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static TX_CHAIN: Lazy<Mutex<HashMap<PathBuf, Chain>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new("^[0-9a-zA-Z_-]{8,80}$").unwrap());

fn read_window(file: &Path, from: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(file)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = vec![0u8; len];
    let mut got = 0;
    while got < len {
        let n = f.read(&mut buf[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    buf.truncate(got);
    Ok(buf)
}
fn parse_line(l: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(l).ok().or_else(|| serde_json::from_str::<Value>(&String::from_utf8_lossy(l)).ok())
}
/// Parse the non-empty lines of `bytes`, in order. Big windows (tens of MB of ~1 MB image
/// lines) are parsed on several cores; the result is the same as one after the other.
fn parse_lines(bytes: &[u8]) -> Vec<Value> {
    let lines = memchr::memchr_iter(b'\n', bytes).chain(std::iter::once(bytes.len())).scan(0usize, |from, end| {
        let l = &bytes[*from..end];
        *from = end + 1;
        Some(l)
    });
    if bytes.len() < 512 * 1024 {
        return lines.filter(|l| !l.is_empty()).filter_map(parse_line).collect();
    }
    use rayon::prelude::*;
    let lines: Vec<&[u8]> = lines.filter(|l| !l.is_empty()).collect();
    let parsed: Vec<Option<Value>> = lines.par_iter().with_max_len(1).map(|l| parse_line(l)).collect();
    parsed.into_iter().flatten().collect()
}
fn last_nl(b: &[u8]) -> Option<usize> {
    memchr::memrchr(b'\n', b)
}
fn first_nl(b: &[u8]) -> Option<usize> {
    memchr::memchr(b'\n', b)
}

/// The records of a window that grows to the left over a file: `[start, end)` holds whole lines
/// from `begin` (just past the first '\n' after `start`, or 0 when `start` is 0) up to `end`.
/// Doubling the window only reads and parses the part in front of the previous one: the
/// previous window's `begin` is a line start, so the lines before it plus the lines already
/// parsed are exactly the lines of the bigger window.
struct Grown {
    begin: u64,
    objs: Vec<Value>,
    prompts: usize,
}
/// `start`: the new window's start; `end`: where its line region ends (exclusive), used only for
/// the first read; `prev`: the smaller window, when it began at a line start.
fn grow_left(file: &Path, start: u64, end: u64, prev: Option<Grown>) -> std::io::Result<Grown> {
    let stop = prev.as_ref().map(|p| p.begin).unwrap_or(end);
    let b = read_window(file, start, (stop - start) as usize)?;
    let nl = if start > 0 { first_nl(&b).map(|i| i + 1).unwrap_or(0) } else { 0 };
    let mut objs = if nl <= b.len() { parse_lines(&b[nl..]) } else { vec![] };
    let mut prompts = objs.iter().filter(|x| is_prompt(x)).count();
    if let Some(p) = prev {
        prompts += p.prompts;
        objs.extend(p.objs);
    }
    Ok(Grown { begin: start + nl as u64, objs, prompts })
}
fn in_chain(o: &Value) -> bool {
    t(o.get("uuid")) && !t(o.get("isSidechain"))
}
fn uuid_of(o: &Value) -> String {
    io::js_string(&o["uuid"])
}
fn parent_of(o: &Value) -> Option<String> {
    if t(o.get("parentUuid")) {
        Some(io::js_string(&o["parentUuid"]))
    } else if t(o.get("logicalParentUuid")) {
        Some(io::js_string(&o["logicalParentUuid"]))
    } else {
        None
    }
}
fn slim_all<'a>(objs: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    objs.filter_map(slim).collect()
}

/// Sessions of other agents: their module reads its own history format; `offset` is how
/// many records the chat already has.
#[derive(Clone)]
struct OtherCache {
    sig: String,
    records: Arc<Vec<Value>>,
}
static OTHER: Lazy<Mutex<HashMap<String, OtherCache>>> = Lazy::new(|| Mutex::new(HashMap::new()));

fn other_transcript(row: &Value, offset: &Value) -> Value {
    let id = io::js_string_or_empty(row.get("sessionId"));
    let h = harnesses::get(harnesses::runtime_of(row));
    let file = h.transcript_path(row);
    let Some(st) = file.as_deref().and_then(io::stat_of) else { return json!({ "missing": true, "offset": 0, "records": [] }) };
    let file = file.unwrap();
    let sig = format!("{}:{}", st.size, st.mtime_ms);
    let cached = OTHER.lock().get(&id).cloned();
    let c = match cached {
        Some(c) if c.sig == sig => c,
        _ => {
            let entries = match h.read_entries(&file) {
                Ok(e) => e,
                Err(e) => return json!({ "error": e }),
            };
            let records: Vec<Value> = h.to_viewer_entries(entries).iter().filter_map(slim).collect();
            let c = OtherCache { sig, records: Arc::new(records) };
            OTHER.lock().insert(id.clone(), c.clone());
            c
        }
    };
    let from = { let n = io::num(Some(offset)); if t(Some(offset)) && n.is_finite() && n > 0.0 { n as usize } else { 0 } };
    if from > c.records.len() {
        OTHER.lock().remove(&id);
        return json!({ "reset": true });
    }
    json!({ "offset": c.records.len(), "records": c.records[from..].to_vec(), "fresh": from == 0, "runtime": row.get("runtime").cloned().unwrap_or(Value::Null) })
}

/// An agent's own conversation; `id` is "<session>:<agent>". One line of messages without rewinds, all of them
/// marked as a side chain. `end`: the older part before it, instead of what was added since `offset`.
fn agent_transcript(id: &str, offset: &Value, end: Option<&Value>) -> Option<Value> {
    let (session, agent) = id.split_once(':')?;
    static NAME: Lazy<Regex> = Lazy::new(|| Regex::new("^[0-9a-zA-Z_-]{1,80}$").unwrap());
    let gone = || Some(json!({ "missing": true, "offset": 0, "records": [] }));
    if !ID_RE.is_match(session) || !NAME.is_match(agent) { return gone(); }
    let Some(file) = find_claude_file(session).map(|f| f.with_extension("").join("subagents").join(format!("agent-{agent}.jsonl"))) else { return gone() };
    let Ok(size) = std::fs::metadata(&file).map(|m| m.len()) else { return gone() };
    Some(agent_window(&file, size, offset, end).unwrap_or_else(|e| json!({ "error": e.to_string() })))
}
const AGENT_WINDOW: u64 = 4 * 1024 * 1024;
fn agent_window(file: &Path, size: u64, offset: &Value, end: Option<&Value>) -> std::io::Result<Value> {
    let at = |v: &Value| v.as_f64().filter(|n| *n > 0.0).map_or(0, |n| n as u64);
    let (from, stop) = match end { Some(e) => (0, at(e).min(size)), None => (at(offset), size) };
    if end.is_none() && from > size { return Ok(json!({ "reset": true })); }
    if from >= stop { return Ok(json!({ "offset": stop, "start": 0, "records": [] })); }
    // the newest part first; what was added later is read whole
    let mut span = if from > 0 { (stop - from).min(16 * 1024 * 1024) } else { AGENT_WINDOW.min(stop) };
    loop {
        let start = if from > 0 { from } else { stop - span };
        let b = read_window(file, start, span as usize)?;
        let first = if from > 0 || start == 0 { 0 } else { first_nl(&b).map_or(b.len(), |i| i + 1) };
        match last_nl(&b).filter(|l| *l >= first) {
            Some(l) => {
                let begin = start + first as u64;
                let mut lines = parse_lines(&b[first..l]);
                for o in &mut lines { if let Some(m) = o.as_object_mut() { m.remove("isSidechain"); } }
                // what it was started with is the first message of all
                let task = lines.iter().position(is_prompt).filter(|_| begin == 0);
                let records: Vec<Value> = lines.into_iter().enumerate().filter_map(|(i, o)| agent_line(o, task == Some(i))).collect();
                return Ok(json!({ "offset": start + l as u64 + 1, "records": records, "start": begin, "truncated": from == 0 && begin > 0 }));
            }
            // one line larger than the window
            None if from == 0 && start > 0 && span < TAIL_MAX => span = (span * 2).min(stop),
            None => return Ok(json!({ "offset": from, "start": 0, "records": [] })),
        }
    }
}
fn agent_line(o: Value, task: bool) -> Option<Value> {
    // what Claude or another agent told it while it was working
    let (kind, from, said) = {
        let a = o.get("attachment").filter(|a| a.get("type").and_then(|x| x.as_str()) == Some("queued_command"));
        let or = a.unwrap_or(&o).get("origin");
        let s = |k: &str| or.and_then(|x| x.get(k)).and_then(|x| x.as_str()).map(String::from);
        let text = a.and_then(|a| a.get("prompt")).or_else(|| o.pointer("/message/content")).and_then(|x| match x {
            Value::Array(l) => Some(l.iter().filter_map(|b| b.get("text")?.as_str()).collect::<Vec<_>>().join("\n")),
            x => x.as_str().map(String::from),
        });
        (s("kind"), s("name"), s("body").or(text))
    };
    if matches!(kind.as_deref(), Some("coordinator" | "peer")) {
        return Some(json!({ "k": "told", "from": if kind.as_deref() == Some("peer") { from.unwrap_or("Agent".into()) } else { "Claude".into() }, "v": said? }));
    }
    if task {
        if let Some(v) = said { return Some(json!({ "k": "told", "from": "", "v": v })); }
    }
    slim(&o)
}

fn find_claude_file(id: &str) -> Option<PathBuf> {
    if let Some(f) = TX_FILES.lock().get(id) {
        if f.exists() {
            return Some(f.clone());
        }
    }
    let root = claude::projects_dir();
    let rd = std::fs::read_dir(&root).ok()?;
    for d in rd.flatten() {
        let f = d.path().join(format!("{id}.jsonl"));
        if f.exists() {
            TX_FILES.lock().insert(id.to_string(), f.clone());
            return Some(f);
        }
    }
    None
}

const TAIL: u64 = 8 * 1024 * 1024;
const TAIL_MAX: u64 = 48 * 1024 * 1024;
const WANT_PROMPTS: usize = 4;

/// cl-transcript: the chat's records from byte `offset` on (or the tail when 0).
pub fn cl_transcript(session_id: &Value, offset: &Value) -> Value {
    let id = io::js_string_or_empty(Some(session_id));
    if let Some(r) = agent_transcript(&id, offset, None) { return r; }
    if !ID_RE.is_match(&id) {
        return json!({ "missing": true });
    }
    if let Some(row) = crate::m_sessions::cached_session(&id) {
        if io::tstr(&row, "runtime").map(|r| r != harnesses::DEFAULT_HARNESS).unwrap_or(false) {
            return other_transcript(&row, offset);
        }
    }
    match transcript_inner(&id, offset) {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

/// Opening a long chat reads only its end. 8 MB is plenty for text, but image reads (a
/// screenshot is ~1 MB per line) can fill it with one turn's tool results, leaving none of your
/// messages; so the window grows until it holds `want` prompts, up to `max`.
/// Returns (start: the first whole line, or 0 when the window reached the file's start;
/// next: the offset to go on from; the parsed lines), or None when the tail has no line break.
fn tail_window(file: &Path, size: u64, tail: u64, max: u64, want: usize) -> std::io::Result<Option<(u64, u64, Vec<Value>)>> {
    let mut span = tail;
    // the first window: the end of the file
    let s = size - span;
    let b = read_window(file, s, span as usize)?;
    let Some(l) = last_nl(&b) else { return Ok(None) };
    // begin at a whole line, and report that as the start: "Show earlier" reads up to it
    let nl = if s > 0 { first_nl(&b).map(|i| i + 1).unwrap_or(0) } else { 0 };
    let o = if nl <= l { parse_lines(&b[nl..l]) } else { vec![] };
    let prompts = o.iter().filter(|x| is_prompt(x)).count();
    let mut w = Grown { begin: s + nl as u64, objs: o, prompts };
    let mut s = s;
    // every window ends at the same last line break, so a bigger one only adds lines in front
    while !(s == 0 || span >= max || w.prompts >= want) {
        span = (span * 2).min(max).min(size);
        s = size - span;
        w = grow_left(file, s, 0, Some(w))?;
    }
    let next = size - tail + l as u64 + 1;
    Ok(Some((if s > 0 { w.begin } else { 0 }, next, w.objs)))
}

/// Older history: the window before `stop`, growing (from `span`, up to `max`) until it holds
/// one of your prompts. Returns (where it begins: a line start, the parsed lines).
fn before_window(file: &Path, stop: u64, mut span: u64, max: u64) -> std::io::Result<(u64, Vec<Value>)> {
    let mut prev: Option<Grown> = None;
    loop {
        let start = stop.saturating_sub(span);
        let w = grow_left(file, start, stop, prev.take())?;
        if start == 0 || w.prompts > 0 || span >= max {
            return Ok((w.begin, w.objs));
        }
        // a window with no line break in it did not begin at a line: read the next one whole
        prev = if w.begin > start { Some(w) } else { None };
        span = (span * 2).min(max);
    }
}

fn transcript_inner(id: &str, offset: &Value) -> Result<Value, String> {
    let Some(file) = find_claude_file(id) else { return Ok(json!({ "missing": true, "offset": 0, "records": [] })) };
    let size = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
    let off = io::num(Some(offset));
    let mut start: u64 = if t(Some(offset)) && off.is_finite() && off > 0.0 { off as u64 } else { 0 };
    let mut truncated = false;
    if start > size {
        start = 0;
    }
    let (next, objs): (u64, Vec<Value>);
    if start == 0 && size > TAIL {
        truncated = true;
        let w = match tail_window(&file, size, TAIL, TAIL_MAX, WANT_PROMPTS).map_err(|e| e.to_string())? {
            Some(w) => w,
            None => return Ok(json!({ "offset": size - TAIL, "records": [] })),
        };
        start = w.0;
        if start == 0 {
            truncated = false;
        }
        next = w.1;
        objs = w.2;
    } else {
        if start >= size {
            return Ok(json!({ "offset": size, "records": [] }));
        }
        let b = read_window(&file, start, ((size - start) as usize).min(16 * 1024 * 1024)).map_err(|e| e.to_string())?;
        let Some(l) = last_nl(&b) else { return Ok(json!({ "offset": start, "records": [] })) };
        objs = parse_lines(&b[..l]);
        next = start + l as u64 + 1;
    }
    // Rewinds: the transcript keeps the abandoned branch, and the next prompt points back to
    // an earlier message. Follow the parent links so only the live branch is shown.
    let mut chains = TX_CHAIN.lock();
    let fresh = start == 0 || truncated || !chains.contains_key(&file);
    if fresh {
        let mut chain = Chain::default();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        for (i, o) in objs.iter().enumerate() {
            if in_chain(o) {
                by_id.insert(uuid_of(o), i);
            }
        }
        let last_idx = objs.iter().rposition(in_chain);
        let mut live: HashSet<String> = HashSet::new();
        let mut earliest = last_idx.unwrap_or(0);
        if let Some(mut i) = last_idx {
            let mut guard = 0;
            loop {
                if guard >= 1_000_000 {
                    break;
                }
                guard += 1;
                let o = &objs[i];
                live.insert(uuid_of(o));
                earliest = i;
                match parent_of(o).and_then(|p| by_id.get(&p).copied()) {
                    Some(j) => i = j,
                    None => break,
                }
            }
        }
        // the first message was cancelled before any answer and another one took its place
        if start == 0 && earliest > 0 && parent_of(&objs[earliest]).is_none() && !objs[..earliest].iter().any(|o| in_chain(o) && ty(o) == "assistant") { earliest = 0; }
        let kept: Vec<&Value> = match last_idx {
            None => objs.iter().collect(),
            Some(_) => objs.iter().enumerate().filter(|(i, o)| !in_chain(o) || *i < earliest || live.contains(&uuid_of(o))).map(|(_, o)| o).collect(),
        };
        for o in &kept {
            if in_chain(o) {
                let u = uuid_of(o);
                chain.known.insert(u.clone());
                chain.last = Some(u);
            }
        }
        chain.head_parent = kept.iter().find(|o| in_chain(o)).and_then(|o| parent_of(o));
        chains.insert(file.clone(), chain);
        drop(chains);
        let records = slim_all(kept.into_iter());
        return Ok(json!({ "offset": next, "records": records, "truncated": truncated, "start": if truncated { start } else { 0 }, "fresh": true }));
    }
    let chain = chains.get_mut(&file).unwrap();
    let mut records = vec![];
    for o in &objs {
        if in_chain(o) {
            // a prompt that does not continue the last message is a rewind: start over on the
            // new branch (a null parent is a rewind to the very first message)
            if is_prompt(o) && chain.last.is_some() {
                let p = if t(o.get("parentUuid")) { Some(io::js_string(&o["parentUuid"])) } else { None };
                if p != chain.last && (p.is_none() || chain.known.contains(p.as_ref().unwrap())) {
                    chains.remove(&file);
                    return Ok(json!({ "reset": true }));
                }
            }
            let u = uuid_of(o);
            chain.known.insert(u.clone());
            chain.last = Some(u);
        }
        if let Some(r) = slim(o) {
            records.push(r);
        }
    }
    Ok(json!({ "offset": next, "records": records, "truncated": truncated }))
}

/// cl-transcript-before: older history, the window before `end`, following the live branch back.
pub fn cl_transcript_before(session_id: &Value, end: &Value) -> Value {
    let id = io::js_string_or_empty(Some(session_id));
    if let Some(r) = agent_transcript(&id, &Value::Null, Some(end)) { return r; }
    let file = TX_FILES.lock().get(&id).cloned();
    let Some(file) = file.filter(|f| ID_RE.is_match(&id) && f.exists()) else { return json!({ "error": "not found" }) };
    let r = (|| -> Result<Value, String> {
        let size = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
        let e = io::num(Some(end));
        let stop = (if t(Some(end)) && e.is_finite() && e > 0.0 { e as u64 } else { 0 }).min(size);
        if stop == 0 {
            return Ok(json!({ "records": [], "start": 0 }));
        }
        let (cut, objs) = before_window(&file, stop, 8 * 1024 * 1024, TAIL_MAX).map_err(|e| e.to_string())?;
        let mut chains = TX_CHAIN.lock();
        let chain = chains.entry(file.clone()).or_default();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        for (i, o) in objs.iter().enumerate() {
            if in_chain(o) {
                by_id.insert(uuid_of(o), i);
            }
        }
        let mut live: HashSet<String> = HashSet::new();
        let mut pid = chain.head_parent.clone();
        let mut earliest = objs.len();
        let mut guard = 0;
        while let Some(p) = pid.clone() {
            if guard >= 1_000_000 {
                break;
            }
            guard += 1;
            let Some(&i) = by_id.get(&p) else { break };
            let o = &objs[i];
            live.insert(uuid_of(o));
            earliest = i;
            pid = parent_of(o);
        }
        let kept: Vec<&Value> = if !live.is_empty() {
            objs.iter().enumerate().filter(|(i, o)| if in_chain(o) { live.contains(&uuid_of(o)) } else { *i >= earliest }).map(|(_, o)| o).collect()
        } else {
            objs.iter().filter(|o| !t(o.get("isSidechain"))).collect()
        };
        chain.head_parent = pid;
        drop(chains);
        Ok(json!({ "records": slim_all(kept.into_iter()), "start": cut }))
    })();
    r.unwrap_or_else(|e| json!({ "error": e }))
}

// ---------- Files panel: what Claude changed in a session ----------

#[derive(Clone, PartialEq, Debug)]
enum Backup {
    Unknown,
    New,
    Name(String),
}
impl Backup {
    fn key(&self) -> String {
        match self {
            Backup::Unknown => "undefined".into(),
            Backup::New => "null".into(),
            Backup::Name(s) => s.clone(),
        }
    }
}
struct FileState {
    backup: Backup,
    version: Option<f64>,
}
struct Change {
    tp: PathBuf,
    cwd: String,
    offset: u64,
    carry: Vec<u8>,
    order: Vec<String>,
    map: HashMap<String, FileState>,
    first_use: HashMap<String, String>,
    /// when Claude last edited each file
    touched: HashMap<String, f64>,
    created: HashSet<String>,
    edits: i64,
    last: Value,
    file_res: HashMap<String, (String, Option<Value>)>,
}
type ChangeRef = Arc<Mutex<Change>>;
static CHANGES: Lazy<Mutex<HashMap<String, ChangeRef>>> = Lazy::new(|| Mutex::new(HashMap::new()));

struct Info {
    tp: Option<PathBuf>,
    cwd: String,
    hist: PathBuf,
}
fn session_info(id: &str) -> Option<Info> {
    let row = crate::m_sessions::cached_session(id)?;
    let rt = io::tstr(&row, "runtime");
    let tp = if rt.is_none() || rt == Some("claude") { harnesses::get("claude").transcript_path(&row).map(PathBuf::from) } else { None };
    Some(Info { tp, cwd: io::tstr(&row, "projectPath").unwrap_or("").to_string(), hist: claude::claude_home().join("file-history").join(id) })
}

fn line_delta(a: &str, b: &str) -> (i64, i64) {
    fn count(t: &str) -> HashMap<&str, i64> {
        let mut m: HashMap<&str, i64> = HashMap::new();
        for l in t.split('\n') {
            *m.entry(l).or_default() += 1;
        }
        m
    }
    let (ca, cb) = (count(a), count(b));
    let (mut added, mut removed) = (0, 0);
    for (l, n) in &cb {
        let d = n - ca.get(l).copied().unwrap_or(0);
        if d > 0 {
            added += d;
        }
    }
    for (l, n) in &ca {
        let d = n - cb.get(l).copied().unwrap_or(0);
        if d > 0 {
            removed += d;
        }
    }
    (added, removed)
}
fn read_small(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > 3 * 1024 * 1024 {
        return None;
    }
    std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}
fn abs_path(cwd: &str, p: &str) -> String {
    static ROOT_REL: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\\/]([^\\/]|$)").unwrap());
    if io::is_absolute(p) && !ROOT_REL.is_match(p) {
        io::normalize(p)
    } else {
        let base = if cwd.is_empty() { std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default() } else { cwd.to_string() };
        io::resolve(&base, p)
    }
}
static EDIT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#""name":"(Edit|Write|MultiEdit|NotebookEdit)""#).unwrap());

fn change_line(c: &mut Change, line: &str) {
    let cwd = c.cwd.clone();
    if line.contains("\"file-history-snapshot\"") {
        let Some(o) = io::parse(line) else { return };
        let Some(tb) = o.get("snapshot").filter(|x| t(Some(x))).and_then(|s| s.get("trackedFileBackups")).filter(|x| t(Some(x))).and_then(|x| x.as_object()) else { return };
        for (p, b) in tb {
            let k = abs_path(&cwd, p);
            let bt = t(Some(b));
            let ver = if bt { b.get("version").filter(|v| t(Some(v))).and_then(|v| v.as_f64()) } else { None };
            let name_of = |b: &Value| match b.get("backupFileName") {
                None => Backup::Unknown,
                Some(Value::Null) => Backup::New,
                Some(v) => Backup::Name(io::js_string(v)),
            };
            let unknown = c.map.get(&k).map(|m| m.backup == Backup::Unknown).unwrap_or(true);
            if unknown {
                let backup = if bt {
                    match b.get("backupFileName") {
                        None => Backup::New,
                        Some(Value::Null) => Backup::New,
                        Some(v) => Backup::Name(io::js_string(v)),
                    }
                } else {
                    Backup::New
                };
                if !c.map.contains_key(&k) {
                    c.order.push(k.clone());
                }
                c.map.insert(k, FileState { backup, version: ver });
            } else {
                let cur = c.map.get(&k).unwrap();
                if let (true, Some(v), Some(cv)) = (bt, ver, cur.version) {
                    if v < cv {
                        c.map.insert(k, FileState { backup: name_of(b), version: Some(v) });
                    }
                }
            }
        }
    } else if line.contains("\"tool_use\"") && EDIT_RE.is_match(line) {
        let Some(o) = io::parse(line) else { return };
        let Some(ct) = o.get("message").filter(|x| t(Some(x))).and_then(|m| m.get("content")).and_then(|x| x.as_array()) else { return };
        static NAMES: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(Edit|Write|MultiEdit|NotebookEdit)$").unwrap());
        for b in ct {
            if b.get("type").and_then(|x| x.as_str()) != Some("tool_use") || !b.get("name").and_then(|x| x.as_str()).map(|n| NAMES.is_match(n)).unwrap_or(false) {
                continue;
            }
            c.edits += 1;
            let empty = json!({});
            let ip = b.get("input").filter(|x| t(Some(x))).unwrap_or(&empty);
            let f0 = if t(ip.get("file_path")) { Some(io::js_string(&ip["file_path"])) } else if t(ip.get("notebook_path")) { Some(io::js_string(&ip["notebook_path"])) } else { None };
            let ns = if let Some(s) = ip.get("new_string").and_then(|x| x.as_str()) {
                s.to_string()
            } else if let Some(s) = ip.get("edits").and_then(|x| x.as_array()).filter(|a| !a.is_empty()).and_then(|a| a.last().unwrap().get("new_string")).and_then(|x| x.as_str()) {
                s.to_string()
            } else {
                ip.get("content").and_then(|x| x.as_str()).unwrap_or("").to_string()
            };
            if let Some(f0) = f0 {
                let k = abs_path(&cwd, &f0);
                if let Some(at) = o.get("timestamp").and_then(|x| x.as_str()).and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok()) { c.touched.insert(k.clone(), at.timestamp_millis() as f64); }
                let snip = ns.split('\n').find(|x| io::len16(io::trim(x)) > 2).unwrap_or("");
                c.last = json!({ "path": k, "n": c.edits, "snip": io::slice16(snip, 200) });
                if !c.map.contains_key(&k) {
                    c.order.push(k.clone());
                    c.map.insert(k.clone(), FileState { backup: Backup::Unknown, version: None });
                    c.first_use.insert(b.get("id").map(io::js_string).unwrap_or_else(|| "undefined".into()), k);
                }
            }
        }
    } else if !c.first_use.is_empty() && line.contains("\"tool_result\"") && line.contains("File created successfully") {
        let Some(o) = io::parse(line) else { return };
        let Some(ct) = o.get("message").filter(|x| t(Some(x))).and_then(|m| m.get("content")).and_then(|x| x.as_array()) else { return };
        for b in ct {
            if b.get("type").and_then(|x| x.as_str()) != Some("tool_result") {
                continue;
            }
            let tid = b.get("tool_use_id").map(io::js_string).unwrap_or_else(|| "undefined".into());
            let Some(k) = c.first_use.get(&tid).cloned() else { continue };
            let txt = match b.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(v) if t(Some(v)) => v.to_string(),
                _ => "\"\"".into(),
            };
            if txt.contains("File created successfully") {
                c.created.insert(k);
            }
        }
    }
}

/// Every line `change_line` acts on contains one of these (it tests the raw line text for them),
/// so the others are skipped without being decoded, and a ~1 MB screenshot line costs one SIMD
/// pass per marker instead of a UTF-8 copy and several substring scans.
static MARKERS: Lazy<[memchr::memmem::Finder<'static>; 3]> = Lazy::new(|| {
    [
        memchr::memmem::Finder::new(b"\"file-history-snapshot\""),
        memchr::memmem::Finder::new(b"\"tool_use\""),
        memchr::memmem::Finder::new(b"File created successfully"),
    ]
});

/// The start of each line in `text` (no trailing '\n') that contains a marker, in order.
fn marked_line_starts(text: &[u8]) -> Vec<usize> {
    let mut starts = vec![];
    for f in MARKERS.iter() {
        let mut from = 0;
        while let Some(i) = f.find(&text[from..]) {
            let hit = from + i;
            let start = memchr::memrchr(b'\n', &text[..hit]).map(|p| p + 1).unwrap_or(0);
            starts.push(start);
            // one hit per line is enough: go on after this line
            match memchr::memchr(b'\n', &text[hit..]) {
                Some(e) => from = hit + e + 1,
                None => break,
            }
        }
    }
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// Feed the complete lines in `text` to change_line, as `text.split('\n')` would (UTF-8 decoded
/// per line: a line break is never part of a multi-byte sequence, so the lines are the same).
fn change_lines(c: &mut Change, text: &[u8]) {
    for start in marked_line_starts(text) {
        let end = memchr::memchr(b'\n', &text[start..]).map(|e| start + e).unwrap_or(text.len());
        if end > start {
            change_line(c, &String::from_utf8_lossy(&text[start..end]));
        }
    }
}

fn change_scan(id: &str, info: &Info, tp: &Path) -> Option<ChangeRef> {
    let size = std::fs::metadata(tp).ok()?.len();
    let cref = {
        let mut all = CHANGES.lock();
        let reset = match all.get(id) {
            None => true,
            Some(c) => {
                let c = c.lock();
                c.tp != tp || size < c.offset
            }
        };
        if reset {
            all.insert(
                id.to_string(),
                Arc::new(Mutex::new(Change {
                    tp: tp.to_path_buf(),
                    cwd: info.cwd.clone(),
                    offset: 0,
                    carry: vec![],
                    order: vec![],
                    map: HashMap::new(),
                    first_use: HashMap::new(),
                    touched: HashMap::new(),
                    created: HashSet::new(),
                    edits: 0,
                    last: Value::Null,
                    file_res: HashMap::new(),
                })),
            );
        }
        all.get(id).unwrap().clone()
    };
    // holding this session's lock is what makes a second caller wait for a scan in progress
    let mut c = cref.lock();
    if size > c.offset {
        if let Ok(mut f) = File::open(tp) {
            const SLICE: usize = 4 * 1024 * 1024;
            let _ = f.seek(SeekFrom::Start(c.offset));
            // the carried partial line, then each slice appended after it
            let mut all = std::mem::take(&mut c.carry);
            while c.offset < size {
                let len = ((size - c.offset) as usize).min(SLICE);
                let at = all.len();
                all.resize(at + len, 0);
                let got = match f.read(&mut all[at..]) {
                    Ok(n) if n > 0 => n,
                    _ => {
                        all.truncate(at);
                        break;
                    }
                };
                all.truncate(at + got);
                c.offset += got as u64;
                let Some(nl) = memchr::memrchr(b'\n', &all) else { continue };
                change_lines(&mut c, &all[..nl]);
                all.drain(..nl + 1);
            }
            c.carry = all;
        }
    }
    // Snapshot records are written a turn late; Claude Code names each backup after a hash
    // of the file's path, so look the backup up directly for files the records don't cover yet.
    let mut names: Option<Vec<String>> = None;
    let keys: Vec<String> = c.order.clone();
    for k in keys {
        if c.map.get(&k).map(|m| m.backup != Backup::Unknown).unwrap_or(true) {
            continue;
        }
        let names = names.get_or_insert_with(|| match std::fs::read_dir(&info.hist) {
            Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
            Err(_) => vec![],
        });
        use sha2::{Digest, Sha256};
        let h = format!("{}@v", &hex::encode(Sha256::digest(k.as_bytes()))[..16]);
        let mut vs: Vec<f64> = names.iter().filter(|n| n.starts_with(&h)).map(|n| io::num(Some(&json!(&n[h.len()..])))).filter(|v| *v > 0.0).collect();
        vs.sort_by(|a, b| a.total_cmp(b));
        if let Some(v) = vs.first() {
            c.map.get_mut(&k).unwrap().backup = Backup::Name(format!("{h}{}", io::js_num_string(*v)));
        } else if c.created.contains(&k) {
            c.map.get_mut(&k).unwrap().backup = Backup::New;
        }
    }
    drop(c);
    Some(cref)
}

fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

pub fn session_changes(id: &str) -> Value {
    let Some(info) = session_info(id) else { return json!({ "files": [] }) };
    let Some(tp) = info.tp.clone() else { return json!({ "files": [], "cwd": info.cwd }) };
    let Some(cref) = change_scan(id, &info, &tp) else { return json!({ "files": [], "cwd": info.cwd }) };
    let mut c = cref.lock();
    let mut files = vec![];
    let keys = c.order.clone();
    for p in keys {
        let backup = c.map[&p].backup.clone();
        let fst = std::fs::metadata(&p).ok();
        let fkey = format!("{}|{}", fst.as_ref().map(|m| format!("{}:{}", m.len(), io::time_ms(m.modified()))).unwrap_or_else(|| "x".into()), backup.key());
        let cached = c.file_res.get(&p).filter(|r| r.0 == fkey).map(|r| r.1.clone());
        let item = match cached {
            Some(i) => i,
            None => {
                let exists = fst.is_some();
                let mut item = None;
                if !(backup == Backup::New && !exists) {
                    let now = if exists { read_small(Path::new(&p)) } else { Some(String::new()) };
                    let orig = match &backup {
                        Backup::Name(b) => read_small(&info.hist.join(b)),
                        Backup::New => Some(String::new()),
                        Backup::Unknown => None,
                    };
                    let kind = if backup == Backup::New { "new" } else if !exists { "deleted" } else { "edited" };
                    let d = match (&orig, &now) {
                        (Some(o), Some(n)) => Some(line_delta(o, n)),
                        _ => None,
                    };
                    if !(kind == "edited" && d == Some((0, 0))) {
                        let mut rel = p.clone();
                        if !info.cwd.is_empty() {
                            let r = io::relative(&info.cwd, &p);
                            if !r.is_empty() && !r.starts_with("..") && !io::is_absolute(&r) {
                                rel = r;
                            }
                        }
                        item = Some(json!({ "path": p, "rel": rel, "kind": kind, "canUndo": orig.is_some(),
                            "added": d.map(|x| json!(x.0)).unwrap_or(Value::Null), "removed": d.map(|x| json!(x.1)).unwrap_or(Value::Null) }));
                    }
                }
                c.file_res.insert(p.clone(), (fkey, item.clone()));
                item
            }
        };
        if let Some(mut i) = item {
            // when it last changed; a deleted file only has the time of the last edit
            let at = fst.as_ref().map(|m| io::time_ms(m.modified())).or_else(|| c.touched.get(&p).copied()).unwrap_or(0.0);
            i["at"] = json!(at as i64);
            files.push(i);
        }
    }
    // the latest change first
    files.sort_by(|a, b| b["at"].as_i64().cmp(&a["at"].as_i64()).then_with(|| locale_cmp(a["rel"].as_str().unwrap_or(""), b["rel"].as_str().unwrap_or(""))));
    json!({ "files": files, "cwd": info.cwd, "last": c.last })
}

fn change_entry(id: &str, file: &str) -> Option<(Backup, Info)> {
    let _ = session_changes(id);
    let p = io::normalize(file);
    let hit = CHANGES.lock().get(id).cloned()?;
    let b = hit.lock().map.get(&p).map(|m| m.backup.clone())?;
    Some((b, session_info(id)?))
}

fn change_original(id: &str, file: &str) -> Value {
    let Some((b, info)) = change_entry(id, file) else { return json!({ "error": "not changed in this session" }) };
    match b {
        Backup::New => json!({ "text": "", "isNew": true }),
        Backup::Unknown => json!({ "error": "no backup" }),
        Backup::Name(n) => match read_small(&info.hist.join(n)) {
            Some(t) => json!({ "text": t }),
            None => json!({ "error": "backup missing" }),
        },
    }
}

fn change_undo(id: &str, file: &str) -> Value {
    let p = io::normalize(file);
    let Some((b, info)) = change_entry(id, file) else { return json!({ "error": "not changed in this session" }) };
    match b {
        Backup::New => {
            if Path::new(&p).exists() {
                if let Err(e) = trash::delete(&p) {
                    return json!({ "error": e.to_string() });
                }
            }
            json!({ "ok": true, "trashed": true })
        }
        Backup::Unknown => json!({ "error": "no backup to restore from" }),
        Backup::Name(n) => {
            let Some(text) = read_small(&info.hist.join(n)) else { return json!({ "error": "backup missing" }) };
            if let Some(d) = Path::new(&p).parent() {
                let _ = std::fs::create_dir_all(d);
            }
            match std::fs::write(&p, text) {
                Ok(()) => json!({ "ok": true }),
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
    }
}

/// Open a file (or folder) in Cursor or VS Code if installed, else the default app.
fn open_in_editor(file: &str) -> Value {
    for (cmd, name) in [("cursor", "Cursor"), ("code", "VS Code")] {
        let (ok_, out, _) = crate::util::run(if cfg!(windows) { "where" } else { "which" }, &[cmd], None);
        let bin = if ok_ { out.split(['\r', '\n']).next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) } else { None };
        if let Some(bin) = bin {
            let shell = bin.to_ascii_lowercase().ends_with(".cmd") || bin.to_ascii_lowercase().ends_with(".bat");
            let mut c = if shell && cfg!(windows) {
                let mut c = std::process::Command::new("cmd");
                c.arg("/D").arg("/C").arg(&bin).arg("-g").arg(file);
                c
            } else {
                let mut c = std::process::Command::new(&bin);
                c.arg("-g").arg(file);
                c
            };
            c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000 | 0x0000_0008); // no window, detached
            }
            if c.spawn().is_ok() {
                return json!({ "ok": true, "app": name });
            }
        }
    }
    match open::that_detached(file) {
        Ok(()) => json!({ "ok": true, "app": "default app" }),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "cl-transcript" => ok(cl_transcript(a.val(0), a.val(1))),
        "cl-transcript-before" => ok(cl_transcript_before(a.val(0), a.val(1))),
        "rl-share-session" => ok(share::write(&a.str(0), &a.str(1))),
        "rl-session-changes" => ok(session_changes(&a.str(0))),
        "rl-change-original" => ok(change_original(&a.str(0), &a.str(1))),
        "rl-change-undo" => ok(change_undo(&a.str(0), &a.str(1))),
        "rl-open-in-editor" => ok(open_in_editor(&a.str(0))),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn test_reset_file_cache() {
    TX_FILES.lock().clear();
    TX_CHAIN.lock().clear();
}
#[cfg(test)]
pub(crate) fn test_reset_changes() {
    CHANGES.lock().clear();
}

/// The window and change-scan code is tested against the algorithms it replaced (kept here
/// verbatim as references), on many small files with the window sizes scaled down, so every
/// branch (no line break, one line, a line longer than a window, growing to the start) is hit.
#[cfg(test)]
mod window_tests {
    use super::*;

    fn ref_parse_lines(bytes: &[u8]) -> Vec<Value> {
        bytes
            .split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .filter_map(|l| serde_json::from_slice::<Value>(l).ok().or_else(|| serde_json::from_str::<Value>(&String::from_utf8_lossy(l)).ok()))
            .collect()
    }
    fn ref_last_nl(b: &[u8]) -> Option<usize> {
        b.iter().rposition(|&x| x == b'\n')
    }
    fn ref_first_nl(b: &[u8]) -> Option<usize> {
        b.iter().position(|&x| x == b'\n')
    }
    /// The old cl-transcript tail loop: (start, next, objs), None for "no line break".
    fn ref_tail(file: &Path, size: u64, tail: u64, max: u64, want: usize) -> Option<(u64, u64, Vec<Value>)> {
        let mut span = tail;
        loop {
            let s = size - span;
            let mut start = s;
            let b = read_window(file, s, span as usize).unwrap();
            let l = ref_last_nl(&b)?;
            let nl = if s > 0 { ref_first_nl(&b).map(|i| i + 1).unwrap_or(0) } else { 0 };
            let o = if nl <= l { ref_parse_lines(&b[nl..l]) } else { vec![] };
            if s > 0 {
                start += nl as u64;
            } else {
                start = 0;
            }
            let prompts = o.iter().filter(|x| is_prompt(x)).count();
            if s == 0 || span >= max || prompts >= want {
                return Some((start, s + l as u64 + 1, o));
            }
            span = (span * 2).min(max).min(size);
        }
    }
    /// The old cl-transcript-before loop: (cut, objs).
    fn ref_before(file: &Path, stop: u64, mut span: u64, max: u64) -> (u64, Vec<Value>) {
        loop {
            let start = stop.saturating_sub(span);
            let b = read_window(file, start, (stop - start) as usize).unwrap();
            let mut nl = 0;
            let mut cut = start;
            if start > 0 {
                nl = ref_first_nl(&b).map(|i| i + 1).unwrap_or(0);
                cut = start + nl as u64;
            }
            let objs = ref_parse_lines(&b[nl..]);
            if start == 0 || objs.iter().any(is_prompt) || span >= max {
                return (cut, objs);
            }
            span = (span * 2).min(max);
        }
    }

    struct Rng(u64);
    impl Rng {
        fn n(&mut self, m: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % m
        }
    }

    /// A random transcript: prompts, tool results of random length (some longer than a window),
    /// a non-JSON line, a blank line, multi-byte text, a missing final line break.
    fn random_file(r: &mut Rng, dir: &Path, i: usize) -> (PathBuf, Vec<u8>) {
        let mut out: Vec<u8> = vec![];
        let lines = 1 + r.n(40);
        for k in 0..lines {
            let line = match r.n(7) {
                0 | 1 => json!({ "type": "user", "uuid": format!("u{k}"), "message": { "content": format!("prompt é {k}") } }).to_string(),
                2 => json!({ "type": "user", "uuid": format!("r{k}"), "message": { "content": [{ "type": "tool_result", "content": "x".repeat(r.n(300) as usize) }] } }).to_string(),
                3 => json!({ "type": "assistant", "uuid": format!("a{k}"), "message": { "content": [{ "type": "text", "text": "ü".repeat(r.n(50) as usize) }] } }).to_string(),
                4 => "not json at all".to_string(),
                5 => String::new(),
                _ => json!({ "type": "system", "subtype": "turn_duration", "durationMs": k }).to_string(),
            };
            out.extend_from_slice(line.as_bytes());
            if k + 1 < lines || r.n(4) != 0 {
                out.push(b'\n');
            }
        }
        let p = dir.join(format!("w{i}.jsonl"));
        std::fs::write(&p, &out).unwrap();
        (p, out)
    }

    #[test]
    fn an_agents_own_conversation() {
        let f = std::env::temp_dir().join(format!("rl-agent-{}.jsonl", std::process::id()));
        let line = |s: &str| format!("{s}\n");
        let head = line(r#"{"type":"user","isSidechain":true,"parentUuid":null,"uuid":"a","message":{"role":"user","content":[{"type":"text","text":"Look around"}]}}"#)
            + &line(r#"{"type":"assistant","isSidechain":true,"parentUuid":"a","uuid":"b","message":{"role":"assistant","content":[{"type":"text","text":"Looking"}]}}"#);
        let more = line(r#"{"type":"user","isSidechain":true,"isMeta":true,"origin":{"kind":"coordinator"},"uuid":"c","parentUuid":"b","message":{"role":"user","content":"Faster"}}"#)
            + &line(r#"{"type":"attachment","isSidechain":true,"uuid":"d","parentUuid":"c","attachment":{"type":"queued_command","prompt":"hello","origin":{"kind":"human"}}}"#)
            + &line(r#"{"type":"user","isSidechain":true,"uuid":"e","message":{"role":"user","content":"and this"}}"#);
        std::fs::write(&f, format!("{head}{{\"type\":\"assis")).unwrap();
        let size = |f: &Path| std::fs::metadata(f).unwrap().len();
        let r = agent_window(&f, size(&f), &json!(0), None).unwrap();
        assert_eq!((r["records"][0]["k"].as_str(), r["records"][0]["v"].as_str(), r["records"][1]["parts"][0]["v"].as_str()), (Some("told"), Some("Look around"), Some("Looking")));
        // the half line waits
        assert_eq!(r["offset"], head.len());
        std::fs::write(&f, format!("{head}{more}")).unwrap();
        let r = agent_window(&f, size(&f), &r["offset"], None).unwrap();
        assert_eq!((r["records"][0]["from"].as_str(), r["records"][1]["parts"][0]["v"].as_str(), r["offset"].as_u64()), (Some("Claude"), Some("hello"), Some((head.len() + more.len()) as u64)));
        assert_eq!(r["records"][2]["parts"][0]["v"], "and this");
        // a long one: the end first, then the rest, without a gap or a double
        let one = |i: usize| line(&json!({ "type": "assistant", "uuid": format!("x{i}"), "message": { "content": [{ "type": "text", "text": format!("{i} {}", "z".repeat(900)) }] } }).to_string());
        std::fs::write(&f, (0..6000).map(one).collect::<String>()).unwrap();
        let mut r = agent_window(&f, size(&f), &json!(0), None).unwrap();
        assert_eq!(r["truncated"], true);
        let mut all = r["records"].as_array().unwrap().clone();
        while r["start"].as_u64() != Some(0) { r = agent_window(&f, size(&f), &Value::Null, Some(&r["start"])).unwrap(); let mut v = r["records"].as_array().unwrap().clone(); v.extend(all); all = v; }
        assert_eq!(all.len(), 6000);
        assert!(all.iter().enumerate().all(|(i, x)| x["parts"][0]["v"].as_str().unwrap().starts_with(&format!("{i} "))));
        assert_eq!(agent_window(&f, size(&f), &json!(size(&f) + 5), None).unwrap()["reset"], true);
        let _ = std::fs::remove_file(&f);
        assert_eq!(agent_transcript("00000000-0000:../x", &Value::Null, None).unwrap()["missing"], true);
    }
    #[test]
    fn local_commands_reach_the_chat() {
        let line = |c: &str| slim(&json!({ "type": "system", "subtype": "local_command", "content": c, "uuid": "u" }));
        let v = line("<local-command-stdout>Context usage</local-command-stdout>").unwrap();
        assert_eq!(v["k"], "user");
        assert_eq!(v["parts"][0]["v"], "<local-command-stdout>Context usage</local-command-stdout>");
        assert!(line("<command-name>/config</command-name>").is_some());
        let long = line(&format!("<local-command-stdout>{}</local-command-stdout>", "x".repeat(50_000))).unwrap();
        assert!(long["parts"][0]["v"].as_str().unwrap().ends_with("</local-command-stdout>"));
        assert!(line("something else").is_none());
    }

    #[test]
    fn windows_match_the_old_loops() {
        let dir = std::env::temp_dir().join(format!("relay-window-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Rng(0x9E3779B97F4A7C15);
        for i in 0..400 {
            let (p, bytes) = random_file(&mut r, &dir, i);
            let size = bytes.len() as u64;
            for (tail, max, want) in [(64u64, 384u64, 4usize), (100, 250, 2), (16, 64, 1), (300, 1200, 3)] {
                if size > tail {
                    let got = tail_window(&p, size, tail, max, want).unwrap();
                    let exp = ref_tail(&p, size, tail, max, want);
                    assert_eq!(got, exp, "tail file {i} tail {tail}");
                    if let Some((start, next, _)) = &got {
                        assert!(*start == 0 || bytes[*start as usize - 1] == b'\n');
                        assert_eq!(bytes[*next as usize - 1], b'\n');
                    }
                }
                for stop in [size, size / 2, size / 3 + 1, 1] {
                    if stop == 0 {
                        continue;
                    }
                    let got = before_window(&p, stop, tail, max).unwrap();
                    let exp = ref_before(&p, stop, tail, max);
                    assert_eq!(got, exp, "before file {i} stop {stop} span {tail}");
                }
            }
            assert_eq!(parse_lines(&bytes), ref_parse_lines(&bytes));
        }
        // the parallel path (over 512 KB) keeps the order and the bad lines out
        let mut big = vec![];
        for k in 0..3000 {
            big.extend_from_slice(json!({ "k": k, "pad": "y".repeat(300) }).to_string().as_bytes());
            big.extend_from_slice(if k % 7 == 0 { b"\nbroken{\n" } else { b"\n" });
        }
        assert!(big.len() > 512 * 1024);
        assert_eq!(parse_lines(&big), ref_parse_lines(&big));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn new_change() -> Change {
        Change {
            tp: PathBuf::new(),
            cwd: if cfg!(windows) { "C:\\work".into() } else { "/work".into() },
            offset: 0,
            carry: vec![],
            order: vec![],
            map: HashMap::new(),
            touched: HashMap::new(), first_use: HashMap::new(),
            created: HashSet::new(),
            edits: 0,
            last: Value::Null,
            file_res: HashMap::new(),
        }
    }
    fn state(c: &Change) -> String {
        let map: Vec<String> = c.order.iter().map(|k| format!("{k}={:?}/{:?}", c.map[k].backup, c.map[k].version)).collect();
        let mut created: Vec<&String> = c.created.iter().collect();
        created.sort();
        let mut fu: Vec<(&String, &String)> = c.first_use.iter().collect();
        fu.sort();
        format!("{map:?} {created:?} {fu:?} {} {}", c.edits, c.last)
    }

    #[test]
    fn change_lines_match_line_by_line() {
        let mut r = Rng(12345);
        for round in 0..200 {
            let mut text: Vec<u8> = vec![];
            for k in 0..(1 + r.n(30)) {
                let f = format!("src/f{}.rs", r.n(5));
                let name = ["Edit", "Write", "Read", "MultiEdit"][r.n(4) as usize];
                let line = match r.n(8) {
                    0 => json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": format!("t{k}"), "name": name, "input": { "file_path": f, "new_string": "a\nlonger line\n", "edits": [{ "new_string": "zz top" }] } }] } }).to_string(),
                    1 => json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": format!("t{}", r.n(k + 1)), "content": "File created successfully at x" }] } }).to_string(),
                    2 => json!({ "type": "file-history-snapshot", "snapshot": { "trackedFileBackups": { f: { "backupFileName": if r.n(2) == 0 { json!(null) } else { json!(format!("b{k}@v1")) }, "version": 1 + r.n(3) } } } }).to_string(),
                    3 => json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": [{ "type": "image", "source": { "data": "QUJD".repeat(100) } }] }] } }).to_string(),
                    4 => "garbage \"tool_use\" File created successfully \"file-history-snapshot\" {".to_string(),
                    5 => String::new(),
                    6 => "\u{e9}\u{1F600} plain text with \"tool_use\" mention".to_string(),
                    _ => json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "\"name\":\"Edit\" File created successfully" }] } }).to_string(),
                };
                text.extend_from_slice(line.as_bytes());
                text.push(b'\n');
            }
            if r.n(3) == 0 {
                text.extend_from_slice(&[0xE4, 0xB8, b'\n']); // a cut multi-byte sequence
            }
            text.pop(); // like the scan: the text up to the last line break
            // reference: the old per-chunk decode and split
            let mut a = new_change();
            for line in String::from_utf8_lossy(&text).split('\n') {
                if !line.is_empty() {
                    change_line(&mut a, line);
                }
            }
            let mut b = new_change();
            change_lines(&mut b, &text);
            assert_eq!(state(&a), state(&b), "round {round}");
        }
    }
}
