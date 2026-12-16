// Plan tracker and todos (projects.js). plan-tracker.md and todos.md are parsed with the
// same rules as the page (plan_parser). Ticks are written line by line so the rest of the
// file stays as the agent wrote it. A watcher on each project folder notices ticks made by a
// session and records which session did them (plan_links), and tells the page
// ('project-plan-changed', projectId).
use super::node::{self, NodeErr};
use super::plan_parser as pp;
use super::projects::s;
use super::{emit_event, notify_changed, store};
use notify::{RecursiveMode, Watcher};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const TRACKER_FILE: &str = "plan-tracker.md";
pub const TODOS_FILE: &str = "todos.md";

fn file_for_kind(kind: &Value) -> Option<&'static str> {
    match kind.as_str() {
        Some("plan") => Some(TRACKER_FILE),
        Some("todos") => Some(TODOS_FILE),
        _ => None,
    }
}

fn read_text_or_empty(p: &str) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

static COMMENT_RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?s)<!--.*?-->").unwrap());

fn has_body(content: &str) -> bool {
    let stripped = COMMENT_RE.replace_all(content, "");
    pp::split_lines(&stripped).iter().any(|l| {
        let t = pp::js_trim(l);
        !t.is_empty() && !(t.starts_with('#') && t[1..].starts_with(|c: char| c.is_whitespace()))
    })
}

fn err(m: impl Into<String>) -> Value {
    json!({ "error": m.into() })
}

/// Everything the Plan tab shows.
pub fn read_project_plan(project_id: &str) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let root = s(&p, "root");
    let plan_path = node::join(&root, "plan.md");
    let tracker_path = node::join(&root, TRACKER_FILE);
    let todos_path = node::join(&root, TODOS_FILE);
    let tracker = read_text_or_empty(&tracker_path);
    let todos = read_text_or_empty(&todos_path);
    json!({
        "ok": true,
        "plan": pp::parse_plan(&tracker),
        "todos": pp::parse_todos(&todos),
        "links": store::list_plan_links(project_id),
        "planPath": plan_path, "trackerPath": tracker_path, "todosPath": todos_path,
        "hasPlan": has_body(&read_text_or_empty(&plan_path)),
        "hasTracker": node::exists(&tracker_path),
        "hasTodos": node::exists(&todos_path),
    })
}

/// main.js rl-plan-read: the raw text of the tracker ('plan') or the todos.
pub fn read_plan_text(project_id: &str, kind: &Value) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let name = if kind.as_str() == Some("todos") { TODOS_FILE } else { TRACKER_FILE };
    match std::fs::read(node::join(&s(&p, "root"), name)) {
        Ok(b) => json!({ "ok": true, "text": String::from_utf8_lossy(&b) }),
        Err(_) => json!({ "ok": true, "text": "" }),
    }
}

fn write(path: &str, content: &str) -> Result<(), String> {
    std::fs::write(path, content).map_err(|e| NodeErr::io(&e, "open", path).message)
}

/// Tick or untick one line of the tracker ('plan') or the todos ('todos').
pub fn set_plan_item(project_id: &str, kind: &Value, line: &Value, done: bool) -> Result<Value, String> {
    let Some(p) = store::get_project(project_id) else { return Ok(err("Project not found")) };
    let Some(name) = file_for_kind(kind) else { return Ok(err(format!("Unknown file: {}", node::js_string(kind)))) };
    let path = node::join(&s(&p, "root"), name);
    if !node::exists(&path) {
        return Ok(err(format!("{name} does not exist yet")));
    }
    let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| NodeErr::io(&e, "open", &path).message)?;
    let Some(r) = pp::toggle_line(&text, node::js_to_number(line), done) else { return Ok(err("That line is not a checkbox")) };
    write(&path, &r.content)?;
    // The page did this, not a session: the watcher must not link it.
    set_snapshot(project_id, name, &r.content);
    Ok(json!({ "ok": true, "text": r.text }))
}

/// Rewrite the text of one checkbox line.
pub fn edit_plan_item(project_id: &str, kind: &Value, line: &Value, text: &Value) -> Result<Value, String> {
    let Some(p) = store::get_project(project_id) else { return Ok(err("Project not found")) };
    let Some(name) = file_for_kind(kind) else { return Ok(err(format!("Unknown file: {}", node::js_string(kind)))) };
    let path = node::join(&s(&p, "root"), name);
    if !node::exists(&path) {
        return Ok(err(format!("{name} does not exist yet")));
    }
    let t = if crate::util::truthy(text) { node::js_string(text) } else { String::new() };
    if pp::js_trim(&t).is_empty() {
        return Ok(err("Nothing to save"));
    }
    let content = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| NodeErr::io(&e, "open", &path).message)?;
    let Some(r) = pp::set_line_text(&content, node::js_to_number(line), &t) else { return Ok(err("That line is not a checkbox")) };
    write(&path, &r.content)?;
    set_snapshot(project_id, name, &r.content);
    Ok(json!({ "ok": true, "text": r.text, "previous": r.previous }))
}

/// Append "- [ ] text", creating the file when missing.
pub fn append_plan_item(project_id: &str, kind: &Value, text: &Value) -> Result<Value, String> {
    let Some(p) = store::get_project(project_id) else { return Ok(err("Project not found")) };
    let Some(name) = file_for_kind(kind) else { return Ok(err(format!("Unknown file: {}", node::js_string(kind)))) };
    let t = if crate::util::truthy(text) { node::js_string(text) } else { String::new() };
    let clean = pp::js_trim(&t).to_string();
    if clean.is_empty() {
        return Ok(err("Nothing to add"));
    }
    let path = node::join(&s(&p, "root"), name);
    let heading = format!("{} {}", s(&p, "name"), if kind.as_str() == Some("plan") { "plan tracker" } else { "todos" });
    let content = pp::append_item(&read_text_or_empty(&path), &clean, &heading);
    write(&path, &content)?;
    set_snapshot(project_id, name, &content);
    Ok(json!({ "ok": true }))
}

/// Replace the whole tracker or todos file with text written on the project page.
pub fn write_plan_file(project_id: &str, kind: &Value, text: &Value) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let Some(name) = file_for_kind(kind) else { return err(format!("Unknown file: {}", node::js_string(kind))) };
    let t = if crate::util::truthy(text) { node::js_string(text) } else { String::new() };
    let content = t.replace("\r\n", "\n").trim_end_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}').to_string() + "\n";
    if let Err(e) = write(&node::join(&s(&p, "root"), name), &content) {
        return err(e);
    }
    set_snapshot(project_id, name, &content);
    json!({ "ok": true })
}

/// Remember which session started or finished an item.
pub fn record_plan_link(project_id: &str, kind: &str, item_text: &str, session_id: &str, link_kind: &str) -> bool {
    if store::get_project(project_id).is_none() || item_text.is_empty() || session_id.is_empty() {
        return false;
    }
    let file = if kind == "todos" { "todos" } else { "plan" };
    store::insert_plan_link(project_id, file, item_text, session_id, link_kind, &crate::util::now_iso());
    true
}

/// Where Claude Code keeps plan-mode plans (~/.claude/plans). Tests point it elsewhere.
pub static PLANS_DIR: Lazy<Mutex<Option<String>>> = Lazy::new(|| Mutex::new(None));
fn plans_dir() -> String {
    PLANS_DIR.lock().clone().unwrap_or_else(|| node::join(&node::join(&node::home(), ".claude"), "plans"))
}

/// Copy a plan-mode plan from ~/.claude/plans into the project as plan.md.
pub fn adopt_plan(project_id: &str, filename: &Value, replace: bool) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let f = if crate::util::truthy(filename) { node::js_string(filename) } else { String::new() };
    let source = node::join(&plans_dir(), &node::basename(&f));
    if !node::exists(&source) {
        return err("That plan file no longer exists");
    }
    let target = node::join(&s(&p, "root"), "plan.md");
    if !replace && has_body(&read_text_or_empty(&target)) {
        return json!({ "error": "plan.md already has content", "exists": true });
    }
    if let Err(e) = std::fs::copy(&source, &target) {
        return err(NodeErr::io(&e, "copyfile", &source).message);
    }
    notify_changed();
    json!({ "ok": true, "planPath": target })
}

// --- The watcher ---
//
// One notify watcher for every project folder (non-recursive), looking only at the two
// checklist files. When a tick appears that the page did not make, the most recently started
// running session of that project gets the credit.

struct Watching {
    watcher: notify::RecommendedWatcher,
    roots: HashMap<String, PathBuf>,                   // projectId -> root
    snapshots: HashMap<String, HashMap<String, String>>, // projectId -> file -> content
}

static WATCH: Lazy<Mutex<Option<Watching>>> = Lazy::new(|| Mutex::new(None));

fn set_snapshot(project_id: &str, name: &str, content: &str) {
    if let Some(w) = WATCH.lock().as_mut() {
        if let Some(m) = w.snapshots.get_mut(project_id) {
            m.insert(name.to_string(), content.to_string());
        }
    }
}

/// Start watching (main.js initPlanWatch).
pub fn init_plan_watch() {
    {
        let mut g = WATCH.lock();
        if g.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<(String, String)>();
        let (ev_tx, ev_rx) = std::sync::mpsc::channel::<PathBuf>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if matches!(ev.kind, notify::EventKind::Access(_)) {
                    return;
                }
                for p in ev.paths {
                    let _ = ev_tx.send(p);
                }
            }
        });
        let watcher = match watcher {
            Ok(w) => w,
            Err(e) => {
                log::error!("[projects] could not start the plan watcher: {e}");
                return;
            }
        };
        // Map changed paths to (projectId, file) without holding the lock in notify's thread.
        let tx2 = tx;
        std::thread::spawn(move || {
            while let Ok(p) = ev_rx.recv() {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if name != TRACKER_FILE && name != TODOS_FILE {
                    continue;
                }
                let Some(parent) = p.parent() else { continue };
                let ids: Vec<String> = WATCH
                    .lock()
                    .as_ref()
                    .map(|w| w.roots.iter().filter(|(_, r)| r.as_path() == parent).map(|(id, _)| id.clone()).collect())
                    .unwrap_or_default();
                for id in ids {
                    let _ = tx2.send((id, name.clone()));
                }
            }
        });
        std::thread::spawn(move || debounce_loop(rx));
        *g = Some(Watching { watcher, roots: HashMap::new(), snapshots: HashMap::new() });
    }
    refresh_plan_watchers();
}

/// Each project has one 300 ms timer, restarted by every change; when it fires, every file
/// that changed meanwhile is handled.
fn debounce_loop(rx: std::sync::mpsc::Receiver<(String, String)>) {
    let mut pending: HashMap<String, (Instant, HashSet<String>)> = HashMap::new();
    loop {
        let wait = pending.values().map(|(d, _)| d.saturating_duration_since(Instant::now())).min().unwrap_or(Duration::from_secs(3600));
        match rx.recv_timeout(wait) {
            Ok((id, name)) => {
                let e = pending.entry(id).or_insert_with(|| (Instant::now(), HashSet::new()));
                e.0 = Instant::now() + Duration::from_millis(300);
                e.1.insert(name);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
        let now = Instant::now();
        let due: Vec<String> = pending.iter().filter(|(_, (d, _))| *d <= now).map(|(k, _)| k.clone()).collect();
        for id in due {
            if let Some((_, names)) = pending.remove(&id) {
                for n in names {
                    on_plan_file_changed(&id, &n);
                }
            }
        }
    }
}

/// Start watchers for new projects and stop those of deleted ones (no-op before init).
pub fn refresh_plan_watchers() {
    let rows = store::list_projects();
    let mut g = WATCH.lock();
    let Some(w) = g.as_mut() else { return };
    let live: HashSet<String> = rows.iter().map(|r| s(r, "id")).collect();
    let gone: Vec<String> = w.roots.keys().filter(|id| !live.contains(*id)).cloned().collect();
    for id in gone {
        if let Some(root) = w.roots.remove(&id) {
            if !w.roots.values().any(|r| *r == root) {
                let _ = w.watcher.unwatch(&root);
            }
        }
        w.snapshots.remove(&id);
    }
    for r in rows {
        let id = s(&r, "id");
        let root = s(&r, "root");
        if w.roots.contains_key(&id) || !node::is_directory(&root) {
            continue;
        }
        let mut snaps = HashMap::new();
        for n in [TRACKER_FILE, TODOS_FILE] {
            snaps.insert(n.to_string(), read_text_or_empty(&node::join(&root, n)));
        }
        let rp = PathBuf::from(&root);
        if !w.roots.values().any(|x| *x == rp) {
            if let Err(e) = w.watcher.watch(&rp, RecursiveMode::NonRecursive) {
                log::error!("[projects] could not watch {root}: {e}");
                continue;
            }
        }
        w.roots.insert(id.clone(), rp);
        w.snapshots.insert(id, snaps);
    }
}

#[allow(dead_code)]
pub fn stop_plan_watchers() {
    *WATCH.lock() = None;
}

/// Tests stand in for the terminal module here.
#[cfg(test)]
pub static TEST_RUNNING: Lazy<Mutex<Option<(String, String)>>> = Lazy::new(|| Mutex::new(None));

/// The running session of a project that most recently started (its real id), or None.
fn running_project_session(project_id: &str) -> Option<String> {
    #[cfg(test)]
    if let Some((pid, sid)) = TEST_RUNNING.lock().clone() {
        if pid == project_id {
            return Some(sid);
        }
    }
    crate::m_terminal::running_project_session(project_id)
}

pub fn on_plan_file_changed(project_id: &str, name: &str) {
    let Some(p) = store::get_project(project_id) else { return };
    let next = read_text_or_empty(&node::join(&s(&p, "root"), name));
    let prev = {
        let mut g = WATCH.lock();
        let Some(w) = g.as_mut() else { return };
        let Some(snaps) = w.snapshots.get_mut(project_id) else { return };
        let prev = snaps.get(name).cloned().unwrap_or_default();
        snaps.insert(name.to_string(), next.clone());
        prev
    };
    if next == prev {
        return;
    }
    let before = pp::ticked_texts(&prev);
    let newly: Vec<String> = pp::ticked_texts(&next).into_iter().filter(|t| !before.contains(t)).collect();
    if !newly.is_empty() {
        if let Some(sid) = running_project_session(project_id) {
            for t in newly {
                record_plan_link(project_id, if name == TRACKER_FILE { "plan" } else { "todos" }, &t, &sid, "ticked");
            }
        }
    }
    emit_event("project-plan-changed", json!([project_id]));
}

#[allow(dead_code)]
pub fn watching(project_id: &str) -> bool {
    WATCH.lock().as_ref().map(|w| w.roots.contains_key(project_id)).unwrap_or(false)
}
