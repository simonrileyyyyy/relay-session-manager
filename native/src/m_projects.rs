// Projects: a piece of work with a folder on disk (projects.js, project-files.js, git.js and
// the project handlers of main.js). Files and previews are in m_files.
//
// Startup (main.js after projects.init): the default-start migration, the brief sync and the
// plan watchers. start() runs them once; the first call into handle() also does, so nothing
// else has to call it.
//
// What lives in other modules reaches this one through hooks those modules may set
// (set_live_hooks / set_tree_sessions_provider); until they do, there are no running sessions
// and the tree's sessions are read from the session_cache table directly.
pub mod git;
pub mod node;
pub mod plan;
pub mod plan_parser;
pub mod project_files;
pub mod projects;
pub mod store;
pub mod templates;

use crate::m_db;
use crate::util::{ok, truthy, Args, R};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::RwLock;
use serde_json::{json, Value};

// --- Hook into the sessions module ---

static TREE_SESSIONS: RwLock<Option<fn(bool) -> Vec<Value>>> = RwLock::new(None);

/// Called by the sessions module: every session object buildProjectsFromCache(showArchived)
/// returns (all folders flattened, plain terminals included), so the tree shows exactly what
/// the Sessions tab shows. Until then the tree reads session_cache directly (no plain terminals).
#[allow(dead_code)] // contract for the sessions module
pub fn set_tree_sessions_provider(f: fn(bool) -> Vec<Value>) {
    *TREE_SESSIONS.write() = Some(f);
}

/// The sessions buildProjectsFromCache() hands the tree.
pub(crate) fn tree_sessions(show_archived: bool) -> Vec<Value> {
    if let Some(f) = *TREE_SESSIONS.read() {
        return f(show_archived);
    }
    let global = m_db::global();
    let list = |k: &str| -> Vec<String> {
        global.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
    };
    let hidden = list("hiddenProjects");
    store::cached_sessions(show_archived, &hidden, &list("disabledHarnesses"))
}

// --- Events ---

#[cfg(test)]
pub(crate) static EMITTED: Lazy<parking_lot::Mutex<Vec<(String, Value)>>> = Lazy::new(|| parking_lot::Mutex::new(vec![]));

pub(crate) fn emit_event(channel: &str, args: Value) {
    #[cfg(test)]
    EMITTED.lock().push((channel.to_string(), args.clone()));
    crate::util::emit(channel, args);
}

/// notifyRendererProjectsChanged() with no reason ('project').
pub(crate) fn notify_changed() {
    #[cfg(test)]
    EMITTED.lock().push(("projects-changed".into(), json!(["project"])));
    crate::m_sessions::notify_projects_changed("project");
}

// --- Startup ---

static STARTED: OnceCell<()> = OnceCell::new();

/// Once: the default-start migration, the brief sync and the plan watchers (in the background).
pub fn start() {
    STARTED.get_or_init(|| {
        std::thread::spawn(|| {
            projects::migrate_default_start();
            projects::sync_all_project_briefs();
            plan::init_plan_watch();
        });
    });
}

// --- Contract for open-terminal ---

/// projects.launchContext(projectId, cwd), what main.js open-terminal reads for a session
/// that belongs to a project. None when the project does not exist. Fields:
///   addDirs:  [string] the project folder and every attached folder, minus cwd itself and
///             anything under it; merge into sessionOptions.addDirs with merge_add_dirs()
///   env:      {CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD: "1"} when addDirs is not empty, else {}
///   worktree: true when cwd is inside one of the project's worktrees (then drop
///             sessionOptions.worktree / worktreeName: no worktree on top of a worktree)
/// open-terminal also calls record_launch_assignment() for a new session with options.projectId
/// and record_plan_link(.., "started") for options.planItem.itemText.
#[allow(dead_code)] // contract for the terminal module
pub fn launch_context(project_id: &str, cwd: &str) -> Option<Value> {
    projects::launch_context(project_id, cwd)
}

/// projects.mergeAddDirs: addDirs is a comma-separated string.
#[allow(dead_code)] // contract for the terminal / sessions modules
pub fn merge_add_dirs(existing: &str, extra: &[String]) -> String {
    projects::merge_add_dirs(existing, extra)
}

/// projects.recordLaunchAssignment(sessionId, sessionOptions): {projectId, trackId} or None.
#[allow(dead_code)] // contract for the terminal / sessions modules
pub fn record_launch_assignment(session_id: &str, options: &Value) -> Option<Value> {
    projects::record_launch_assignment(session_id, options)
}

/// projects.recordPlanLink(projectId, file ('plan' | 'todos'), itemText, sessionId, kind).
#[allow(dead_code)] // contract for the terminal / sessions modules
pub fn record_plan_link(project_id: &str, file: &str, item_text: &str, session_id: &str, kind: &str) -> bool {
    plan::record_plan_link(project_id, file, item_text, session_id, kind)
}

// --- add-project / remove-project (session folders under ~/.claude/projects) ---

static CLAUDE_PROJECTS_DIR: Lazy<RwLock<Option<std::path::PathBuf>>> = Lazy::new(|| RwLock::new(None));
fn claude_projects_dir() -> std::path::PathBuf {
    CLAUDE_PROJECTS_DIR.read().clone().unwrap_or_else(crate::util::claude_projects_dir)
}

/// encode-project-path.js: the folder name Claude Code uses for a project path.
pub fn encode_project_path(project_path: &str) -> String {
    let units: Vec<u16> = project_path.encode_utf16().collect();
    let sanitized: String = units.iter().map(|&u| if (u as u8 as u16 == u) && (u as u8).is_ascii_alphanumeric() { u as u8 as char } else { '-' }).collect();
    if sanitized.len() <= 200 {
        return sanitized;
    }
    let mut h: i32 = 0;
    for &u in &units {
        h = (h << 5).wrapping_sub(h).wrapping_add(u as i32);
    }
    let mut n = (h as i64).abs();
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = vec![];
    if n == 0 {
        s.push(b'0');
    }
    while n > 0 {
        s.push(digits[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    format!("{}-{}", &sanitized[..200], String::from_utf8(s).unwrap())
}

fn add_project(project_path: &Value) -> Value {
    let pp = project_path.as_str().unwrap_or("").to_string();
    let run = || -> Result<Value, String> {
        let meta = std::fs::metadata(&pp).map_err(|e| node::NodeErr::io(&e, "stat", &pp).message)?;
        if !meta.is_dir() {
            return Ok(json!({ "error": "Path is not a directory" }));
        }
        // Unhide if previously hidden
        let mut global = m_db::global();
        let hidden = global.get("hiddenProjects").and_then(|v| v.as_array()).cloned();
        if let Some(h) = hidden {
            if h.iter().any(|x| x.as_str() == Some(&pp)) {
                global["hiddenProjects"] = Value::Array(h.into_iter().filter(|x| x.as_str() != Some(&pp)).collect());
                if let Some(ts) = global.get_mut("hiddenProjectTimestamps").and_then(|v| v.as_object_mut()) {
                    ts.remove(&pp);
                }
                m_db::set_setting("global", &global);
            }
        }
        // The folder in ~/.claude/projects, so it persists
        let folder = encode_project_path(&pp);
        let folder_path = claude_projects_dir().join(&folder);
        std::fs::create_dir_all(&folder_path).map_err(|e| e.to_string())?;
        // Seed a minimal .jsonl so the cwd can be read back
        let has_jsonl = std::fs::read_dir(&folder_path)
            .map_err(|e| e.to_string())?
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".jsonl"));
        if !has_jsonl {
            let seed = uuid::Uuid::new_v4().to_string();
            let line = json!({
                "type": "user", "cwd": pp, "sessionId": seed, "uuid": uuid::Uuid::new_v4().to_string(),
                "timestamp": crate::util::now_iso(), "message": { "role": "user", "content": "New project" },
            });
            std::fs::write(folder_path.join(format!("{seed}.jsonl")), format!("{line}\n")).map_err(|e| e.to_string())?;
        }
        // Index the folder: the indexer reads it from cache_meta until it has scanned it.
        m_db::exec(
            "INSERT INTO cache_meta (folder, projectPath, indexMtimeMs) VALUES (?1, ?2, 0) ON CONFLICT(folder) DO UPDATE SET projectPath = excluded.projectPath",
            &[&folder, &pp],
        );
        crate::m_sessions::reindex_soon();
        notify_changed();
        Ok(json!({ "ok": true, "folder": folder, "projectPath": pp }))
    };
    run().unwrap_or_else(|e| json!({ "error": e }))
}

fn remove_project(project_path: &Value) -> Value {
    let pp = node::js_string(project_path);
    let mut global = m_db::global();
    let mut hidden: Vec<Value> = global.get("hiddenProjects").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if !hidden.iter().any(|x| x.as_str() == Some(&pp)) {
        hidden.push(json!(pp));
    }
    global["hiddenProjects"] = Value::Array(hidden);
    let mut ts = global.get("hiddenProjectTimestamps").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    ts.insert(pp.clone(), json!(node::now_ms()));
    global["hiddenProjectTimestamps"] = Value::Object(ts);
    m_db::set_setting("global", &global);
    // The cache and search index of this folder go
    let folder = encode_project_path(&pp);
    m_db::exec("DELETE FROM session_cache WHERE folder = ?1", &[&folder]);
    m_db::exec("DELETE FROM cache_meta WHERE folder = ?1", &[&folder]);
    m_db::exec("DELETE FROM search_fts WHERE rowid IN (SELECT rowid FROM search_map WHERE type = 'session' AND folder = ?1)", &[&folder]);
    m_db::exec("DELETE FROM search_map WHERE type = 'session' AND folder = ?1", &[&folder]);
    m_db::delete_setting(&format!("project:{pp}"));
    notify_changed();
    json!({ "ok": true })
}

// --- main.js handlers that also touch running terminals ---

fn set_session_assignment(a: &Args) -> Value {
    let sid = a.str(0);
    let pid = Some(a.str(1)).filter(|_| truthy(a.val(1)));
    let tid = Some(a.str(2)).filter(|_| truthy(a.val(2)));
    let r = projects::assign_session(&sid, pid.as_deref(), tid.as_deref());
    // Raw terminals have no transcript to rehydrate this from: keep the live PTY in step
    // (main.js: only a plain terminal's projectId / trackId change; trackId is null without a project).
    if r.get("error").is_none() {
        crate::m_terminal::set_terminal_assignment(&sid, pid.as_deref(), tid.as_deref());
    }
    r
}

fn delete_track(a: &Args) -> Value {
    let id = a.str(0);
    let Some(track) = store::get_track(&id) else { return json!({ "error": "Track not found" }) };
    let archive = a.val(1).get("archiveSessions") == Some(&Value::Bool(true));
    let pid = projects::s(&track, "projectId");
    let name = projects::s(&track, "name");
    // Raw terminals have no transcript row, but take part in track deletion.
    for sid in crate::m_terminal::plain_terminals_on_track(&id) { store::set_session_assignment(&sid, Some(&pid), Some(&id)); }
    let r = projects::delete_track(&id, archive);
    if r.get("error").is_some() {
        return r;
    }
    // Live sessions on the track (or among those it moved) lose it; with archiveSessions the
    // running ones are stopped.
    let affected: Vec<String> = r["sessionIds"].as_array().map(|x| x.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    crate::m_terminal::after_track_deleted(&id, &name, &affected, archive);
    r
}

/// Run a handler, turning a panic-free Err into { error } like main.js guarded().
fn guarded(r: Result<Value, String>) -> Option<R> {
    ok(r.unwrap_or_else(|e| {
        log::error!("[projects] {e}");
        json!({ "error": e })
    }))
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    start();
    let id = || a.str(0);
    match ch {
        "add-project" => ok(add_project(a.val(0))),
        "remove-project" => ok(remove_project(a.val(0))),
        "get-project-tree" => {
            // Until the cache is populated there is nothing to file (projects-changed follows).
            if !store::is_cache_populated() || !store::is_search_index_populated() {
                return ok(json!({ "projects": [] }));
            }
            ok(projects::build_project_tree(truthy(a.val(0))))
        }
        "create-project" => ok(projects::create_project(a.val(0))),
        "update-project" => ok(projects::update_project(&id(), a.val(1))),
        "delete-project" => ok(projects::delete_project(&id())),
        "attach-project-folder" => ok(projects::attach_folder(&id(), a.val(1))),
        "detach-project-folder" => ok(projects::detach_folder(&id(), a.val(1), a.val(2))),
        "set-session-assignment" => ok(set_session_assignment(a)),
        "create-track" => ok(projects::create_track(&id(), a.val(1))),
        "update-track" => ok(projects::update_track(&id(), a.val(1))),
        "delete-track" => ok(delete_track(a)),
        "get-projects-root" => ok(projects::projects_root()),
        "get-project-git-status" => guarded(projects::folder_git_status(&id(), truthy(a.val(1).get("force").unwrap_or(&Value::Null)))),
        "get-folder-git-status" => {
            let p = if truthy(a.val(0)) { node::js_string(a.val(0)) } else { String::new() };
            ok(projects::folder_git_info(&p, false))
        }
        "list-env-files" => {
            let p = if truthy(a.val(0)) { node::js_string(a.val(0)) } else { String::new() };
            ok(json!({ "ok": true, "files": projects::list_env_files(&p), "defaults": projects::default_env_selection(&p) }))
        }
        "save-project-brief" => ok(projects::save_brief(&id(), a.val(1))),
        "create-project-file" => ok(projects::create_project_file(&id(), a.val(1), a.val(2))),
        "add-project-files" => ok(projects::add_project_files(&id(), a.val(1))),
        "list-recent-project-files" => ok(projects::list_recent_project_files(&id(), &Value::Null)),
        "get-project-plan" => ok(plan::read_project_plan(&id())),
        "set-plan-item" => guarded(plan::set_plan_item(&id(), a.val(1), a.val(2), truthy(a.val(3)))),
        "rl-plan-write" => ok(plan::write_plan_file(&id(), a.val(1), a.val(2))),
        "rl-plan-read" => ok(plan::read_plan_text(&id(), a.val(1))),
        "append-plan-item" => guarded(plan::append_plan_item(&id(), a.val(1), a.val(2))),
        "edit-plan-item" => guarded(plan::edit_plan_item(&id(), a.val(1), a.val(2), a.val(3))),
        "adopt-plan" => ok(plan::adopt_plan(&id(), a.val(1), truthy(a.val(2).get("replace").unwrap_or(&Value::Null)))),
        "list-templates" => ok(templates::list_templates()),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
