// Port of src/session-transitions.js (fork / plan-accept detection for live
// Claude sessions) and of main.js's pending-launch matching
// (resolvePendingLaunches / sweepPendingLaunches / hasPendingLaunches).
use super::{db, mcp, reg_delete, reg_get, reg_set, reg_snapshot, send, transcript as tx};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn mtime_ms(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(chrono::DateTime::<chrono::Utc>::from(m).timestamp_millis())
}

fn jsonl_names(dir: &Path) -> Option<Vec<String>> {
    let rd = std::fs::read_dir(dir).ok()?;
    Some(rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".jsonl")).collect())
}

/// Detect fork or plan-accept transitions for the live sessions of one ~/.claude/projects folder.
#[allow(dead_code)] // called by the session watchers
pub fn detect_session_transitions(folder: &str) {
    let folder_path = tx::projects_dir().join(folder);
    let Some(current) = jsonl_names(&folder_path) else { return };

    for (session_id, session) in reg_snapshot() {
        // What detection needs, copied out so the PTY reader is not held up by file reads.
        let (known, ff) = {
            let st = session.st.lock();
            // A session whose real id the launch matcher already adopted must not move twice.
            if st.real_session_id.is_some() {
                continue;
            }
            if st.exited || st.is_plain_terminal || st.project_folder.as_deref() != Some(folder) {
                if !st.exited && !st.is_plain_terminal {
                    if let Some(ff) = &st.fork_from {
                        let reason = format!("folderMismatch({} vs {folder})", st.project_folder.as_deref().unwrap_or("null"));
                        log::info!("[fork-detect] skipped session={session_id} forkFrom={ff} reason={reason}");
                    }
                }
                continue;
            }
            (st.known_jsonl_files.clone(), st.fork_from.clone())
        };
        let new_files: Vec<&String> = current.iter().filter(|f| !known.contains(*f)).collect();
        if new_files.is_empty() {
            continue;
        }
        log::debug!(
            "[detect] session={session_id} forkFrom={} folder={folder} newFiles={} knownCount={} currentCount={}",
            ff.as_deref().unwrap_or("none"),
            new_files.len(),
            known.len(),
            current.len()
        );
        let mut empty_files: HashSet<String> = HashSet::new();
        for new_file in new_files {
            let new_path = folder_path.join(new_file);
            let new_id = new_file.strip_suffix(".jsonl").unwrap_or(new_file).to_string();
            let sig = tx::read_new_session_signals(&new_path);

            // No parseable content yet: look again next time, unless it is over an hour old.
            if sig.forked_from.is_none() && sig.parent_session_id.is_none() && sig.slug.is_none() && !sig.plan_content {
                if sig.has_snapshots && ff.is_some() {
                    // a fork file with only snapshots (no user turn yet): matched below
                    log::info!("[detect] session={session_id} matching snapshot-only fork file={new_id}");
                } else {
                    let stale = mtime_ms(&new_path).map(|m| now_ms() - m > 3_600_000).unwrap_or(false);
                    if stale {
                        log::info!("[detect] session={session_id} archiving stale empty file={new_id}");
                    } else {
                        empty_files.insert(new_file.clone());
                    }
                    continue;
                }
            }
            let sig_desc = json!({ "forkedFrom": sig.forked_from, "parentSessionId": sig.parent_session_id, "slug": sig.slug });
            match &ff {
                Some(f) => log::info!("[detect] session={session_id} checking newFile={new_id} signals={sig_desc} forkFrom={f}"),
                None => log::debug!("[detect] session={session_id} checking newFile={new_id} signals={sig_desc} forkFrom=none"),
            }

            // Fork: forkedFrom names this PTY or the session it was forked from
            let mut matched = sig.forked_from.as_deref() == Some(session_id.as_str()) || (ff.is_some() && sig.forked_from == ff);
            // --fork-session: the copied lines carry the source's sessionId under a new file name
            if !matched && ff.is_some() && sig.parent_session_id == ff && Some(&new_id) != ff.as_ref() {
                matched = true;
            }
            // a snapshot-only file while this session waits for a fork
            if !matched && sig.has_snapshots && ff.is_some() {
                matched = true;
            }
            if let (Some(f), false) = (&ff, matched) {
                log::info!(
                    "[detect] session={session_id} NO MATCH for newFile={new_id} forkFrom={f} parentSessionId={} forkedFrom={}",
                    sig.parent_session_id.as_deref().unwrap_or("null"),
                    sig.forked_from.as_deref().unwrap_or("null")
                );
            }
            // Plan-accept: shared slug + planContent + the old session has ExitPlanMode,
            // and the new file was written within 30 s of the old one
            if !matched && sig.plan_content {
                if let Some(slug) = &sig.slug {
                    let old_path = folder_path.join(format!("{session_id}.jsonl"));
                    let (has_exit, old_slug) = tx::read_old_session_tail(&old_path);
                    if has_exit && old_slug.as_deref() == Some(slug.as_str()) {
                        if let (Some(a), Some(b)) = (mtime_ms(&old_path), mtime_ms(&new_path)) {
                            if (b - a).abs() < 30_000 {
                                matched = true;
                            }
                        }
                    }
                }
            }
            if matched {
                {
                    let mut st = session.st.lock();
                    if st.real_session_id.is_some() || st.exited {
                        break; // adopted or ended meanwhile
                    }
                    st.real_session_id = Some(new_id.clone());
                    if sig.slug.is_some() {
                        st.session_slug = sig.slug.clone();
                    }
                }
                let kind = if sig.forked_from.is_some() || ff.is_some() { "fork" } else { "plan-accept" };
                log::info!("[session-transition] {session_id} → {new_id} ({kind})");
                reg_delete(&session_id, &session);
                reg_set(&new_id, session.clone());
                mcp::rekey(&session_id, &new_id);
                // The launch id carries the filing when the session was started from a
                // project; otherwise a fork inherits the filing of its source.
                if !db::copy_assignment(&session_id, &new_id) {
                    if let Some(f) = &ff {
                        db::copy_assignment(f, &new_id);
                    }
                }
                send("session-forked", json!([session_id, new_id]));
                break; // one transition per session per flush
            }
        }
        // Known files now, except the empty ones, which are looked at again next time.
        let mut updated: HashSet<String> = current.iter().cloned().collect();
        for f in &empty_files {
            updated.remove(f);
        }
        session.st.lock().known_jsonl_files = updated;
    }
}

/// Is any session still waiting for its transcript to appear?
#[allow(dead_code)] // called by the session watchers
pub fn has_pending_launches() -> bool {
    reg_snapshot().iter().any(|(_, s)| {
        let st = s.st.lock();
        !st.exited && st.pending_launch.is_some() && st.real_session_id.is_none()
    })
}

/// Sessions still waiting to learn their real id, for the harness that has to find it.
#[allow(dead_code)] // called by the session watchers
pub fn pending_launches() -> Vec<Value> {
    reg_snapshot()
        .iter()
        .filter_map(|(id, s)| {
            let st = s.st.lock();
            if st.exited || st.real_session_id.is_some() {
                return None;
            }
            let p = st.pending_launch.as_ref()?;
            Some(json!({
                "tempId": id, "runtime": st.runtime, "tag": p.tag, "forkFrom": p.fork_from,
                "projectPath": p.project_path, "spawnedAt": p.spawned_at,
            }))
        })
        .collect()
}

/// Adopt a just-written transcript as the real identity of a pending session
/// (the body of main.js resolvePendingLaunches once a transcript matched).
/// False when the session is not pending or another live session owns `real_id`.
#[allow(dead_code)] // called by the session watchers
pub fn adopt_launch(temp_id: &str, real_id: &str) -> bool {
    let Some(session) = reg_get(temp_id) else { return false };
    if reg_get(real_id).is_some() {
        return false;
    }
    let project_id = {
        let mut st = session.st.lock();
        if st.exited || st.pending_launch.is_none() || st.real_session_id.is_some() {
            return false;
        }
        st.real_session_id = Some(real_id.to_string());
        st.pending_launch = None;
        st.project_id.clone()
    };
    log::info!("[launch-detect] {temp_id} → {real_id}");
    reg_delete(temp_id, &session);
    reg_set(real_id, session.clone());
    if project_id.is_some() {
        db::move_assignment(temp_id, real_id);
        db::rekey_plan_links(temp_id, real_id);
    }
    send("session-detected", json!([temp_id, real_id]));
    true
}

/// resolvePendingLaunches for Claude sessions (forks) against candidate transcripts.
/// Other agents' pending launches are matched by their harness (see pending_launches/adopt_launch).
#[allow(dead_code)] // called by the session watchers
pub fn resolve_claude_pending(candidates: &[std::path::PathBuf]) {
    for (temp_id, session) in reg_snapshot() {
        let (fork_from, spawned_at) = {
            let st = session.st.lock();
            if st.exited || st.real_session_id.is_some() || st.runtime.as_deref().map(super::signals::harness_id) != Some("claude") {
                continue;
            }
            match &st.pending_launch {
                Some(p) => (p.fork_from.clone(), p.spawned_at),
                None => continue,
            }
        };
        for path in candidates {
            let Some(sig) = tx::claude_read_launch_signals(path) else { continue };
            if !tx::claude_matches_launch(&sig, fork_from.as_deref(), spawned_at) {
                continue;
            }
            if reg_get(&sig.session_id).is_some() {
                continue;
            }
            if adopt_launch(&temp_id, &sig.session_id) {
                break;
            }
        }
    }
}

/// The ~/.claude/projects watcher saw these folders change: claim forks' transcripts,
/// then look for fork / plan-accept transitions (main.js startProjectsWatcher flushChanges,
/// the part that runs before refreshFolder).
#[allow(dead_code)] // called by the session watchers
pub fn on_claude_folders_changed(folders: &[String]) {
    if has_pending_launches() {
        let mut candidates = Vec::new();
        for f in folders {
            let dir = tx::projects_dir().join(f);
            if let Some(names) = jsonl_names(&dir) {
                candidates.extend(names.into_iter().map(|n| dir.join(n)));
            }
        }
        resolve_claude_pending(&candidates);
    }
    for f in folders {
        if tx::projects_dir().join(f).exists() {
            detect_session_transitions(f);
        }
    }
}

/// Backstop for a dropped watcher event (main.js sweepPendingLaunches, Claude part):
/// every transcript written since a minute before the earliest pending spawn.
#[allow(dead_code)] // called by the session watchers
pub fn sweep_pending_launches() {
    let mut since: Option<i64> = None;
    for (_, s) in reg_snapshot() {
        let st = s.st.lock();
        if st.exited || st.real_session_id.is_some() || st.runtime.as_deref().map(super::signals::harness_id) != Some("claude") {
            continue;
        }
        if let Some(p) = &st.pending_launch {
            since = Some(since.map_or(p.spawned_at, |x: i64| x.min(p.spawned_at)));
        }
    }
    let Some(since) = since else { return };
    let mut candidates = Vec::new();
    if let Ok(rd) = std::fs::read_dir(tx::projects_dir()) {
        for d in rd.flatten() {
            if !d.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let dir = d.path();
            for n in jsonl_names(&dir).unwrap_or_default() {
                let p = dir.join(n);
                if mtime_ms(&p).map(|m| m >= since - 60_000).unwrap_or(false) {
                    candidates.push(p);
                }
            }
        }
    }
    resolve_claude_pending(&candidates);
}
