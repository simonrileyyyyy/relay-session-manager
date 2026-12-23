// Tests on synthetic data only: every agent's home is pointed at a temporary folder
// before anything reads it, and the database is a fresh one in that folder.
use super::*;
use crate::m_harnesses::Harness;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Once;

static INIT: Once = Once::new();
static mut ROOT: Option<PathBuf> = None;

pub(crate) fn setup() -> PathBuf {
    INIT.call_once(|| {
        let root = std::env::temp_dir().join(format!("relay-sessions-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("claude").join("projects")).unwrap();
        let set = |k: &str, v: PathBuf| unsafe { std::env::set_var(k, v) };
        set("RELAY_RUST_DATA_DIR", root.join("data"));
        set("RELAY_DATA_DIR", root.join("no-electron"));
        set("RELAY_CLAUDE_HOME", root.join("claude"));
        set("RELAY_CLAUDE_PROJECTS_DIR", root.join("claude").join("projects"));
        set("CODEX_HOME", root.join("codex"));
        set("GEMINI_CLI_HOME", root.join("gemini"));
        set("XDG_DATA_HOME", root.join("xdg"));
        set("OPENCODE_DB", root.join("none").join("opencode.db"));
        set("LOCALAPPDATA", root.join("local"));
        set("APPDATA", root.join("appdata"));
        set("CURSOR_CONFIG_DIR", root.join("cursor"));
        set("CURSOR_DATA_DIR", root.join("cursor"));
        set("COPILOT_HOME", root.join("copilot"));
        set("RELAY_AGY_HOME", root.join("agy"));
        set("AMP_HOME", root.join("amp"));
        crate::m_db::init();
        // only the two agents under test are scanned
        crate::m_db::set_setting("global", &json!({ "disabledHarnesses": ["gemini", "opencode", "amp", "kiro", "cursor", "copilot", "antigravity"] }));
        unsafe { ROOT = Some(root) };
    });
    #[allow(static_mut_refs)]
    unsafe {
        ROOT.clone().unwrap()
    }
}

fn line(v: Value) -> String {
    format!("{}\n", v)
}
fn user(uuid: &str, parent: Option<&str>, text: &str, cwd: &str, ts: &str) -> String {
    line(json!({ "type": "user", "uuid": uuid, "parentUuid": parent, "cwd": cwd, "timestamp": ts, "message": { "role": "user", "content": text } }))
}
fn assistant(uuid: &str, parent: &str, text: &str, ts: &str) -> String {
    line(json!({ "type": "assistant", "uuid": uuid, "parentUuid": parent, "timestamp": ts,
        "message": { "role": "assistant", "model": "claude-x", "content": [{ "type": "text", "text": text }], "usage": { "input_tokens": 5, "cache_read_input_tokens": 7 } } }))
}
fn append(p: &std::path::Path, s: &str) {
    std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap().write_all(s.as_bytes()).unwrap();
}

#[test]
fn index_resume_and_projects() {
    let root = setup();
    let folder = "C--synthetic-index";
    let dir = root.join("claude").join("projects").join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let f = dir.join(format!("{id}.jsonl"));
    append(&f, &user("u1", None, "Hello synthetic world", "C:\\synthetic\\index", "2026-01-01T00:00:00.000Z"));
    append(&f, &assistant("a1", "u1", "Hi there", "2026-01-01T00:00:01.000Z"));
    let r = cache::index_folders(Some(vec![folder.into()]), false, &mut |_| {}).unwrap();
    assert_eq!(r.count, 1);
    let row = cached_session(&id).expect("indexed");
    assert_eq!(row["summary"], json!("Hello synthetic world"));
    assert_eq!(row["messageCount"], json!(2));
    let size1 = std::fs::metadata(&f).unwrap().len() as i64;
    assert_eq!(row["indexedBytes"], json!(size1));

    // an append resumes from indexedBytes and gives the same result as a full read
    std::thread::sleep(std::time::Duration::from_millis(20));
    append(&f, &user("u2", Some("a1"), "Second question", "C:\\synthetic\\index", "2026-01-01T00:00:02.000Z"));
    let prev = cached_session(&id).unwrap();
    let resumed = harnesses::claude::read_claude_file(&f.to_string_lossy(), folder, Some("C:\\synthetic\\index"), Some(&prev)).unwrap();
    let full = harnesses::claude::read_claude_file(&f.to_string_lossy(), folder, Some("C:\\synthetic\\index"), None).unwrap();
    assert_eq!(resumed.message_count, 3);
    assert_eq!(resumed.message_count, full.message_count);
    assert_eq!(resumed.text_content, full.text_content);
    assert_eq!(resumed.last_timestamp, full.last_timestamp);
    cache::index_folders(Some(vec![folder.into()]), false, &mut |_| {}).unwrap();
    assert_eq!(cached_session(&id).unwrap()["messageCount"], json!(3));

    let projects = cache::build_projects(false);
    let p = projects.iter().find(|p| p["projectPath"] == json!("C:\\synthetic\\index")).expect("project listed");
    assert_eq!(p["folder"], json!("C--synthetic-index"));
    let s = &p["sessions"][0];
    assert_eq!(s["sessionId"], json!(id));
    assert_eq!(s["runtime"], json!("claude"));
    assert_eq!(s["starred"], json!(0));
    assert_eq!(s["name"], Value::Null);

    // search, rename, star, archive
    let a = |v: Vec<Value>| Args(v);
    let hits = handle("search", &a(vec![json!("session"), json!("synthetic world"), json!(false)])).unwrap().unwrap();
    assert!(hits.as_array().unwrap().iter().any(|h| h["id"] == json!(id)));
    let ids = handle("search-session-ids", &a(vec![json!("Second question"), json!([id.clone()])])).unwrap().unwrap();
    assert_eq!(ids, json!([id.clone()]));
    assert_eq!(handle("rename-session", &a(vec![json!(id), json!("My name")])).unwrap().unwrap(), json!({ "name": "My name" }));
    assert_eq!(handle("toggle-star", &a(vec![json!(id)])).unwrap().unwrap(), json!({ "starred": 1 }));
    assert_eq!(handle("archive-session", &a(vec![json!(id), json!(true)])).unwrap().unwrap(), json!({ "archived": 1 }));
    let projects = cache::build_projects(false);
    assert!(projects.iter().find(|p| p["projectPath"] == json!("C:\\synthetic\\index")).is_none(), "all archived: no phantom project");
    let last = handle("get-session-last-message", &a(vec![json!(id)])).unwrap().unwrap();
    assert_eq!(last, json!({ "text": "Hi there", "truncated": false }));

    // a removed transcript leaves the cache (while the folder still has a transcript to
    // read its project from: like the JS, an emptied Claude folder is left as it was)
    append(&dir.join(format!("{}.jsonl", uuid::Uuid::new_v4())), &user("k1", None, "keeper", "C:\\synthetic\\index", "2026-01-01T00:00:00.000Z"));
    std::fs::remove_file(&f).unwrap();
    cache::index_folders(Some(vec![folder.into()]), false, &mut |_| {}).unwrap();
    assert!(cached_session(&id).is_none());
}

#[test]
fn codex_rollouts_plain_and_zst() {
    let root = setup();
    let day = root.join("codex").join("sessions").join("2026").join("03").join("04");
    std::fs::create_dir_all(&day).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let body = [
        json!({ "timestamp": "2026-03-04T10:00:00Z", "type": "session_meta", "payload": { "cwd": "C:\\synthetic\\codex", "originator": "relay_x" } }),
        json!({ "timestamp": "2026-03-04T10:00:01Z", "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "<environment_context>x</environment_context>" }] } }),
        json!({ "timestamp": "2026-03-04T10:00:02Z", "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Fix the bug" }] } }),
        json!({ "timestamp": "2026-03-04T10:00:03Z", "type": "response_item", "payload": { "type": "function_call", "name": "shell", "arguments": "{\"cmd\":\"ls\"}", "call_id": "c1" } }),
        json!({ "timestamp": "2026-03-04T10:00:04Z", "type": "response_item", "payload": { "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "Done" }] } }),
    ]
    .iter()
    .map(|v| format!("{v}\n"))
    .collect::<String>();
    let plain = day.join(format!("rollout-2026-03-04T10-00-00-{id}.jsonl"));
    std::fs::write(&plain, &body).unwrap();
    let h = harnesses::get("codex");
    let s = h.read_session_file(&plain.to_string_lossy(), "codex/2026/03/04", None, None).unwrap();
    assert_eq!(s.session_id, id);
    assert_eq!(s.summary, "Fix the bug");
    assert_eq!(s.message_count, 2);
    assert_eq!(s.project_path.as_deref(), Some("C:\\synthetic\\codex"));
    assert_eq!(s.modified, "2026-03-04T10:00:04Z");

    let id2 = uuid::Uuid::new_v4().to_string();
    let zst = day.join(format!("rollout-2026-03-04T11-00-00-{id2}.jsonl.zst"));
    std::fs::write(&zst, zstd::encode_all(body.as_bytes(), 3).unwrap()).unwrap();
    let s2 = h.read_session_file(&zst.to_string_lossy(), "codex/2026/03/04", None, None).unwrap();
    assert_eq!(s2.session_id, id2);
    assert_eq!(s2.text_content, s.text_content);
    let entries = h.to_viewer_entries(h.read_entries(&zst.to_string_lossy()).unwrap());
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1]["message"]["content"][0]["type"], json!("tool_use"));
    assert_eq!(entries[1]["timestamp"], json!("2026-03-04T10:00:03Z"));
    assert!(h.list_folders().contains(&"codex/2026/03/04".to_string()));
    assert_eq!(h.list_transcripts(&day).len(), 2);
    let sig = h.read_launch_signals(&plain.to_string_lossy()).unwrap();
    assert!(h.matches_launch(&sig, &json!({ "tag": "relay_x", "spawnedAt": 0 })));
}

#[test]
fn launch_args() {
    let a = harnesses::build_launch_args("claude", &json!({ "sessionId": "abc", "isNew": true, "options": { "addDirs": "a, b", "model": "opus", "effort": "high", "worktree": true, "worktreeName": "w", "initialPrompt": "hi" } })).unwrap();
    assert_eq!(a, json!(["--add-dir", "a", "--add-dir", "b", "--session-id", "abc", "--model", "opus", "--effort", "high", "--worktree", "w", "hi"]));
    let a = harnesses::build_launch_args("claude", &json!({ "sessionId": "abc", "isNew": false, "options": { "worktree": true, "dangerouslySkipPermissions": true, "permissionMode": "plan" } })).unwrap();
    assert_eq!(a, json!(["--resume", "abc", "--dangerously-skip-permissions"]));
    let a = harnesses::build_launch_args("codex", &json!({ "sessionId": "x", "isNew": false, "options": { "codexSandbox": "workspace-write", "codexEffort": "high", "addDirs": "d" } })).unwrap();
    assert_eq!(a[0], json!("resume"));
    assert_eq!(a[1], json!("x"));
    assert!(a.as_array().unwrap().contains(&json!("model_reasoning_effort=\"high\"")));
    assert!(a.as_array().unwrap().contains(&json!("--add-dir")));
    assert_eq!(harnesses::build_launch_args("copilot", &json!({ "sessionId": "s", "options": null })).unwrap(), json!(["--session-id", "s"]));
    assert!(harnesses::build_launch_args("nope", &json!({})).is_none());
    assert_eq!(harnesses::info("claude").unwrap()["launchBinary"], json!("claude"));
}

#[test]
fn last_message_preview() {
    let e = vec![
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "first" }] } }),
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use" }] } }),
    ];
    assert_eq!(last_assistant_message(&e, 4000), ("first".into(), false));
    let long = vec![json!({ "type": "assistant", "message": { "content": "abcdef " } })];
    assert_eq!(last_assistant_message(&long, 3), ("abc".into(), true));
}

#[test]
fn trash_synthetic_sessions() {
    let root = setup();
    let dir = root.join("claude").join("projects").join("C--synthetic-trash");
    std::fs::create_dir_all(&dir).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let f = dir.join(format!("{id}.jsonl"));
    std::fs::write(&f, user("u1", None, "to be trashed", "C:\\synthetic\\trash", "2026-01-01T00:00:00Z")).unwrap();
    let r = handle("cl-trash-sessions", &Args(vec![json!([id.clone(), "..\\escape"])])).unwrap().unwrap();
    assert_eq!(r, json!({ "trashed": 1 }));
    assert!(!f.exists());
    let r = handle("cl-trash-sessions", &Args(vec![json!(["../x", "a/b", ""])])).unwrap().unwrap();
    assert_eq!(r, json!({ "error": "no sessions" }));
}

// ---------- transcripts ----------

fn tx(id: &str, off: Value) -> Value {
    crate::m_transcript::cl_transcript(&json!(id), &off)
}

/// A moved chat belongs to the new project, also when that one has no other chats, and can be moved back.
#[test]
fn moving_a_session() {
    let root = setup();
    let projects = root.join("claude").join("projects");
    let work = root.join("work");
    let (a, b) = (work.join("one"), work.join("two"));
    for d in [&a, &b] { std::fs::create_dir_all(d).unwrap(); }
    let (a, b) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
    let (fa, fb) = (super::cache::encode_project_path(&a), super::cache::encode_project_path(&b));
    std::fs::create_dir_all(projects.join(&fa)).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let stay = uuid::Uuid::new_v4().to_string();
    for i in [&id, &stay] { append(&projects.join(&fa).join(format!("{i}.jsonl")), &user("u1", None, "movable", &a, "2026-01-01T00:00:00Z")); }
    std::fs::create_dir_all(projects.join(&fa).join(&id).join("subagents")).unwrap();
    super::refresh_folder(&fa, true);
    let of = |i: &str| super::cached_session(i).and_then(|s| s["projectPath"].as_str().map(String::from));
    let go = |i: &str, d: &str| handle("move-session", &Args(vec![json!(i), json!(d)])).unwrap().unwrap();
    assert_eq!(of(&id).as_deref(), Some(a.as_str()));
    assert_eq!(go(&id, &b), json!({ "ok": true }));
    assert!(projects.join(&fb).join(&id).join("subagents").is_dir() && !projects.join(&fa).join(format!("{id}.jsonl")).exists());
    super::refresh_folder(&fb, true);
    assert_eq!((of(&id).as_deref(), of(&stay).as_deref()), (Some(b.as_str()), Some(a.as_str())));
    // it goes on in the new folder, next to one that was always there
    append(&projects.join(&fb).join(format!("{id}.jsonl")), &user("u2", Some("u1"), "more", &b, "2026-01-01T00:00:02Z"));
    append(&projects.join(&fb).join("zz-first.jsonl"), &user("u1", None, "native", &b, "2026-01-01T00:00:00Z"));
    super::refresh_folder(&fb, true);
    assert_eq!(of(&id).as_deref(), Some(b.as_str()));
    assert_eq!(go(&id, &a), json!({ "ok": true }));
    assert_eq!(of(&id).as_deref(), Some(a.as_str()));
    assert_eq!(go("not-there", &b), json!({ "none": true }));
    assert!(go(&id, &work.join("gone").to_string_lossy())["error"].is_string() && go("..\\x", &b)["error"].is_string());
}

/// The first message was cancelled and another one sent: only that one is left. With an answer in between it stays.
#[test]
fn a_cancelled_first_message_is_gone() {
    let root = setup();
    let dir = root.join("claude").join("projects").join("C--synthetic-cancel");
    std::fs::create_dir_all(&dir).unwrap();
    for (answered, left) in [(false, 1), (true, 3)] {
        let id = uuid::Uuid::new_v4().to_string();
        let f = dir.join(format!("{id}.jsonl"));
        append(&f, &user("u1", None, "cancelled", "C:\\x", "2026-01-01T00:00:00Z"));
        if answered { append(&f, &assistant("a1", "u1", "yes", "2026-01-01T00:00:01Z")); }
        let at = tx(&id, json!(0))["offset"].clone();
        append(&f, &user("u2", None, "sent", "C:\\x", "2026-01-01T00:00:02Z"));
        assert_eq!(tx(&id, at)["reset"], json!(true));
        let r = tx(&id, json!(0));
        assert_eq!(r["records"].as_array().unwrap().len(), left, "{r}");
    }
}

#[test]
fn transcript_offsets_are_file_bytes() {
    let root = setup();
    let dir = root.join("claude").join("projects").join("C--synthetic-tx");
    std::fs::create_dir_all(&dir).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let f = dir.join(format!("{id}.jsonl"));
    // non-ASCII text so byte and character counts differ
    append(&f, &user("u1", None, "héllo — ünïcode 😀", "C:\\x", "2026-01-01T00:00:00Z"));
    append(&f, &assistant("a1", "u1", "réponse", "2026-01-01T00:00:01Z"));
    let size = std::fs::metadata(&f).unwrap().len();
    let r = tx(&id, json!(0));
    assert_eq!(r["fresh"], json!(true));
    assert_eq!(r["records"].as_array().unwrap().len(), 2);
    assert_eq!(r["offset"], json!(size));
    assert_eq!(r["records"][1]["ctx"], json!(12));
    // no new data: nothing comes back, and the offset stays at the end of the file
    for _ in 0..3 {
        let r = tx(&id, json!(size));
        assert_eq!(r["records"], json!([]));
        assert_eq!(r["offset"], json!(size));
    }
    // a partial line is not consumed until it is complete
    let next = user("u2", Some("a1"), "more ✓", "C:\\x", "2026-01-01T00:00:02Z");
    let (head, tail) = next.split_at(10);
    append(&f, head);
    let r = tx(&id, json!(size));
    assert_eq!(r["records"], json!([]));
    assert_eq!(r["offset"], json!(size));
    append(&f, tail);
    let size2 = std::fs::metadata(&f).unwrap().len();
    let r = tx(&id, json!(size));
    assert_eq!(r["records"].as_array().unwrap().len(), 1);
    assert_eq!(r["offset"], json!(size2));
    assert_eq!(tx(&id, json!(size2))["records"], json!([]));
    // a rewind (a prompt whose parent is an earlier message) resets the view
    append(&f, &user("u3", Some("u1"), "rewound", "C:\\x", "2026-01-01T00:00:03Z"));
    assert_eq!(tx(&id, json!(size2)), json!({ "reset": true }));
    let r = tx(&id, json!(0));
    let texts: Vec<String> = r["records"].as_array().unwrap().iter().filter_map(|x| x["parts"][0]["v"].as_str().map(String::from)).collect();
    assert_eq!(texts, vec!["héllo — ünïcode 😀".to_string(), "rewound".to_string()]);
    assert_eq!(r["offset"], json!(std::fs::metadata(&f).unwrap().len()));
    assert_eq!(tx("bad id!", json!(0)), json!({ "missing": true }));
}

#[test]
fn transcript_long_file_tail_window() {
    let root = setup();
    let dir = root.join("claude").join("projects").join("C--synthetic-long");
    std::fs::create_dir_all(&dir).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let f = dir.join(format!("{id}.jsonl"));
    let mut s = String::new();
    let filler = "é".repeat(4000);
    let mut parent = String::new();
    let mut i = 0;
    while s.len() < 10 * 1024 * 1024 {
        let u = format!("u{i}");
        s.push_str(&user(&u, if parent.is_empty() { None } else { Some(&parent) }, &format!("prompt {i} {filler}"), "C:\\x", "2026-01-01T00:00:00Z"));
        let a = format!("a{i}");
        s.push_str(&assistant(&a, &u, "ok", "2026-01-01T00:00:00Z"));
        parent = a;
        i += 1;
    }
    std::fs::write(&f, &s).unwrap();
    let size = s.len() as u64;
    let r = tx(&id, json!(0));
    assert_eq!(r["truncated"], json!(true));
    assert_eq!(r["offset"], json!(size));
    let start = r["start"].as_u64().unwrap();
    assert!(start > 0 && start < size);
    assert_eq!(s.as_bytes()[start as usize - 1], b'\n', "start is the beginning of a line");
    assert_eq!(tx(&id, json!(size))["records"], json!([]));
    assert_eq!(tx(&id, json!(size))["offset"], json!(size));
    // older history ends where the tail began, and starts on a line too
    let b = crate::m_transcript::cl_transcript_before(&json!(id), &json!(start));
    let bstart = b["start"].as_u64().unwrap();
    assert!(bstart < start);
    assert!(bstart == 0 || s.as_bytes()[bstart as usize - 1] == b'\n');
    assert!(!b["records"].as_array().unwrap().is_empty());
}

#[test]
fn session_changes_from_file_history() {
    let root = setup();
    let proj = root.join("work");
    std::fs::create_dir_all(&proj).unwrap();
    let edited = proj.join("a.txt");
    let created = proj.join("new.txt");
    std::fs::write(&edited, "one\ntwo-changed\nthree\n").unwrap();
    std::fs::write(&created, "fresh\n").unwrap();
    // the latest change comes first
    std::fs::File::options().write(true).open(&edited).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let hist = root.join("claude").join("file-history").join(&id);
    std::fs::create_dir_all(&hist).unwrap();
    std::fs::write(hist.join("bk1@v1"), "one\ntwo\nthree\n").unwrap();
    let dir = root.join("claude").join("projects").join("C--synthetic-changes");
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join(format!("{id}.jsonl"));
    let cwd = proj.to_string_lossy().into_owned();
    append(&f, &user("u1", None, "edit things", &cwd, "2026-01-01T00:00:00Z"));
    append(&f, &line(json!({ "type": "assistant", "uuid": "a1", "parentUuid": "u1", "message": { "role": "assistant", "content": [
        { "type": "tool_use", "id": "t1", "name": "Edit", "input": { "file_path": edited.to_string_lossy(), "old_string": "two", "new_string": "two-changed" } },
        { "type": "tool_use", "id": "t2", "name": "Write", "input": { "file_path": "new.txt", "content": "fresh\n" } } ] } })));
    append(&f, &line(json!({ "type": "user", "uuid": "r1", "parentUuid": "a1", "message": { "role": "user", "content": [
        { "type": "tool_result", "tool_use_id": "t2", "content": "File created successfully at new.txt" } ] } })));
    append(&f, &line(json!({ "type": "file-history-snapshot", "snapshot": { "trackedFileBackups": { edited.to_string_lossy(): { "backupFileName": "bk1@v1", "version": 1 } } } })));
    cache::index_folders(Some(vec!["C--synthetic-changes".into()]), false, &mut |_| {}).unwrap();
    let r = crate::m_transcript::session_changes(&id);
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{r}");
    assert_eq!(files[1]["rel"], json!("a.txt"));
    assert_eq!(files[1]["kind"], json!("edited"));
    assert_eq!(files[1]["added"], json!(1));
    assert_eq!(files[1]["removed"], json!(1));
    assert_eq!(files[0]["kind"], json!("new"));
    assert_eq!(r["last"]["n"], json!(2));
    let o = crate::m_transcript::handle("rl-change-original", &Args(vec![json!(id), json!(edited.to_string_lossy())])).unwrap().unwrap();
    assert_eq!(o, json!({ "text": "one\ntwo\nthree\n" }));
    let u = crate::m_transcript::handle("rl-change-undo", &Args(vec![json!(id), json!(edited.to_string_lossy())])).unwrap().unwrap();
    assert_eq!(u, json!({ "ok": true }));
    assert_eq!(std::fs::read_to_string(&edited).unwrap(), "one\ntwo\nthree\n");
}

#[test]
fn other_agent_transcript_by_record_count() {
    let root = setup();
    let day = root.join("codex").join("sessions").join("2026").join("05").join("06");
    std::fs::create_dir_all(&day).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let f = day.join(format!("rollout-2026-05-06T10-00-00-{id}.jsonl"));
    std::fs::write(&f, [
        json!({ "timestamp": "2026-05-06T10:00:00Z", "type": "session_meta", "payload": { "cwd": "C:\\synthetic\\other" } }),
        json!({ "timestamp": "2026-05-06T10:00:01Z", "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "hi codex" }] } }),
        json!({ "timestamp": "2026-05-06T10:00:02Z", "type": "response_item", "payload": { "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "hello" }] } }),
    ].iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    cache::index_folders(Some(vec!["codex/2026/05/06".into()]), false, &mut |_| {}).unwrap();
    let r = tx(&id, json!(0));
    assert_eq!(r["runtime"], json!("codex"));
    assert_eq!(r["offset"], json!(2));
    assert_eq!(r["fresh"], json!(true));
    let r = tx(&id, json!(2));
    assert_eq!(r["records"], json!([]));
    assert_eq!(tx(&id, json!(5)), json!({ "reset": true }));
    let e = handle("read-session-jsonl", &Args(vec![json!(id)])).unwrap().unwrap();
    assert_eq!(e["entries"].as_array().unwrap().len(), 2);
}
