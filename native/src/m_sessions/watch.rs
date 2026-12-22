// The file watchers of main.js: ~/.claude/projects (startProjectsWatcher) and every other
// agent's sessions directory (startHarnessWatchers), debounced like fs.watch + setTimeout.
use super::{cache, indexer};
use crate::m_harnesses::{self as harnesses, claude, Harness, DEFAULT_HARNESS};
use notify::{EventKind, RecursiveMode, Watcher};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

static WATCHERS: Mutex<Vec<notify::RecommendedWatcher>> = Mutex::new(Vec::new());

/// Path parts of `p` under `root`, or None.
fn parts_under(root: &Path, p: &Path) -> Option<Vec<String>> {
    let rel = p.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    if parts.is_empty() { None } else { Some(parts) }
}

/// Watch `root`; `key` maps a changed path to a folder key; `flush` gets the keys
/// once events have been quiet for `debounce`.
fn watch(root: PathBuf, mode: RecursiveMode, debounce: Duration, key: impl Fn(&[String]) -> Option<String> + Send + 'static, flush: impl Fn(HashSet<String>) + Send + 'static) -> Result<notify::RecommendedWatcher, String> {
    let (tx, rx) = mpsc::channel::<String>();
    let r = root.clone();
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        for p in &ev.paths {
            if let Some(parts) = parts_under(&r, p) {
                if let Some(k) = key(&parts) {
                    let _ = tx.send(k);
                }
            }
        }
    })
    .map_err(|e| e.to_string())?;
    w.watch(&root, mode).map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("relay-watch".into())
        .spawn(move || {
            // ends when the watcher (and with it the sender) is dropped
            while let Ok(first) = rx.recv() {
                let mut set = HashSet::new();
                set.insert(first);
                loop {
                    match rx.recv_timeout(debounce) {
                        Ok(k) => {
                            set.insert(k);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                flush(set);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(w)
}

fn start_projects_watcher(out: &mut Vec<notify::RecommendedWatcher>) {
    let root = claude::projects_dir();
    if !root.exists() || cache::disabled_ids().contains(DEFAULT_HARNESS) {
        return;
    }
    let key = |parts: &[String]| -> Option<String> {
        let folder = parts[0].clone();
        if folder.is_empty() || folder == ".git" {
            return None;
        }
        // only .jsonl changes or a top-level folder being added or removed
        if parts.len() == 1 || parts.last().map(|b| b.ends_with(".jsonl")).unwrap_or(false) {
            Some(folder)
        } else {
            None
        }
    };
    let flush = |folders: HashSet<String>| {
        // Claim a fork's transcript before indexing it, so the page learns the real id in the
        // same beat the row appears (resolvePendingLaunches + detectSessionTransitions).
        let list: Vec<String> = folders.iter().cloned().collect();
        crate::m_terminal::on_claude_folders_changed(&list);
        for f in &folders {
            indexer::folder(f);
        }
        if !folders.is_empty() {
            super::notify("sessions");
        }
    };
    match watch(root.clone(), RecursiveMode::Recursive, Duration::from_millis(500), key, flush) {
        Ok(w) => out.push(w),
        Err(e) => log::error!("Failed to start projects watcher: {e}"),
    }
}

fn start_harness_watchers(out: &mut Vec<notify::RecommendedWatcher>) {
    let disabled = cache::disabled_ids();
    for h in harnesses::available_harnesses() {
        let Some(_) = h.folder_prefix() else { continue };
        if disabled.contains(h.id()) {
            continue;
        }
        let root = h.sessions_root();
        if !root.exists() {
            continue;
        }
        let hh: &'static dyn Harness = h;
        let key = move |parts: &[String]| hh.folder_for_watch_path(parts);
        let flush = move |folders: HashSet<String>| {
            // Claim transcripts before indexing them (resolvePendingLaunches).
            resolve_pending_launches(hh, &folders);
            for f in &folders {
                indexer::folder(f);
            }
            indexer::titles(hh.id());
            if !folders.is_empty() {
                super::notify("sessions");
            }
        };
        match watch(root.clone(), RecursiveMode::Recursive, Duration::from_millis(500), key, flush) {
            Ok(w) => {
                log::info!("[harness-watch] watching {} at {}", h.id(), root.display());
                out.push(w);
            }
            Err(e) => log::error!("[harness-watch] failed to watch {}: {e}", h.id()),
        }
        // Codex names live next to sessions/, not underneath it.
        if let (Some(index), Some(_)) = (h.title_index_path(), h.read_session_titles()) {
            let Some(dir) = index.parent().map(|d| d.to_path_buf()) else { continue };
            let name = index.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let key = move |parts: &[String]| if parts.len() == 1 && parts[0] == name { Some(String::new()) } else { None };
            let flush = move |_: HashSet<String>| {
                indexer::titles(hh.id());
            };
            match watch(dir, RecursiveMode::NonRecursive, Duration::from_millis(300), key, flush) {
                Ok(w) => {
                    log::info!("[harness-title-watch] watching {} at {}", h.id(), index.display());
                    out.push(w);
                }
                Err(e) => log::error!("[harness-title-watch] failed to watch {}: {e}", h.id()),
            }
        }
    }
}

/// (Re)start every watcher for the agents that are switched on.
pub fn restart() {
    let old = std::mem::take(&mut *WATCHERS.lock());
    drop(old); // dropping a watcher stops it
    let mut list = Vec::new();
    start_projects_watcher(&mut list);
    start_harness_watchers(&mut list);
    *WATCHERS.lock() = list;
}

/// resolvePendingLaunches for another agent's changed folders: a session launched under a
/// temporary id is handed the real id of the transcript that matches its launch.
fn resolve_pending_launches(h: &'static dyn Harness, folders: &HashSet<String>) {
    if !h.has_launch_matcher() {
        return;
    }
    let candidates: Vec<String> = folders.iter().flat_map(|f| harnesses::list_folder_transcripts(f)).collect();
    if candidates.is_empty() {
        return;
    }
    // Assumed shape: pending_launches() -> Vec<(temp_id: String, runtime: String, pending_launch: serde_json::Value)>
    // where pending_launch is { tag, forkFrom, projectPath, spawnedAt }.
    // pending_launches(): [{ tempId, runtime, tag, forkFrom, projectPath, spawnedAt }]
    for launch in crate::m_terminal::pending_launches() {
        let temp_id = launch.get("tempId").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let runtime = launch.get("runtime").and_then(|x| x.as_str()).unwrap_or("");
        if temp_id.is_empty() || runtime != h.id() { continue; }
        for file in &candidates {
            let Some(signals) = h.read_launch_signals(file) else { continue };
            if !h.matches_launch(&signals, &launch) { continue; }
            let Some(real_id) = signals.get("sessionId").and_then(|x| x.as_str()) else { continue };
            if crate::m_terminal::adopt_launch(&temp_id, real_id) { break; }
        }
    }
}
