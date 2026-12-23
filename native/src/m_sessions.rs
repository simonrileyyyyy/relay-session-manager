// Sessions: the session cache and its indexer, the watchers on every agent's session
// folders, and the session handlers of main.js. Port of session-cache.js, session-indexer.js,
// jsonl-scan.js, folder-index-state.js, session-preview.js and stats-refresh.js.
use std::path::Path;
use crate::m_db;
use crate::m_harnesses::{self as harnesses, claude, io};
use crate::util::{ok, Args, R};
use serde_json::{json, Value};

pub(crate) mod cache;
mod indexer;
mod stats;
mod store;
mod watch;

#[allow(unused_imports)]
pub use cache::encode_project_path;

pub fn start() {
    cache::initialize_hidden_project_timestamps();
    std::thread::Builder::new()
        .name("relay-watch-start".into())
        .spawn(watch::restart)
        .ok();
}

/// The cached row of a session (session_cache joined with session_meta), as getCachedSession()
/// returns it plus the session_meta columns (name, starred, archived, projectId, trackId, formerTrackName).
pub fn cached_session(id: &str) -> Option<Value> {
    m_db::read(|c| {
        store::rows(
            c,
            "SELECT c.*, m.name AS name, m.starred AS starred, m.archived AS archived, m.projectId AS projectId, m.trackId AS trackId, m.formerTrackName AS formerTrackName
             FROM session_cache c LEFT JOIN session_meta m ON m.sessionId = c.sessionId WHERE c.sessionId = ?",
            &[&id],
        )
        .into_iter()
        .next()
    })
}
/// Tell the page the session list changed (main.js notifyRendererProjectsChanged).
pub fn notify_projects_changed(reason: &str) {
    notify(reason);
}
pub(crate) fn notify(reason: &str) {
    crate::util::emit("projects-changed", json!([if reason == "sessions" { "sessions" } else { "project" }]));
}
/// sendStatus: the status bar line.
pub(crate) fn send_status(text: &str, ty: &str) {
    let ty = if ty.is_empty() { "info" } else { ty };
    if !text.is_empty() {
        log::info!("[status] ({ty}) {text}");
    }
    crate::util::emit("status-update", json!([text, ty]));
}

static REINDEX_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A session file was written to or created: re-index what changed (debounced 500 ms).
pub fn reindex_soon() {
    if REINDEX_PENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(500));
        REINDEX_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
        indexer::reconcile();
    });
}

/// refreshFolder(folder): re-index one folder key; with `wait`, returns once it is written.
pub fn refresh_folder(folder: &str, wait: bool) {
    let rx = indexer::folder(folder);
    if wait {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(60));
    }
}
/// buildProjectsFromCache(showArchived): the sidebar's projects with their sessions.
pub fn build_projects_from_cache(show_archived: bool) -> Vec<Value> {
    cache::build_projects(show_archived)
}
/// Are the cache and the search index populated (get-project-tree's guard)?
pub fn cache_ready() -> bool {
    m_db::with(|c| store::is_cache_populated(c) && store::is_search_populated(c))
}
/// After agents were switched on or off: watchers follow, and a reconcile picks up
/// whatever a newly enabled agent did meanwhile.
pub fn on_harnesses_toggled() {
    watch::restart();
    indexer::reconcile();
    notify("project");
}

/// The final assistant message of a normalized transcript (session-preview.js).
pub fn last_assistant_message(entries: &[Value], max_len: usize) -> (String, bool) {
    for e in entries.iter().rev() {
        let is_assistant = e.get("type").and_then(|t| t.as_str()) == Some("assistant")
            || e.get("message").and_then(|m| m.get("role")).and_then(|r| r.as_str()) == Some("assistant");
        if !is_assistant {
            continue;
        }
        let text = match e.get("message").and_then(|m| m.get("content")) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(a)) => a
                .iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text") && b.get("text").map(|t| t.is_string()).unwrap_or(false))
                .map(|b| b["text"].as_str().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n\n"),
            _ => String::new(),
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = io::trim(&text).to_string();
        if text.is_empty() {
            continue;
        }
        if max_len < 1 || io::len16(&text) <= max_len {
            return (text, false);
        }
        return (io::slice16(&text, max_len).trim_end().to_string(), true);
    }
    (String::new(), false)
}

fn get_projects(show_archived: bool) -> Vec<Value> {
    let needs_populate = !indexer::initial_complete() && !cache_ready();
    if needs_populate {
        indexer::populate();
        return vec![];
    }
    indexer::reconcile();
    // Backstop for a dropped watcher event: a session waiting for its transcript would
    // otherwise stay under its temporary id. Only runs while something is waiting.
    if crate::m_terminal::has_pending_launches() { crate::m_terminal::sweep_pending_launches(); }
    cache::build_projects(show_archived)
}

/// Moves a Claude session to the project `dir`: Claude looks for a chat under the folder it is started in.
/// `{ none: true }` when it has no chat yet.
fn move_session(id: &str, dir: &str) -> R {
    let fail = |e: &str| Ok(json!({ "error": e }));
    if !regex::Regex::new("^[A-Za-z0-9_-]{1,128}$").unwrap().is_match(id) { return fail("This session can't be moved"); }
    if !Path::new(dir).is_dir() { return fail("That folder is not there anymore"); }
    let root = claude::projects_dir();
    let name = format!("{id}.jsonl");
    let Some(from) = std::fs::read_dir(&root).ok().into_iter().flatten().flatten().map(|d| d.path()).find(|d| d.join(&name).is_file()) else { return Ok(json!({ "none": true })) };
    let folder = cache::encode_project_path(dir);
    let to = root.join(&folder);
    let old = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !old.eq_ignore_ascii_case(&folder) {
        if to.join(&name).exists() || to.join(id).exists() { return fail("That folder already has this session"); }
        if let Err(e) = std::fs::create_dir_all(&to) { return fail(&format!("Could not move it: {e}")); }
        // its agents and saved tool results are in a folder next to the chat
        let side = from.join(id).is_dir();
        if side { if let Err(e) = rename(&from.join(id), &to.join(id)) { return fail(&format!("Could not move it: {e}")); } }
        if let Err(e) = rename(&from.join(&name), &to.join(&name)) {
            if side { let _ = rename(&to.join(id), &from.join(id)); }
            return fail(&format!("Could not move it: {e}"));
        }
    }
    m_db::with(|c| {
        store::set_folder_meta(c, &folder, Some(dir), 0.0);
        store::move_session(c, id, &folder, dir, &to.join(&name).to_string_lossy());
    });
    log::info!("[move] {id}: {old} -> {folder}");
    refresh_folder(&old, true);
    refresh_folder(&folder, true);
    Ok(json!({ "ok": true }))
}
/// A program that just ended can hold its files for a moment.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..10 {
        if std::fs::rename(from, to).is_ok() { return Ok(()); }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    std::fs::rename(from, to)
}

fn trash_sessions(ids: &Value) -> R {
    // any plain id (no path characters): an odd id must still leave the index
    let re = regex::Regex::new("^[A-Za-z0-9_-]{1,128}$").unwrap();
    let mut want: Vec<String> = vec![];
    for x in ids.as_array().into_iter().flatten() {
        let s = io::js_string(x);
        if re.is_match(&s) && !want.contains(&s) {
            want.push(s);
        }
    }
    if want.is_empty() {
        return Ok(json!({ "error": "no sessions" }));
    }
    let root = claude::projects_dir();
    let rd = std::fs::read_dir(&root).map_err(|e| format!("ENOENT: {e}, scandir '{}'", root.display()))?;
    let mut trashed = 0usize;
    for d in rd.flatten() {
        if !d.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        for id in &want {
            for p in [d.path().join(format!("{id}.jsonl")), d.path().join(id)] {
                if !p.exists() {
                    continue;
                }
                match trash::delete(&p) {
                    Ok(()) => {
                        if p.extension().map(|e| e == "jsonl").unwrap_or(false) {
                            trashed += 1;
                        }
                    }
                    Err(e) => log::warn!("[trash] {}: {e}", p.display()),
                }
            }
        }
    }
    for id in &want { crate::m_transcript::share::forget(id); }
    // sessions with no conversation file are only in Relay's index: take them out of it
    m_db::with(|c| {
        for id in &want {
            store::delete_cached_session(c, id);
        }
    });
    Ok(json!({ "trashed": trashed.max(want.len()) }))
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "get-projects" => ok(get_projects(a.bool(0))),
        "search" => {
            let Value::String(q) = a.val(1) else { return ok(json!([])) };
            let ty = a.str(0);
            ok(m_db::read(|c| store::search_by_type(c, &ty, q, 50, a.bool(2))))
        }
        "search-session-ids" => {
            let (Value::String(q), Value::Array(ids)) = (a.val(0), a.val(1)) else { return ok(json!([])) };
            if ids.iter().any(|i| !i.is_string()) {
                return ok(json!([]));
            }
            let ids: Vec<String> = ids.iter().filter_map(|i| i.as_str().map(String::from)).collect();
            ok(m_db::read(|c| store::search_session_ids(c, q, &ids)))
        }
        "toggle-star" => {
            let id = a.str(0);
            ok(json!({ "starred": m_db::with(|c| store::toggle_star(c, &id)) }))
        }
        "rename-session" => {
            let id = a.str(0);
            let name = if a.bool(1) { Some(a.str(1)) } else { None };
            m_db::with(|c| {
                store::set_name(c, &id, name.as_deref());
                let summary = store::cached_session(c, &id).and_then(|r| io::tstr(&r, "summary").map(String::from)).unwrap_or_default();
                let title = format!("{}{}", name.as_deref().map(|n| format!("{n} ")).unwrap_or_default(), summary);
                store::update_search_title(c, &id, "session", &title);
            });
            ok(json!({ "name": name }))
        }
        "archive-session" => {
            let id = a.str(0);
            let v = if a.bool(1) { 1 } else { 0 };
            m_db::with(|c| store::set_archived(c, &id, v));
            ok(json!({ "archived": v }))
        }
        "read-session-jsonl" => {
            let id = a.str(0);
            let Some(row) = m_db::read(|c| store::cached_session(c, &id)) else { return ok(json!({ "error": "Session not found in cache" })) };
            ok(match harnesses::viewer_entries(&row) {
                Ok(e) => json!({ "entries": e }),
                Err(e) => json!({ "error": e }),
            })
        }
        "get-session-last-message" => {
            let id = a.str(0);
            let Some(row) = m_db::read(|c| store::cached_session(c, &id)) else { return ok(json!({ "error": "Session not found in cache" })) };
            ok(match harnesses::viewer_entries(&row) {
                Ok(e) => {
                    let (text, truncated) = last_assistant_message(&e, 4000);
                    json!({ "text": text, "truncated": truncated })
                }
                Err(e) => json!({ "error": e }),
            })
        }
        "get-stats" => ok(stats::get_stats()),
        "refresh-stats" => ok(stats::refresh_stats()),
        "move-session" => Some(move_session(&a.str(0), a.str(1).trim())),
        "cl-trash-sessions" => Some(trash_sessions(a.val(0))),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
