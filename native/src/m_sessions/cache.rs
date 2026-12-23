// Port of src/session-cache.js: keeping session_cache in step with the transcripts on
// disk, and building the sidebar's project list from it.
use super::store::{self, SearchEntry};
use crate::m_db;
use crate::m_harnesses::{self as harnesses, claude, io, Harness, Sess, DEFAULT_HARNESS};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Mirror Claude CLI's project-folder naming (encode-project-path.js).
pub fn encode_project_path(p: &str) -> String {
    let sanitized: String = p.encode_utf16().map(|u| if u < 128 && (u as u8).is_ascii_alphanumeric() { u as u8 as char } else { '-' }).collect();
    if sanitized.len() <= 200 {
        return sanitized;
    }
    let mut h: i32 = 0;
    for u in p.encode_utf16() {
        h = h.wrapping_shl(5).wrapping_sub(h).wrapping_add(u as i32);
    }
    let mut n = (h as i64).unsigned_abs();
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    if n == 0 {
        s.push(b'0');
    }
    while n > 0 {
        s.push(digits[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    format!("{}-{}", &sanitized[..200], String::from_utf8_lossy(&s))
}

/// Folder key → the directory holding its transcripts.
pub fn resolve_folder_path(folder: &str) -> PathBuf {
    let h = harnesses::for_folder(folder);
    match h.folder_prefix() {
        None => claude::projects_dir().join(folder),
        Some(p) => h.folder_path(&folder[p.len()..]),
    }
}

/// Newest change in a folder: the directory itself or any transcript in it (folder-index-state.js).
pub fn folder_index_mtime(dir: &Path) -> f64 {
    if let Some(v) = io::folder_mtime(dir) {
        return v;
    }
    let Some(mut m) = io::fs_stat(dir).map(|s| s.mtime_ms) else { return 0.0 };
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) || !(name.ends_with(".jsonl") || name.ends_with(".jsonl.zst")) {
                continue;
            }
            if let Ok(md) = e.metadata() {
                let t = io::time_ms(md.modified());
                if t > m {
                    m = t;
                }
            }
        }
    }
    m
}

pub fn disabled_ids() -> HashSet<String> {
    store::str_list(&m_db::global(), "disabledHarnesses").into_iter().collect()
}

/// Every folder key worth indexing, across every harness available here.
/// (`available`: the available harnesses, found once per pass: finding them probes PATH)
pub fn list_all_folders_of(available: &[&'static dyn Harness]) -> Vec<String> {
    let disabled = disabled_ids();
    let mut folders = vec![];
    if !disabled.contains(DEFAULT_HARNESS) {
        for (n, d, _) in io::ls(&claude::projects_dir()) {
            if d && n != ".git" {
                folders.push(n);
            }
        }
    }
    for &h in available {
        if h.folder_prefix().is_none() || disabled.contains(h.id()) {
            continue;
        }
        folders.extend(h.list_folders());
    }
    folders
}

pub struct Plan {
    pub folder: String,
    pub harness: &'static dyn Harness,
    pub folder_project: Option<String>,
    pub index_mtime_ms: f64,
    pub to_read: Vec<(String, String, u64)>, // file, session id, size
    pub removed: Vec<String>,
}

/// What refreshing a folder involves, without reading a transcript (stat only).
pub fn plan_folder_refresh(folder: &str, force: bool) -> Option<Plan> {
    let h = harnesses::for_folder(folder);
    let dir = resolve_folder_path(folder);
    if !dir.exists() {
        m_db::with(|c| {
            store::delete_cached_folder(c, folder);
            store::delete_search_folder(c, folder);
        });
        return None;
    }
    let index_mtime_ms = folder_index_mtime(&dir);
    let mut folder_project = h.derive_project_path(&dir);
    // only moved sessions in it: which project it is was written down when they were moved
    if h.folder_prefix().is_none() && folder_project.as_deref().is_some_and(|p| !encode_project_path(p).eq_ignore_ascii_case(folder)) {
        let known = m_db::with(|c| store::all_folder_meta(c)).into_iter().find(|(f, _)| f == folder).and_then(|(_, m)| m.project_path);
        if let Some(k) = known.filter(|k| encode_project_path(k).eq_ignore_ascii_case(folder)) {
            folder_project = Some(k);
        }
    }
    if h.groups_by_project() && folder_project.is_none() {
        m_db::with(|c| store::set_folder_meta(c, folder, None, index_mtime_ms));
        return None;
    }
    let cached: HashMap<String, Option<String>> = m_db::with(|c| store::cached_by_folder(c, folder)).into_iter().collect();
    let mut current = HashSet::new();
    let mut to_read = vec![];
    for file in h.list_transcripts(&dir) {
        let Some(sid) = h.session_id_from_path(&file) else { continue };
        current.insert(sid.clone());
        let Some(st) = io::stat_of(&file) else { continue };
        if !force {
            if let Some(Some(m)) = cached.get(&sid) {
                if *m == st.mtime_iso() {
                    continue;
                }
            }
        }
        to_read.push((file, sid, st.size));
    }
    let removed = cached.keys().filter(|k| !current.contains(*k)).cloned().collect();
    Some(Plan { folder: folder.into(), harness: h, folder_project, index_mtime_ms, to_read, removed })
}

fn restore_impl(c: &rusqlite::Connection, sessions: &[Sess]) -> Vec<String> {
    if sessions.is_empty() {
        return vec![];
    }
    let mut global = store::global(c);
    let hidden: Vec<String> = store::str_list(&global, "hiddenProjects");
    if hidden.is_empty() {
        return vec![];
    }
    let ts = global.get("hiddenProjectTimestamps").cloned().filter(|v| v.is_object()).unwrap_or_else(|| json!({}));
    let mut restored: Vec<String> = vec![];
    for s in sessions {
        let Some(pp) = s.project_path.as_deref() else { continue };
        if !hidden.iter().any(|h| h == pp) {
            continue;
        }
        let hidden_at = io::num(ts.get(pp));
        if !hidden_at.is_finite() {
            continue;
        }
        let mut times = vec![];
        if let Some(f) = s.session_file.as_deref().filter(|f| !f.is_empty()) {
            if let Some(st) = io::stat_of(f) {
                if st.birth_ms.is_finite() && st.birth_ms > 0.0 {
                    times.push(st.birth_ms);
                }
            }
        }
        if let Some(t) = io::date_parse(&s.created) {
            times.push(t);
        }
        let created = times.iter().cloned().fold(f64::NAN, f64::max);
        if created.is_finite() && created >= hidden_at && !restored.iter().any(|r| r == pp) {
            restored.push(pp.to_string());
        }
    }
    if restored.is_empty() {
        return vec![];
    }
    let keep: Vec<Value> = hidden.iter().filter(|p| !restored.contains(p)).map(|p| json!(p)).collect();
    global["hiddenProjects"] = Value::Array(keep);
    let mut next = ts.as_object().cloned().unwrap_or_default();
    for p in &restored {
        next.remove(p);
    }
    global["hiddenProjectTimestamps"] = Value::Object(next);
    store::set_setting(c, "global", &global);
    for p in &restored {
        log::info!("[projects] restored hidden project after new session: {p}");
    }
    restored
}

/// Write a planned folder's freshly read sessions and its removals, in one transaction.
pub fn apply_folder_refresh(plan: &Plan, sessions: &[Sess], finalize: bool) {
    m_db::with(|c| {
        store::tx(c, |c| {
            let mut entries = vec![];
            let mut names = vec![];
            for s in sessions {
                let meta_name = store::get_meta(c, &s.session_id).and_then(|m| io::tstr(&m, "name").map(String::from));
                let name = meta_name.or_else(|| s.custom_title.clone().filter(|x| !x.is_empty())).or_else(|| s.ai_title.clone().filter(|x| !x.is_empty())).unwrap_or_default();
                entries.push(SearchEntry {
                    id: s.session_id.clone(),
                    ty: "session",
                    folder: Some(s.folder.clone()).filter(|f| !f.is_empty()),
                    title: format!("{}{}", if name.is_empty() { String::new() } else { format!("{name} ") }, s.summary),
                    body: s.text_content.clone(),
                });
                if let Some(t) = s.custom_title.as_deref().filter(|x| !x.is_empty()) {
                    names.push((s.session_id.clone(), t.to_string()));
                }
            }
            if !sessions.is_empty() {
                store::upsert_sessions(c, sessions);
            }
            if !entries.is_empty() {
                store::upsert_search(c, &entries);
            }
            for (id, n) in &names {
                store::set_name(c, id, Some(n));
            }
            if finalize {
                for id in &plan.removed {
                    store::delete_cached_session(c, id);
                    store::delete_search_session(c, id);
                }
            }
            restore_impl(c, sessions);
            if finalize {
                store::set_folder_meta(c, &plan.folder, plan.folder_project.as_deref(), plan.index_mtime_ms);
            }
        })
    });
}

/// Pull titles stored outside transcripts (codex's session_index.jsonl) into the cache.
pub fn refresh_harness_titles(h: &dyn Harness) -> usize {
    let Some(Some(titles)) = h.read_session_titles() else { return 0 };
    m_db::with(|c| {
        let meta = store::all_meta(c);
        let mut changed = 0;
        let rows = store::rows(c, "SELECT sessionId, aiTitle, summary, runtime FROM session_cache", &[]);
        for row in rows {
            if harnesses::runtime_of(&row) != h.id() {
                continue;
            }
            let id = row["sessionId"].as_str().unwrap_or("").to_string();
            let title = titles.get(&id).cloned().flatten();
            let cur = io::tstr(&row, "aiTitle").map(String::from);
            if cur == title {
                continue;
            }
            changed += store::update_ai_title(c, &id, title.as_deref(), h.id());
            let display = meta.get(&id).and_then(|m| io::tstr(m, "name").map(String::from)).or_else(|| title.clone()).unwrap_or_default();
            let summary = io::tstr(&row, "summary").unwrap_or("");
            store::update_search_title(c, &id, "session", &format!("{}{}", if display.is_empty() { String::new() } else { format!("{display} ") }, summary));
        }
        changed
    })
}

/// Give hidden projects from older builds a baseline time (initializeHiddenProjectTimestamps).
pub fn initialize_hidden_project_timestamps() {
    let now = io::now_ms();
    m_db::with(|c| {
        let mut global = store::global(c);
        let hidden = store::str_list(&global, "hiddenProjects");
        let mut ts = global.get("hiddenProjectTimestamps").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let mut changed = false;
        for p in &hidden {
            if !io::num(ts.get(p)).is_finite() {
                ts.insert(p.clone(), io::jnum(now));
                changed = true;
            }
        }
        let keys: Vec<String> = ts.keys().cloned().collect();
        for k in keys {
            if !hidden.contains(&k) {
                ts.remove(&k);
                changed = true;
            }
        }
        if changed {
            global["hiddenProjectTimestamps"] = Value::Object(ts);
            store::set_setting(c, "global", &global);
        }
    });
}

/// How many transcripts are read at once while indexing.
const READ_GROUP: usize = 16;

/// The indexer's readers: a few threads, so a cold start does not take every core.
static READ_POOL: once_cell::sync::Lazy<Option<rayon::ThreadPool>> = once_cell::sync::Lazy::new(|| {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    rayon::ThreadPoolBuilder::new().num_threads((n / 2).clamp(1, 8)).thread_name(|i| format!("relay-index-read-{i}")).build().ok()
});

/// Read a group of transcripts (each resuming from its cached row), results in order.
fn read_group(h: &'static dyn Harness, folder: &str, project: Option<&str>, group: &[(String, String, u64)]) -> Vec<Option<Sess>> {
    let prevs: Vec<Option<Value>> = m_db::with(|c| group.iter().map(|(_, sid, _)| store::cached_session(c, sid)).collect());
    let read = |(file, _, _): &(String, String, u64), prev: &Option<Value>| h.read_session_file(file, folder, project, prev.as_ref());
    match READ_POOL.as_ref() {
        Some(pool) if group.len() > 1 => {
            use rayon::prelude::*;
            pool.install(|| group.par_iter().zip(prevs.par_iter()).with_max_len(1).map(|(g, p)| read(g, p)).collect())
        }
        _ => group.iter().zip(prevs.iter()).map(|(g, p)| read(g, p)).collect(),
    }
}

pub struct IndexResult {
    pub count: usize,
    pub changed: bool,
}

/// The indexing pass (indexFoldersInWorker). Small commits with rests in between, so
/// startup indexing does not monopolize CPU or disk.
pub fn index_folders(folders: Option<Vec<String>>, force: bool, progress: &mut dyn FnMut(&str)) -> Result<IndexResult, String> {
    let meta: HashMap<String, f64> = m_db::with(store::all_folder_meta).into_iter().map(|(k, v)| (k, v.index_mtime_ms)).collect();
    let explicit = folders.is_some();
    // which agents are installed: probed once per pass (it looks through PATH for each)
    let available = harnesses::available_harnesses();
    let all = folders.unwrap_or_else(|| list_all_folders_of(&available));
    let mut count = 0;
    let mut changed = false;
    let mut external: HashMap<&'static str, Option<HashMap<String, Option<String>>>> = HashMap::new();
    let pause = std::time::Duration::from_millis(10);
    for (i, folder) in all.iter().enumerate() {
        let m = meta.get(folder).copied();
        if !force && !explicit {
            if let Some(mm) = m {
                let dir = resolve_folder_path(folder);
                if dir.exists() && folder_index_mtime(&dir) <= mm {
                    continue;
                }
            }
        }
        progress(&format!("Indexing folders ({}/{})…", i + 1, all.len()));
        let Some(mut plan) = plan_folder_refresh(folder, force) else {
            changed = true;
            continue;
        };
        let h = plan.harness;
        external.entry(h.id()).or_insert_with(|| h.read_session_titles().flatten());
        let mut batch: Vec<Sess> = vec![];
        let mut bytes = 0usize;
        let mut stable = true;
        let mut started = std::time::Instant::now();
        let flush = |batch: &mut Vec<Sess>, bytes: &mut usize, count: &mut usize, changed: &mut bool, started: &mut std::time::Instant, plan: &Plan| {
            if !batch.is_empty() {
                apply_folder_refresh(plan, batch, false);
                *count += batch.len();
                *changed = true;
                batch.clear();
                *bytes = 0;
            }
            std::thread::sleep(pause.max(started.elapsed() / 3));
            *started = std::time::Instant::now();
        };
        let to_read = std::mem::take(&mut plan.to_read);
        // Transcripts are read a group at a time on a few threads; the sessions are then
        // batched and written in the same order as when they were read one by one.
        let mut done: std::collections::VecDeque<Option<Sess>> = Default::default();
        let mut next_group = 0;
        // (a session id listed twice, e.g. a plain and a compressed rollout: its second read
        // must see what the first wrote, so then they're read one at a time as before)
        let unique = to_read.iter().map(|(_, sid, _)| sid).collect::<HashSet<_>>().len() == to_read.len();
        let group_size = if unique { READ_GROUP } else { 1 };
        for i in 0..to_read.len() {
            if done.is_empty() {
                let group = &to_read[next_group..(next_group + group_size).min(to_read.len())];
                next_group += group.len();
                done.extend(read_group(h, folder, plan.folder_project.as_deref(), group));
            }
            let (file, _, _) = &to_read[i];
            let Some(mut s) = done.pop_front().flatten() else { continue };
            if let Some(Some(t)) = external.get(h.id()) {
                s.ai_title = t.get(&s.session_id).cloned().flatten();
            }
            match io::stat_of(file) {
                Some(st) if st.mtime_iso() == s.file_mtime => {}
                _ => stable = false,
            }
            bytes += s.text_content.len();
            batch.push(s);
            if batch.len() >= 8 || bytes >= 512 * 1024 {
                flush(&mut batch, &mut bytes, &mut count, &mut changed, &mut started, &plan);
            }
        }
        flush(&mut batch, &mut bytes, &mut count, &mut changed, &mut started, &plan);
        plan.to_read = to_read;
        if !stable {
            plan.index_mtime_ms = m.unwrap_or(0.0);
        }
        apply_folder_refresh(&plan, &[], true);
        if !plan.removed.is_empty() {
            changed = true;
        }
    }
    let disabled = disabled_ids();
    for &h in &available {
        if !disabled.contains(h.id()) && refresh_harness_titles(h) > 0 {
            changed = true;
        }
    }
    Ok(IndexResult { count, changed })
}

// ---------- the sidebar ----------

static TERMINAL_SEEN: parking_lot::Mutex<Option<HashMap<String, f64>>> = parking_lot::Mutex::new(None);

/// Plain terminals that are open, from the terminals module (get-active-terminals).
fn active_plain_terminals() -> Vec<Value> {
    // Goes through the get-active-terminals channel ({ sessionId, projectPath, projectId, trackId }).
    // WIRE: or call crate::m_terminal::plain_terminals() directly once merged (same fields expected).
    let r = crate::dispatch("get-active-terminals", &crate::util::Args(vec![]));
    let list = match r {
        Ok(Value::Array(a)) => a,
        _ => vec![],
    };
    let now = io::now_ms();
    let mut seen = TERMINAL_SEEN.lock();
    let map = seen.get_or_insert_with(HashMap::new);
    let ids: HashSet<String> = list.iter().filter_map(|t| io::tstr(t, "sessionId").map(String::from)).collect();
    map.retain(|k, _| ids.contains(k));
    list.into_iter()
        .filter_map(|mut t| {
            let id = io::tstr(&t, "sessionId")?.to_string();
            let at = *map.entry(id).or_insert(now);
            t["_openedAt"] = io::jnum(at);
            Some(t)
        })
        .collect()
}

fn date_ms(v: Option<&Value>) -> f64 {
    v.and_then(|x| x.as_str()).and_then(io::date_parse).unwrap_or(f64::NEG_INFINITY)
}

/// Build the projects response from cached data (buildProjectsFromCache).
pub fn build_projects(show_archived: bool) -> Vec<Value> {
    let (meta, rows, global, folder_meta) = m_db::read(|c| (store::all_meta(c), store::all_cached(c), store::global(c), store::all_folder_meta(c)));
    let hidden: HashSet<String> = store::str_list(&global, "hiddenProjects").into_iter().collect();
    let disabled: HashSet<String> = store::str_list(&global, "disabledHarnesses").into_iter().collect();
    let mut archived_only: HashSet<String> = HashSet::new();
    let mut order: Vec<String> = vec![];
    let mut projects: HashMap<String, Vec<Value>> = HashMap::new();
    let ensure = |p: &str, order: &mut Vec<String>, projects: &mut HashMap<String, Vec<Value>>| {
        if !projects.contains_key(p) {
            projects.insert(p.to_string(), vec![]);
            order.push(p.to_string());
        }
    };
    let null = Value::Null;
    for row in &rows {
        let Some(pp) = io::tstr(row, "projectPath") else { continue };
        if hidden.contains(pp) {
            continue;
        }
        let runtime = harnesses::runtime_of(row).to_string();
        if disabled.contains(&runtime) {
            continue;
        }
        let id = row["sessionId"].as_str().unwrap_or("");
        let m = meta.get(id).unwrap_or(&null);
        let or_null = |v: Option<&Value>| if io::truthy(v) { v.unwrap().clone() } else { Value::Null };
        let or_zero = |v: Option<&Value>| if io::truthy(v) { v.unwrap().clone() } else { json!(0) };
        let s = json!({
            "sessionId": row["sessionId"],
            "summary": row.get("summary").cloned().unwrap_or(Value::Null),
            "firstPrompt": row.get("firstPrompt").cloned().unwrap_or(Value::Null),
            "created": row.get("created").cloned().unwrap_or(Value::Null),
            "modified": row.get("modified").cloned().unwrap_or(Value::Null),
            "messageCount": row.get("messageCount").cloned().unwrap_or(Value::Null),
            "projectPath": pp,
            "slug": or_null(row.get("slug")),
            "aiTitle": or_null(row.get("aiTitle")),
            "runtime": runtime,
            "name": or_null(m.get("name")),
            "starred": or_zero(m.get("starred")),
            "archived": or_zero(m.get("archived")),
            "projectId": or_null(m.get("projectId")),
            "trackId": or_null(m.get("trackId")),
            "formerTrackName": or_null(m.get("formerTrackName")),
        });
        if !show_archived && io::truthy(s.get("archived")) {
            archived_only.insert(pp.to_string());
            continue;
        }
        ensure(pp, &mut order, &mut projects);
        projects.get_mut(pp).unwrap().push(s);
    }
    // empty project directories, resolved through cache_meta
    for (folder, fm) in &folder_meta {
        if harnesses::for_folder(folder).folder_prefix().is_some() {
            continue;
        }
        let Some(pp) = fm.project_path.as_deref().filter(|p| !p.is_empty()) else { continue };
        if hidden.contains(pp) || archived_only.contains(pp) {
            continue;
        }
        ensure(pp, &mut order, &mut projects);
    }
    // active plain terminal sessions take part in sorting
    for t in active_plain_terminals() {
        let Some(pp) = io::tstr(&t, "projectPath").map(String::from) else { continue };
        if hidden.contains(&pp) {
            continue;
        }
        ensure(&pp, &mut order, &mut projects);
        let id = t["sessionId"].clone();
        let list = projects.get_mut(&pp).unwrap();
        if list.iter().any(|s| s["sessionId"] == id) {
            continue;
        }
        let at = io::iso_ms(io::num(t.get("_openedAt")));
        let g = |k: &str| if io::truthy(t.get(k)) { t[k].clone() } else { Value::Null };
        list.push(json!({
            "sessionId": id, "summary": "Terminal", "firstPrompt": "", "projectPath": pp,
            "name": null, "starred": 0, "archived": 0, "messageCount": 0,
            "modified": at, "created": at, "type": "terminal",
            "projectId": g("projectId"), "trackId": g("trackId"), "formerTrackName": g("formerTrackName"),
        }));
    }
    let mut out: Vec<(f64, bool, Value)> = order
        .into_iter()
        .map(|pp| {
            let mut sessions = projects.remove(&pp).unwrap_or_default();
            sessions.sort_by(|a, b| date_ms(b.get("modified")).total_cmp(&date_ms(a.get("modified"))));
            let top = sessions.first().map(|s| date_ms(s.get("modified"))).unwrap_or(f64::NEG_INFINITY);
            let empty = sessions.is_empty();
            (top, empty, json!({ "folder": encode_project_path(&pp), "projectPath": pp, "sessions": sessions }))
        })
        .collect();
    out.sort_by(|a, b| match (a.1, b.1) {
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (true, true) => std::cmp::Ordering::Equal,
        _ => b.0.total_cmp(&a.0),
    });
    out.into_iter().map(|x| x.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encode() {
        assert_eq!(encode_project_path("C:\\Users\\me\\proj"), "C--Users-me-proj");
        let long = "a".repeat(250);
        let e = encode_project_path(&long);
        assert!(e.starts_with(&"a".repeat(200)));
        assert!(e.len() > 201);
    }
}
