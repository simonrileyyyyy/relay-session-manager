// Files: the file panel and the project file browser (file-management.js,
// terminal-file-links.js, preview-assets.js and the file handlers of main.js), and the
// 'file-changed' watcher. Path rules are shared with m_projects (project_files, node).
pub mod file_management;
pub mod preview_assets;
pub mod terminal_links;

use crate::m_projects::node::{self, NodeErr};
use crate::m_projects::{git, project_files};
use crate::util::{ok, truthy, Args, R};
use notify::{RecursiveMode, Watcher};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fail(e: NodeErr) -> Value {
    let mut m = Map::new();
    m.insert("ok".into(), json!(false));
    m.insert("error".into(), json!(e.message));
    if let Some(c) = e.code {
        m.insert("code".into(), json!(c));
    }
    Value::Object(m)
}

fn with_ok(mut m: Map<String, Value>) -> Value {
    m.insert("ok".into(), json!(true));
    Value::Object(m)
}

/// String(x || '')
fn str_or_empty(v: &Value) -> String {
    if truthy(v) { node::js_string(v) } else { String::new() }
}

// --- read-file-for-panel / save-file-for-panel / open-file-externally ---

fn read_file_for_panel(file_path: &Value) -> Value {
    let p = node::js_string(file_path);
    match project_files::read_preview_file(&p, None) {
        Ok(m) => with_ok(m),
        Err(e) => fail(e),
    }
}

fn save_file_for_panel(file_path: &Value, content: &Value) -> Value {
    let resolved = node::resolve(&node::js_string(file_path));
    if !node::exists(&resolved) {
        return json!({ "ok": false, "error": "File does not exist" });
    }
    let text = match content {
        Value::String(s) => s.clone(),
        other => node::js_string(other),
    };
    match std::fs::write(&resolved, text) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": NodeErr::io(&e, "open", &resolved).message }),
    }
}

/// Only for a user opening a file, never for background preview reads.
fn open_file_externally(file_path: &Value, project_root: &Value) -> Result<Value, NodeErr> {
    let fp = match file_path {
        Value::String(s) if node::is_absolute(s) => s.clone(),
        _ => return Err("File path must be absolute".into()),
    };
    let mut resolved = node::realpath(&fp)?;
    if !project_root.is_null() {
        let (root, _) = project_files::resolve_project_entry(project_root, &Value::Null)?;
        resolved = project_files::resolve_entry(&root, &node::relative(&root, &resolved))?.1;
    }
    let m = std::fs::metadata(&resolved).map_err(|e| NodeErr::io(&e, "stat", &resolved))?;
    if !m.is_file() {
        return Err("Not a file".into());
    }
    open::that_detached(&resolved).map_err(|e| NodeErr::msg(e.to_string()))?;
    Ok(json!({ "ok": true, "filePath": resolved }))
}

// --- rl-read-md ---

fn read_md(file_path: &Value) -> Value {
    let resolved = node::resolve(&str_or_empty(file_path));
    if !resolved.ends_with(".md") {
        return json!({ "error": "Not a markdown file" });
    }
    if !node::exists(&resolved) {
        return json!({ "ok": true, "text": "", "missing": true });
    }
    match std::fs::read(&resolved) {
        Ok(b) => json!({ "ok": true, "text": String::from_utf8_lossy(&b) }),
        Err(e) => json!({ "error": NodeErr::io(&e, "open", &resolved).message }),
    }
}

// --- rl-new-entry / rl-find-files / rl-grep ---

fn new_entry(project_path: &Value, parent_rel: &Value, name: &Value, kind: &Value) -> Result<Value, NodeErr> {
    let n = name.as_str().unwrap_or("");
    if !name.is_string() || n.trim().is_empty() || n == "." || n == ".." || n.contains(['\\', '/', '\0', ':', '*', '?', '"', '<', '>', '|']) {
        return Ok(json!({ "error": "Enter a name without / \\ : * ? \" < > |" }));
    }
    let (root, _) = project_files::resolve_project_entry(project_path, &Value::Null)?;
    let parent = if truthy(parent_rel) { project_files::resolve_project_entry(&json!(root), &json!(node::js_string(parent_rel)))?.1 } else { root.clone() };
    let pm = std::fs::metadata(&parent).map_err(|e| NodeErr::io(&e, "stat", &parent))?;
    if !pm.is_dir() {
        return Ok(json!({ "error": "Not a folder" }));
    }
    let target = node::join(&parent, n.trim());
    if node::exists(&target) {
        return Ok(json!({ "error": "A file or folder with that name already exists" }));
    }
    if matches!(kind.as_str(), Some("folder" | "directory")) {
        std::fs::create_dir(&target).map_err(|e| NodeErr::io(&e, "mkdir", &target))?;
    } else {
        std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| NodeErr::io(&e, "open", &target))?;
    }
    let rel = node::relative(&root, &target).split(node::SEP).collect::<Vec<_>>().join("/");
    Ok(json!({ "ok": true, "path": target, "rel": rel }))
}

/// Moves a file or folder into another folder of the project ("" is the project folder itself).
/// Nothing is ever replaced.
/// `other` is the folder `into` belongs to, when that is not the same one.
fn move_entry(project_path: &Value, rel: &Value, into: &Value, other: &Value) -> Result<Value, NodeErr> {
    let (root, from, meta) = file_management::resolve_managed_entry(project_path, rel)?;
    let root = if truthy(other) { project_files::resolve_project_entry(other, &Value::Null)?.0 } else { root };
    let dir = if truthy(into) { project_files::resolve_project_entry(&json!(root), into)?.1 } else { root.clone() };
    if !std::fs::metadata(&dir).is_ok_and(|m| m.is_dir()) { return Ok(json!({ "error": "Not a folder" })); }
    let (a, b) = (std::path::Path::new(&from), std::path::Path::new(&dir));
    if meta.is_dir() && b.starts_with(a) { return Ok(json!({ "error": "A folder can't go into itself" })); }
    let to = node::join(&dir, &node::basename(&from));
    if a.parent() == Some(b) { return Ok(json!({ "ok": true, "from": from, "to": from })); }
    if std::fs::symlink_metadata(&to).is_ok() { return Ok(json!({ "error": "A file or folder with that name is already there" })); }
    if let Err(e) = std::fs::rename(&from, &to) {
        if e.kind() == std::io::ErrorKind::CrossesDevices { return Ok(json!({ "error": "That is on another drive. Move it in your file manager" })); }
        return Err(NodeErr::io(&e, "rename", &from));
    }
    Ok(json!({ "ok": true, "from": from, "to": to }))
}

const FIND_SKIP: [&str; 11] = ["node_modules", ".git", "dist", "build", "out", ".next", ".cache", "__pycache__", ".venv", "venv", "target"];

fn find_files(project_path: &Value, query: &Value) -> Result<Value, NodeErr> {
    let (root, _) = project_files::resolve_project_entry(project_path, &Value::Null)?;
    let q = str_or_empty(query).to_lowercase().trim().to_string();
    if q.is_empty() {
        return Ok(json!({ "files": [] }));
    }
    let mut out: Vec<String> = vec![];
    let mut stack = vec![String::new()];
    let mut seen = 0usize;
    while out.len() < 200 && seen < 20000 {
        let Some(rel) = stack.pop() else { break };
        let Ok(rd) = std::fs::read_dir(node::join(&root, &rel)) else { continue };
        for e in rd.flatten() {
            seen += 1;
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !FIND_SKIP.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push(r);
                }
            } else if ft.is_file() && r.to_lowercase().contains(&q) {
                out.push(r);
                if out.len() >= 200 {
                    break;
                }
            }
        }
    }
    let starts = |x: &str| node::basename(x).to_lowercase().starts_with(&q);
    out.sort_by(|x, y| {
        let (a, b) = (starts(x), starts(y));
        if a == b { node::js_len(x).cmp(&node::js_len(y)) } else if a { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }
    });
    Ok(json!({ "files": out }))
}

const GREP_SKIP: [&str; 12] = ["node_modules", ".git", "dist", "build", "out", ".next", ".cache", "__pycache__", ".venv", "venv", "target", "coverage"];
static GREP_BIN: Lazy<regex::Regex> = Lazy::new(|| {
    regex::Regex::new(r"(?i)\.(png|jpe?g|gif|webp|ico|bmp|mp4|webm|mov|mp3|wav|ogg|zip|gz|7z|rar|pdf|exe|dll|so|dylib|bin|woff2?|ttf|otf|eot|psd|ai|sqlite|db|lock)$").unwrap()
});

/// JavaScript's indexOf on UTF-16 code units.
fn index_of16(hay: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn slice16(s: &[u16], from: usize, to: usize) -> String {
    let to = to.min(s.len());
    let from = from.min(to);
    String::from_utf16_lossy(&s[from..to])
}

/// Text search inside a project folder's files (main.js rl-grep, same limits).
fn grep(project_path: &Value, query: &Value, opts: &Value) -> Result<Value, NodeErr> {
    let (root, _) = project_files::resolve_project_entry(project_path, &Value::Null)?;
    let raw = str_or_empty(query);
    if raw.trim().is_empty() {
        return Ok(json!({ "files": [] }));
    }
    let cs = truthy(opts.get("caseSensitive").unwrap_or(&Value::Null));
    let q = if cs { raw.clone() } else { raw.to_lowercase() };
    let q16: Vec<u16> = q.encode_utf16().collect();
    let raw_len = node::js_len(&raw);
    let mut files: Vec<(String, Value)> = vec![];
    let (mut hits, mut scanned, mut seen, mut more) = (0usize, 0usize, 0usize, false);
    let mut stack = vec![String::new()];
    while seen < 30000 {
        let Some(rel) = stack.pop() else { break };
        let Ok(rd) = std::fs::read_dir(node::join(&root, &rel)) else { continue };
        let mut ents: Vec<std::fs::DirEntry> = rd.flatten().collect();
        let names: Vec<String> = ents.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let mut order: Vec<usize> = (0..ents.len()).collect();
        order.sort_by(|&x, &y| node::js_cmp(&names[y], &names[x]));
        let mut taken: Vec<Option<std::fs::DirEntry>> = ents.drain(..).map(Some).collect();
        for i in order {
            let d = taken[i].take().unwrap();
            let name = &names[i];
            seen += 1;
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = d.file_type() else { continue };
            if ft.is_dir() {
                if !GREP_SKIP.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push(r);
                }
                continue;
            }
            if !ft.is_file() || GREP_BIN.is_match(name) {
                continue;
            }
            if hits >= 400 || scanned >= 4000 {
                more = true;
                break;
            }
            let full = node::join(&root, &r);
            let Ok(m) = std::fs::metadata(&full) else { continue };
            if m.len() > 1024 * 1024 {
                continue;
            }
            let Ok(bytes) = std::fs::read(&full) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            scanned += 1;
            if let Some(z) = text.find('\0') {
                if node::js_len(&text[..z]) < 8000 {
                    continue;
                }
            }
            let hay_has = if cs { text.contains(&q) } else { text.to_lowercase().contains(&q) };
            if !hay_has {
                continue;
            }
            let mut matches = vec![];
            for (i, line) in crate::m_projects::plan_parser::split_lines(&text).iter().enumerate() {
                if matches.len() >= 50 {
                    break;
                }
                let l16: Vec<u16> = line.encode_utf16().collect();
                let cmp16: Vec<u16> = if cs { l16.clone() } else { line.to_lowercase().encode_utf16().collect() };
                if let Some(c) = index_of16(&cmp16, &q16) {
                    let from = c.saturating_sub(40);
                    matches.push(json!({
                        "line": i + 1, "col": c, "len": raw_len,
                        "pre": format!("{}{}", if from > 0 { "\u{2026}" } else { "" }, slice16(&l16, from, c)),
                        "hit": slice16(&l16, c, c + raw_len),
                        "post": slice16(&l16, c + raw_len, c + raw_len + 120),
                    }));
                }
            }
            hits += matches.len();
            files.push((r.clone(), json!({ "rel": r, "path": full, "matches": matches })));
        }
        if more {
            break;
        }
    }
    files.sort_by(|a, b| node::locale_cmp(&a.0, &b.0));
    Ok(json!({ "files": files.into_iter().map(|x| x.1).collect::<Vec<_>>(), "more": more, "hits": hits }))
}

// --- rl-git-status (cached 1.5 s per folder) ---

static GIT_CACHE: Lazy<Mutex<HashMap<String, (Instant, Value)>>> = Lazy::new(|| Mutex::new(HashMap::new()));

fn git_status(project_path: &Value) -> Value {
    let key = str_or_empty(project_path);
    if let Some((at, v)) = GIT_CACHE.lock().get(&key) {
        if at.elapsed() < Duration::from_millis(1500) {
            return v.clone();
        }
    }
    let run = |args: &[&str]| -> Option<String> {
        let mut all = vec!["-C", key.as_str()];
        all.extend_from_slice(args);
        git::run_raw_timeout(&all, Duration::from_millis(5000), 8 * 1024 * 1024)
    };
    let mut r = json!({ "repo": false });
    if let Some(top) = run(&["rev-parse", "--show-toplevel"]).filter(|t| !t.is_empty()) {
        let top_dir = top.trim().to_string();
        if let Some(out) = run(&["status", "--porcelain=v1", "-z", "-b", "--untracked-files=all"]) {
            let parts: Vec<&str> = out.split('\0').collect();
            let mut files = vec![];
            let mut branch = String::new();
            let mut i = 0;
            while i < parts.len() {
                let e = parts[i];
                if e.is_empty() {
                    i += 1;
                    continue;
                }
                if let Some(b) = e.strip_prefix("## ") {
                    let b = b.find("...").map(|k| &b[..k]).unwrap_or(b);
                    let b = b.strip_prefix("No commits yet on ").unwrap_or(b);
                    branch = if b == "HEAD (no branch)" { "detached".into() } else { b.to_string() };
                    i += 1;
                    continue;
                }
                let xy: Vec<char> = e.chars().take(2).collect();
                let xys: String = xy.iter().collect();
                let rel: String = e.chars().skip(3).collect();
                let x = xy.first().copied().unwrap_or(' ');
                if x == 'R' || x == 'C' {
                    i += 1; // the old name follows
                }
                let code = if xys == "??" {
                    "U"
                } else if xys.contains('U') || xys == "AA" || xys == "DD" {
                    "C"
                } else if xys.contains('D') {
                    "D"
                } else if x == 'A' {
                    "A"
                } else if x == 'R' {
                    "R"
                } else {
                    "M"
                };
                files.push(json!({ "path": node::join(&top_dir, &rel), "code": code }));
                i += 1;
            }
            r = json!({ "repo": true, "branch": branch, "top": top_dir, "files": files });
        }
    }
    GIT_CACHE.lock().insert(key, (Instant::now(), r.clone()));
    r
}

// --- rl-open-in-editor ---

fn which(cmd: &str) -> Option<String> {
    let (okk, out, _) = crate::util::run(if cfg!(windows) { "where" } else { "which" }, &[cmd], None);
    if !okk {
        return None;
    }
    out.split('\n').next().map(|l| l.trim_end_matches('\r').trim().to_string()).filter(|s| !s.is_empty())
}

fn open_in_editor(file_path: &Value) -> Value {
    let fp = node::js_string(file_path);
    for (cmd, name) in [("cursor", "Cursor"), ("code", "VS Code")] {
        let Some(bin) = which(cmd) else { continue };
        let lower = bin.to_lowercase();
        let mut c = if cfg!(windows) && (lower.ends_with(".cmd") || lower.ends_with(".bat")) {
            let mut c = std::process::Command::new("cmd");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.raw_arg(format!("/d /s /c \"\"{bin}\" -g \"{}\"\"", fp.replace('"', "")));
            }
            c
        } else {
            let mut c = std::process::Command::new(&bin);
            c.arg("-g").arg(&fp);
            c
        };
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000 | 0x0000_0008); // CREATE_NO_WINDOW | DETACHED_PROCESS
        }
        if c.spawn().is_ok() {
            return json!({ "ok": true, "app": name });
        }
    }
    match open::that_detached(&fp) {
        Ok(()) => json!({ "ok": true, "app": "default app" }),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

// --- watch-file / unwatch-file: 'file-changed' 300 ms after a file's content changes ---

struct FileWatch {
    watcher: notify::RecommendedWatcher,
    files: HashSet<PathBuf>,
}
static FILE_WATCH: Lazy<Mutex<Option<FileWatch>>> = Lazy::new(|| Mutex::new(None));

#[cfg(test)]
pub(crate) static FILE_EVENTS: Lazy<Mutex<Vec<String>>> = Lazy::new(|| Mutex::new(vec![]));

fn emit_file_changed(p: &str) {
    #[cfg(test)]
    FILE_EVENTS.lock().push(p.to_string());
    crate::util::emit("file-changed", json!([p]));
}

fn start_file_watcher() -> Result<FileWatch, String> {
    let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            // fs.watch 'change': the content (or its timestamps) changed, not a rename
            if let notify::EventKind::Modify(k) = ev.kind {
                if matches!(k, notify::event::ModifyKind::Name(_)) {
                    return;
                }
                for p in ev.paths {
                    let _ = tx.send(p);
                }
            }
        }
    })
    .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let mut pending: HashMap<PathBuf, Instant> = HashMap::new();
        loop {
            let wait = pending.values().map(|d| d.saturating_duration_since(Instant::now())).min().unwrap_or(Duration::from_secs(3600));
            match rx.recv_timeout(wait) {
                Ok(p) => {
                    let watched = FILE_WATCH.lock().as_ref().map(|w| w.files.contains(&p)).unwrap_or(false);
                    if watched {
                        pending.insert(p, Instant::now() + Duration::from_millis(300));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
            let now = Instant::now();
            let due: Vec<PathBuf> = pending.iter().filter(|(_, d)| **d <= now).map(|(p, _)| p.clone()).collect();
            for p in due {
                pending.remove(&p);
                if FILE_WATCH.lock().as_ref().map(|w| w.files.contains(&p)).unwrap_or(false) {
                    emit_file_changed(&p.to_string_lossy());
                }
            }
        }
    });
    Ok(FileWatch { watcher, files: HashSet::new() })
}

fn watch_file(file_path: &Value) -> Value {
    let resolved = node::resolve(&node::js_string(file_path));
    let p = PathBuf::from(&resolved);
    let mut g = FILE_WATCH.lock();
    if g.as_ref().map(|w| w.files.contains(&p)).unwrap_or(false) {
        return json!({ "ok": true });
    }
    if let Err(e) = std::fs::metadata(&resolved) {
        return json!({ "ok": false, "error": NodeErr::io(&e, "watch", &resolved).message });
    }
    if g.is_none() {
        match start_file_watcher() {
            Ok(w) => *g = Some(w),
            Err(e) => return json!({ "ok": false, "error": e }),
        }
    }
    let w = g.as_mut().unwrap();
    if let Err(e) = w.watcher.watch(&p, RecursiveMode::NonRecursive) {
        return json!({ "ok": false, "error": e.to_string() });
    }
    w.files.insert(p);
    json!({ "ok": true })
}

fn unwatch_file(file_path: &Value) -> Value {
    let p = PathBuf::from(node::resolve(&node::js_string(file_path)));
    if let Some(w) = FILE_WATCH.lock().as_mut() {
        if w.files.remove(&p) {
            let _ = w.watcher.unwatch(&p);
        }
    }
    json!({ "ok": true })
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    let v = |i| a.val(i);
    match ch {
        "resolve-terminal-files" => ok(terminal_links::resolve_terminal_files(v(0), v(1))),
        "open-file-externally" => ok(open_file_externally(v(0), v(1)).unwrap_or_else(|e| json!({ "ok": false, "error": e.message }))),
        "read-file-for-panel" => ok(read_file_for_panel(v(0))),
        "list-project-directory" => ok(match project_files::list_project_directory(v(0), v(1)) {
            Ok(entries) => json!({ "ok": true, "entries": entries }),
            Err(e) => json!({ "ok": false, "error": e.message }),
        }),
        "manage-project-entry" => ok(match file_management::manage_project_entry(v(0), v(1), v(2), v(3)) {
            Ok(m) => with_ok(m),
            Err(e) => json!({ "ok": false, "error": e.message }),
        }),
        "read-project-file" => ok(match project_files::read_project_file(v(0), v(1)) {
            Ok(m) => with_ok(m),
            Err(e) => fail(e),
        }),
        "save-file-for-panel" => ok(save_file_for_panel(v(0), v(1))),
        "watch-file" => ok(watch_file(v(0))),
        "unwatch-file" => ok(unwatch_file(v(0))),
        "rl-read-md" => ok(read_md(v(0))),
        "rl-new-entry" => ok(new_entry(v(0), v(1), v(2), v(3)).unwrap_or_else(|e| json!({ "error": e.message }))),
        "rl-move-entry" => ok(move_entry(v(0), v(1), v(2), v(3)).unwrap_or_else(|e| json!({ "error": e.message }))),
        "rl-find-files" => ok(find_files(v(0), v(1)).unwrap_or_else(|e| json!({ "files": [], "error": e.message }))),
        "rl-trash-entry" => ok(match file_management::resolve_managed_entry(v(0), v(1)) {
            Ok((_, fp, _)) => match trash::delete(&fp) {
                Ok(()) => json!({ "ok": true, "path": fp }),
                Err(e) => json!({ "error": e.to_string() }),
            },
            Err(e) => json!({ "error": e.message }),
        }),
        "rl-grep" => ok(grep(v(0), v(1), v(2)).unwrap_or_else(|e| json!({ "files": [], "error": e.message }))),
        "rl-git-status" => ok(git_status(v(0))),
        "rl-open-in-editor" => ok(open_in_editor(v(0))),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
