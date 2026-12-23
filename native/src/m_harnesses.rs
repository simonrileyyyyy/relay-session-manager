// The agents ("harnesses"): each CLI that drives a model and records its sessions on disk.
// Port of src/harnesses/*.js. Each one owns its transcript layout, its transcript format and
// its launch flags; the rest of the app addresses them only through the Harness trait.
use crate::util::{ok, Args, R};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub mod io;
pub mod lite;
mod amp;
mod antigravity;
pub mod claude;
mod codex;
mod copilot;
mod cursor;
mod gemini;
mod kiro;
mod opencode;
// its answers were written down on Windows, with that system's paths and folders
#[cfg(all(test, windows))]
mod parity_tests;

pub use io::FStat;

/// One transcript's row for session_cache, as a harness's readSessionFile returns it.
#[derive(Clone, Debug, Default)]
pub struct Sess {
    pub session_id: String,
    pub folder: String,
    pub project_path: Option<String>,
    pub runtime: String,
    pub session_file: Option<String>,
    pub summary: String,
    pub first_prompt: String,
    pub created: String,
    pub modified: String,
    pub file_mtime: String,
    pub message_count: i64,
    pub text_content: String,
    pub slug: Option<String>,
    pub custom_title: Option<String>,
    pub ai_title: Option<String>,
    pub first_timestamp: Option<String>,
    pub last_timestamp: Option<String>,
    pub head_hash: Option<String>,
    pub indexed_bytes: i64,
}

/// What every agent module provides (see the header of src/harnesses/index.js).
pub trait Harness: Sync + Send {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn binary(&self) -> &'static str;
    /// Namespace of its folder keys; None for Claude's unprefixed one.
    fn folder_prefix(&self) -> Option<&'static str>;
    /// Is one folder exactly one project (Claude) or many (Codex)?
    fn groups_by_project(&self) -> bool;
    fn available(&self) -> bool;
    fn sessions_root(&self) -> PathBuf;
    /// Folder keys under the root (prefixed).
    fn list_folders(&self) -> Vec<String>;
    /// Folder key (prefix stripped) → directory.
    fn folder_path(&self, folder: &str) -> PathBuf;
    fn derive_project_path(&self, _dir: &Path) -> Option<String> {
        None
    }
    fn list_transcripts(&self, dir: &Path) -> Vec<String>;
    fn session_id_from_path(&self, p: &str) -> Option<String>;
    fn transcript_path(&self, row: &Value) -> Option<String> {
        io::tstr(row, "sessionFile").map(String::from)
    }
    fn read_session_file(&self, p: &str, folder: &str, project: Option<&str>, prev: Option<&Value>) -> Option<Sess>;
    fn read_entries(&self, p: &str) -> Result<Vec<Value>, String> {
        io::read_jsonl(p)
    }
    fn to_viewer_entries(&self, entries: Vec<Value>) -> Vec<Value>;
    fn launch_args(&self, session_id: &str, is_new: bool, options: &Value) -> Vec<String>;
    /// A changed file (path parts under the root) → its folder key. The default is codex's
    /// <YYYY>/<MM>/<DD>/<file>.
    fn folder_for_watch_path(&self, parts: &[String]) -> Option<String> {
        let last = parts.last()?;
        if parts.len() >= 4 && (last.ends_with(".jsonl") || last.ends_with(".jsonl.zst")) {
            return Some(format!("{}{}", self.folder_prefix().unwrap_or(""), parts[..3].join("/")));
        }
        None
    }
    /// Titles kept outside the transcripts: None when the agent has none,
    /// Some(None) when the index could not be read (keep the cached ones).
    fn read_session_titles(&self) -> Option<Option<HashMap<String, Option<String>>>> {
        None
    }
    fn title_index_path(&self) -> Option<PathBuf> {
        None
    }
    /// For virtual transcript paths: Some(stat or None-when-missing) when the path is this agent's.
    fn virtual_stat(&self, _p: &str) -> Option<Option<FStat>> {
        None
    }
    fn virtual_folder_mtime(&self, _dir: &Path) -> Option<f64> {
        None
    }
    fn launch_binary(&self) -> Option<String> {
        None
    }
    fn needs_id_detection(&self, _is_new: bool, _options: &Value) -> bool {
        false
    }
    fn launch_env(&self, _temp_id: &str) -> Option<Value> {
        None
    }
    /// Does this agent match launches to transcripts afterwards (has matchesLaunch)?
    fn has_launch_matcher(&self) -> bool {
        false
    }
    fn read_launch_signals(&self, _p: &str) -> Option<Value> {
        None
    }
    fn matches_launch(&self, _signals: &Value, _launch: &Value) -> bool {
        false
    }
    fn parse_title_state(&self, _title: &str) -> Option<&'static str> {
        None
    }
    fn classify_notification(&self, _msg: &str) -> Option<&'static str> {
        None
    }
    fn read_model_catalog(&self) -> Vec<Value> {
        vec![]
    }
}

pub const DEFAULT_HARNESS: &str = "claude";

static ALL: [&dyn Harness; 9] = [
    &claude::Claude,
    &codex::Codex,
    &gemini::Gemini,
    &opencode::OpenCode,
    &amp::Amp,
    &kiro::Kiro,
    &cursor::Cursor,
    &copilot::Copilot,
    &antigravity::Antigravity,
];

/// Every registered harness, usable here or not.
pub fn all() -> &'static [&'static dyn Harness] {
    &ALL
}
/// Harnesses usable on this machine.
pub fn available_harnesses() -> Vec<&'static dyn Harness> {
    ALL.iter().copied().filter(|h| h.available()).collect()
}
/// Look up a harness by id, falling back to Claude (rows from before the runtime column).
pub fn get(id: &str) -> &'static dyn Harness {
    ALL.iter().copied().find(|h| h.id() == id).unwrap_or(ALL[0])
}
pub fn find(id: &str) -> Option<&'static dyn Harness> {
    ALL.iter().copied().find(|h| h.id() == id)
}
/// Which harness a session_cache.folder key belongs to.
pub fn for_folder(folder: &str) -> &'static dyn Harness {
    for h in ALL.iter() {
        if let Some(p) = h.folder_prefix() {
            if folder.starts_with(p) {
                return *h;
            }
        }
    }
    ALL[0]
}
/// The runtime of a cached row ('claude' when unset).
pub fn runtime_of(row: &Value) -> &str {
    io::tstr(row, "runtime").unwrap_or(DEFAULT_HARNESS)
}
/// Absolute transcript path for a cached session row.
pub fn transcript_path(row: &Value) -> Option<String> {
    get(runtime_of(row)).transcript_path(row)
}
/// A session's transcript as the Claude-style records the viewer draws (readSessionViewerEntries).
pub fn viewer_entries(row: &Value) -> Result<Vec<Value>, String> {
    let h = get(runtime_of(row));
    let p = h.transcript_path(row).ok_or_else(|| "The \"path\" argument must be of type string. Received null".to_string())?;
    let entries = h.read_entries(&p)?;
    Ok(h.to_viewer_entries(entries))
}

fn disabled() -> Vec<String> {
    crate::m_db::global()
        .get("disabledHarnesses")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

// ---------- contract ----------

/// Ids of agents that can start sessions (have buildLaunchArgs), enabled or not.
pub fn launchable_ids() -> Vec<String> {
    ALL.iter().map(|h| h.id().to_string()).collect()
}
/// Called after the user switched agents on or off in Settings.
pub fn on_enabled_changed() {
    crate::m_sessions::on_harnesses_toggled();
}
/// harness.buildLaunchArgs(opts) for this agent: what to run for a new or resumed session.
/// `opts` is `{ sessionId, isNew, options }`. Returns the argv array, or None for an unknown agent.
pub fn build_launch_args(harness_id: &str, opts: &Value) -> Option<Value> {
    let h = find(harness_id)?;
    let sid = opts.get("sessionId").map(io::js_string).unwrap_or_else(|| "undefined".to_string());
    let is_new = io::truthy(opts.get("isNew"));
    let options = opts.get("options").cloned().unwrap_or(Value::Null);
    Some(json!(h.launch_args(&sid, is_new, &options)))
}
/// The JS harness object's simple properties for this agent.
pub fn info(harness_id: &str) -> Option<Value> {
    let h = find(harness_id)?;
    let lb = h.launch_binary();
    Some(json!({
        "id": h.id(), "label": h.label(), "binary": h.binary(),
        "command": lb.clone().unwrap_or_else(|| h.binary().to_string()),
        // the resolved program where the JS resolves one (antigravity), else the binary name
        "launchBinary": lb.clone().unwrap_or_else(|| h.binary().to_string()),
        "folderPrefix": h.folder_prefix(), "groupsByProject": h.groups_by_project(),
        "sessionsRoot": h.sessions_root().to_string_lossy(),
        "hasLaunchMatcher": h.has_launch_matcher(),
        "titleIndexPath": h.title_index_path().map(|p| p.to_string_lossy().into_owned()),
    }))
}

// ---------- extra helpers for the terminals module (same behaviour as the JS methods) ----------

/// harness.needsIdDetection({ isNew, options })
pub fn needs_id_detection(harness_id: &str, is_new: bool, options: &Value) -> bool {
    get(harness_id).needs_id_detection(is_new, options)
}
/// harness.launchEnv?.(tempId): extra environment for a launch (codex only).
pub fn launch_env(harness_id: &str, temp_id: &str) -> Option<Value> {
    get(harness_id).launch_env(temp_id)
}
/// harness.readLaunchSignals(file)
pub fn read_launch_signals(harness_id: &str, file: &str) -> Option<Value> {
    get(harness_id).read_launch_signals(file)
}
/// harness.matchesLaunch(signals, pendingLaunch); pendingLaunch is { tag, forkFrom, projectPath, spawnedAt }.
pub fn matches_launch(harness_id: &str, signals: &Value, launch: &Value) -> bool {
    get(harness_id).matches_launch(signals, launch)
}
pub fn has_launch_matcher(harness_id: &str) -> bool {
    get(harness_id).has_launch_matcher()
}
/// What an OSC 0 title says: 'busy' | 'idle' | 'attention' | None.
pub fn parse_title_state(harness_id: &str, title: &str) -> Option<&'static str> {
    get(harness_id).parse_title_state(title)
}
/// What an OSC 9 notification means: 'attention' | 'idle' | None.
pub fn classify_notification(harness_id: &str, msg: &str) -> Option<&'static str> {
    get(harness_id).classify_notification(msg)
}
/// progressBusyState({ level, titleBusy })
pub fn progress_busy_state(level: &str, title_busy: bool) -> Option<&'static str> {
    match level {
        "0" => if title_busy { None } else { Some("idle") },
        "1" | "2" | "3" => Some("busy"),
        _ => None,
    }
}
/// Transcript files of a folder key, as the watcher's launch detection lists them.
pub fn list_folder_transcripts(folder: &str) -> Vec<String> {
    let h = for_folder(folder);
    let dir = match h.folder_prefix() {
        Some(p) => h.folder_path(&folder[p.len()..]),
        None => crate::m_harnesses::claude::projects_dir().join(folder),
    };
    h.list_transcripts(&dir)
}

pub fn handle(ch: &str, _a: &Args) -> Option<R> {
    match ch {
        "get-harnesses" => {
            let dis = disabled();
            let v: Vec<Value> = ALL
                .iter()
                .map(|h| json!({ "id": h.id(), "label": h.label(), "enabled": !dis.iter().any(|d| d == h.id()), "available": h.available() }))
                .collect();
            ok(v)
        }
        "get-codex-models" => ok(get("codex").read_model_catalog()),
        _ => None,
    }
}
