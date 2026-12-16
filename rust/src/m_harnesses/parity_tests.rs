// Parity of the non-Claude agents with the Electron original, on synthetic data only.
//
// testdata/parity/full holds made-up agent homes (codex, gemini, opencode, amp, kiro,
// cursor, copilot, antigravity); expected.json is what the original's harness modules
// return on them (written by tools/harness-parity/dump.js). Each scenario runs in a
// child test process whose environment points every agent home into a temporary copy
// of that data, PATH cut down to the system folder, so nothing outside it is read and
// no agent CLI can start (Amp's CLI is a fixture script that prints fixture files).
use super::{io, Harness, Sess};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

// 2026-11-30T12:00:00.0006Z, as dump.js sets it: 0.6 ms past the second, which
// Node's stat.mtime rounds up and new Date(stat.mtimeMs) does not
const FIXED_MTIME_NS: u64 = 1_796_040_000_000_600_000;

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join("m_harnesses").join("testdata").join("parity")
}
fn expected() -> Value {
    serde_json::from_str(&std::fs::read_to_string(data_dir().join("expected.json")).unwrap()).unwrap()
}

// ---------- materializing the test data (as dump.js does) ----------

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap().flatten() {
        let (s, t) = (e.path(), dst.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_tree(&s, &t);
        } else {
            std::fs::copy(&s, &t).unwrap();
        }
    }
}
fn build_dbs(dir: &Path) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let f = e.path();
        if e.file_type().unwrap().is_dir() {
            build_dbs(&f);
            continue;
        }
        let name = f.to_string_lossy().into_owned();
        if let Some(db) = name.strip_suffix(".sql") {
            let c = rusqlite::Connection::open(db).unwrap();
            c.execute_batch(&std::fs::read_to_string(&f).unwrap()).unwrap();
            drop(c);
            std::fs::remove_file(&f).unwrap();
        }
    }
}
fn set_mtime(p: &Path) {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(FIXED_MTIME_NS);
    let mut o = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES, and FILE_FLAG_BACKUP_SEMANTICS so a directory opens too
        o.access_mode(0x100).custom_flags(0x0200_0000);
    }
    #[cfg(not(windows))]
    o.write(!p.is_dir()).read(p.is_dir());
    let f = o.open(p).unwrap();
    f.set_modified(t).unwrap();
}
fn set_mtimes(dir: &Path) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let f = e.path();
        if e.file_type().unwrap().is_dir() {
            set_mtimes(&f);
        }
        set_mtime(&f);
    }
}
pub(crate) fn materialize(scenario: &str, root: &Path) {
    for d in ["home", "appdata", "local"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    if scenario != "empty" {
        copy_tree(&data_dir().join("full"), root);
        build_dbs(root);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let sh = root.join("amp").join("bin").join("amp");
            std::fs::write(&sh, "#!/bin/sh\nd=$(dirname \"$0\")\ncase \"$2\" in\n list) cat \"$d/threads.json\";;\n export) cat \"$d/export-$3.json\" 2>/dev/null || exit 1;;\n markdown) cat \"$d/md-$3.md\" 2>/dev/null || exit 1;;\n *) exit 1;;\nesac\n").unwrap();
            std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    set_mtimes(root);
}

/// The environment of a child run: every agent home inside `root`, nothing else inherited.
pub(crate) fn child_env(root: &Path) -> Vec<(String, String)> {
    let p = |s: &str| root.join(s).to_string_lossy().into_owned();
    let mut env: Vec<(String, String)> = vec![];
    for k in ["SystemRoot", "SYSTEMROOT", "windir", "ComSpec", "TEMP", "TMP"] {
        if let Ok(v) = std::env::var(k) {
            env.push((k.into(), v));
        }
    }
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let path = if cfg!(windows) { format!("{sys}\\System32") } else { "/usr/bin:/bin".into() };
    for (k, v) in [
        ("PATH", path),
        ("HOME", p("home")),
        ("USERPROFILE", p("home")),
        ("RELAY_TEST_HOME", p("home")),
        ("APPDATA", p("appdata")),
        ("LOCALAPPDATA", p("local")),
        ("CODEX_HOME", p("codex")),
        ("GEMINI_CLI_HOME", p("gemini")),
        ("XDG_DATA_HOME", p("xdg")),
        ("XDG_CONFIG_HOME", String::new()),
        ("XDG_CACHE_HOME", String::new()),
        ("OPENCODE_DB", String::new()),
        ("AMP_HOME", p("amp")),
        ("CURSOR_CONFIG_DIR", p("cursor")),
        ("CURSOR_DATA_DIR", p("cursor")),
        ("COPILOT_HOME", p("copilot")),
        ("RELAY_AGY_HOME", p("agy")),
        ("RELAY_RUST_DATA_DIR", p("data")),
        ("RELAY_DATA_DIR", p("no-electron")),
        ("RELAY_CLAUDE_HOME", p("claude")),
        ("RELAY_CLAUDE_PROJECTS_DIR", p("claude/projects")),
    ] {
        env.push((k.into(), v));
    }
    env
}

/// Run one ignored test of this binary in a child process with the synthetic environment.
pub(crate) fn run_child(test: &str, scenario: &str, root: &Path, out: &Path) {
    let exe = std::env::current_exe().unwrap();
    let st = std::process::Command::new(exe)
        .args([test, "--exact", "--ignored", "--test-threads=1", "--nocapture"])
        .env_clear()
        .envs(child_env(root))
        .env("RELAY_PARITY_ROOT", root)
        .env("RELAY_PARITY_SCENARIO", scenario)
        .env("RELAY_PARITY_OUT", out)
        .output()
        .unwrap();
    assert!(st.status.success(), "child {test} failed:\n{}\n{}", String::from_utf8_lossy(&st.stdout), String::from_utf8_lossy(&st.stderr));
}

// ---------- the dump (as dump.js does) ----------

pub(crate) fn sess_json(s: &Sess) -> Value {
    json!({
        "sessionId": s.session_id, "folder": s.folder, "projectPath": s.project_path, "runtime": s.runtime,
        "sessionFile": s.session_file, "summary": s.summary, "firstPrompt": s.first_prompt,
        "created": s.created, "modified": s.modified, "fileMtime": s.file_mtime,
        "messageCount": s.message_count, "textContent": s.text_content,
        "slug": s.slug, "customTitle": s.custom_title, "aiTitle": s.ai_title,
    })
}

fn opt_num(x: Option<f64>) -> Value {
    x.map(io::jnum).unwrap_or(Value::Null)
}

fn dump(cases: &Value) -> Value {
    let mut out = Map::new();
    for id in cases["ids"].as_array().unwrap() {
        let id = id.as_str().unwrap();
        let h: &dyn Harness = super::find(id).unwrap();
        let info = super::info(id).unwrap();
        let mut hm = Map::new();
        hm.insert(
            "info".into(),
            json!({
                "id": info["id"], "label": info["label"], "binary": info["binary"], "folderPrefix": info["folderPrefix"],
                "groupsByProject": info["groupsByProject"], "hasLaunchMatcher": info["hasLaunchMatcher"],
                "launchBinary": info["launchBinary"], "sessionsRoot": info["sessionsRoot"], "titleIndexPath": info["titleIndexPath"],
            }),
        );
        hm.insert("available".into(), json!(h.available()));
        let prefix = h.folder_prefix().unwrap();
        let mut keys = h.list_folders();
        keys.sort();
        let folders: Vec<Value> = keys
            .iter()
            .map(|key| {
                let dir = h.folder_path(&key[prefix.len()..]);
                let project = h.derive_project_path(&dir);
                let mut ts = h.list_transcripts(&dir);
                ts.sort();
                let transcripts: Vec<Value> = ts
                    .iter()
                    .map(|t| {
                        let viewer = match h.read_entries(t) {
                            Ok(e) => Value::Array(h.to_viewer_entries(e)),
                            Err(e) => json!({ "thrown": e }),
                        };
                        let records = match &viewer {
                            Value::Array(a) => Value::Array(a.iter().filter_map(crate::m_transcript::slim).collect()),
                            o => o.clone(),
                        };
                        json!({
                            "path": t, "id": h.session_id_from_path(t),
                            "stat": io::stat_of(t).map(|s| json!({ "mtimeMs": io::jnum(s.mtime_ms), "size": s.size })),
                            "row": h.read_session_file(t, key, project.as_deref(), None).map(|s| sess_json(&s)),
                            "viewer": viewer, "records": records,
                            "signals": h.read_launch_signals(t),
                        })
                    })
                    .collect();
                json!({ "key": key, "dir": dir.to_string_lossy(), "project": project,
                    "folderMtime": opt_num(io::folder_mtime(&dir)), "transcripts": transcripts })
            })
            .collect();
        hm.insert("folders".into(), Value::Array(folders));
        let titles = match h.read_session_titles() {
            Some(Some(m)) => {
                let mut ks: Vec<_> = m.into_iter().collect();
                ks.sort_by(|a, b| a.0.cmp(&b.0));
                Value::Object(ks.into_iter().map(|(k, v)| (k, json!(v))).collect())
            }
            _ => Value::Null,
        };
        hm.insert("titles".into(), titles);
        hm.insert("models".into(), json!(h.read_model_catalog()));
        hm.insert("transcriptPath".into(), cases["rows"].as_array().unwrap().iter().map(|r| json!(h.transcript_path(r))).collect());
        hm.insert(
            "watch".into(),
            cases["watch"].as_array().unwrap().iter().map(|p| {
                let parts: Vec<String> = serde_json::from_value(p.clone()).unwrap();
                json!(h.folder_for_watch_path(&parts))
            }).collect(),
        );
        hm.insert("launch".into(), cases["launch"].as_array().unwrap().iter().map(|c| super::build_launch_args(id, c).unwrap()).collect());
        hm.insert(
            "needsId".into(),
            cases["needsId"].as_array().unwrap().iter().map(|c| json!(h.needs_id_detection(c[0].as_bool().unwrap(), &c[1]))).collect(),
        );
        hm.insert("titleState".into(), cases["titles"].as_array().unwrap().iter().map(|t| json!(h.parse_title_state(t.as_str().unwrap()))).collect());
        hm.insert("notify".into(), cases["notes"].as_array().unwrap().iter().map(|t| json!(h.classify_notification(t.as_str().unwrap()))).collect());
        hm.insert(
            "matches".into(),
            if h.has_launch_matcher() { cases["matches"].as_array().unwrap().iter().map(|c| json!(h.matches_launch(&c[0], &c[1]))).collect() } else { Value::Null },
        );
        hm.insert("launchEnv".into(), h.launch_env("1234-abcd_XYZ.9").unwrap_or(Value::Null));
        out.insert(id.into(), Value::Object(hm));
    }
    Value::Object(out)
}

/// Paths inside the temporary root become <ROOT>; a file's own birth time becomes <BIRTH>.
pub(crate) fn normalize(v: Value, root: &Path) -> Value {
    type Births = std::collections::HashMap<String, &'static str>;
    fn births(d: &Path, out: &mut Vec<f64>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                births(&e.path(), out);
            } else if let Some(s) = io::fs_stat(&e.path()) {
                out.push(s.birth_ms);
            }
        }
    }
    let mut ms = vec![];
    births(root, &mut ms);
    // when the two agree the value says nothing about which was used: <BIRTH-ANY>
    let both: Vec<(String, String)> = ms.iter().map(|m| (io::iso_ms(*m), io::iso_ms(m.round()))).collect();
    let mut b = Births::new();
    for (t, r) in &both {
        if t != r {
            b.insert(t.clone(), "<BIRTH-TRUNC>");
        }
    }
    for (t, r) in &both {
        if t == r {
            b.insert(t.clone(), "<BIRTH-ANY>");
        }
    }
    for (t, r) in &both {
        if t != r {
            b.insert(r.clone(), "<BIRTH>");
        }
    }
    let r = root.to_string_lossy().into_owned();
    let fwd = r.replace('\\', "/");
    fn walk(v: Value, r: &str, fwd: &str, b: &Births) -> Value {
        match v {
            Value::String(s) => {
                let s = s.replace(r, "<ROOT>").replace(fwd, "<ROOT>");
                Value::String(b.get(&s).map(|x| x.to_string()).unwrap_or(s))
            }
            Value::Array(a) => Value::Array(a.into_iter().map(|x| walk(x, r, fwd, b)).collect()),
            Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, walk(x, r, fwd, b))).collect()),
            x => x,
        }
    }
    walk(v, &r, &fwd, &b)
}

/// Differences between two JSON values, as "path: expected != actual" lines.
pub(crate) fn diff(path: &str, want: &Value, got: &Value, out: &mut Vec<String>) {
    match (want, got) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, x) in a {
                diff(&format!("{path}.{k}"), x, b.get(k).unwrap_or(&Value::Null), out);
            }
            for (k, y) in b {
                if !a.contains_key(k) && !y.is_null() {
                    out.push(format!("{path}.{k}: (absent) != {y}"));
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                diff(&format!("{path}[{i}]"), x, y, out);
            }
        }
        (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => {}
        // birth times of files copied within the same millisecond collide, so which label a
        // value gets is not reliable: any birth-time label matches any other (the rounding
        // itself is checked through fileMtime and in io::tests)
        (Value::String(a), Value::String(b)) if a.starts_with("<BIRTH") && b.starts_with("<BIRTH") => {}
        (a, b) if a == b => {}
        (a, b) => {
            let cut = |v: &Value| { let s = v.to_string(); if s.len() > 300 { format!("{}…", &s[..s.char_indices().nth(300).map(|x| x.0).unwrap_or(s.len())]) } else { s } };
            out.push(format!("{path}: {} != {}", cut(a), cut(b)));
        }
    }
}

#[test]
#[ignore]
fn child() {
    // only ever runs inside run_child's environment
    let (Ok(root), Ok(out)) = (std::env::var("RELAY_PARITY_ROOT"), std::env::var("RELAY_PARITY_OUT")) else { return };
    let root = PathBuf::from(root);
    let v = json!({ "scenario": std::env::var("RELAY_PARITY_SCENARIO").unwrap(), "harnesses": dump(&expected()["cases"]) });
    std::fs::write(out, serde_json::to_string(&normalize(v, &root)).unwrap()).unwrap();
}

#[test]
fn harnesses_match_the_electron_original() {
    let exp = expected();
    let mut problems = vec![];
    for scenario in ["empty", "full"] {
        let root = std::env::temp_dir().join(format!("relay-parity-rs-{}", uuid::Uuid::new_v4().simple()));
        materialize(scenario, &root);
        let out = root.with_extension("json");
        run_child("m_harnesses::parity_tests::child", scenario, &root, &out);
        let got: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&out);
        diff(scenario, &exp[scenario], &got, &mut problems);
    }
    if !problems.is_empty() {
        let n = problems.len();
        problems.truncate(80);
        panic!("{n} differences from the Electron original:\n{}", problems.join("\n"));
    }
}

// ---------- end to end: index every agent, then search and open the chat ----------

/// Words that occur in one agent's transcript text only.
const SEARCH_WORDS: [(&str, &str); 8] = [
    ("codex", "conversions"),
    ("gemini", "login"),
    ("opencode", "dark"),
    ("amp", "flaky"),
    ("kiro", "seconds"),
    ("cursor", "search"),
    ("copilot", "checkout"),
    ("antigravity", "compact"),
];

#[test]
#[ignore]
fn child_index() {
    let (Ok(root), Ok(out)) = (std::env::var("RELAY_PARITY_ROOT"), std::env::var("RELAY_PARITY_OUT")) else { return };
    crate::m_db::init();
    crate::m_db::set_setting("global", &json!({ "disabledHarnesses": [] }));
    crate::m_sessions::cache::index_folders(None, true, &mut |_| {}).unwrap();
    let exp = expected();
    let mut rows = Map::new();
    let mut chats = Map::new();
    for (id, h) in exp["full"]["harnesses"].as_object().unwrap() {
        for f in h["folders"].as_array().unwrap() {
            for t in f["transcripts"].as_array().unwrap() {
                let Some(sid) = t["row"]["sessionId"].as_str() else { continue };
                let row = crate::m_sessions::cached_session(sid).map(|r| {
                    json!({ "runtime": r["runtime"], "folder": r["folder"], "projectPath": r["projectPath"], "summary": r["summary"],
                        "created": r["created"], "modified": r["modified"], "messageCount": r["messageCount"], "aiTitle": r["aiTitle"],
                        "sessionFile": r["sessionFile"] })
                });
                rows.insert(sid.into(), json!(row));
                chats.insert(sid.into(), crate::m_transcript::cl_transcript(&json!(sid), &json!(0)));
                let _ = id;
            }
        }
    }
    let mut search = Map::new();
    for (_, w) in SEARCH_WORDS {
        let r = crate::m_sessions::handle("search", &crate::util::Args(vec![json!("session"), json!(w), json!(false)])).unwrap().unwrap();
        let mut ids: Vec<String> = r.as_array().unwrap().iter().filter_map(|x| x["id"].as_str().map(String::from)).collect();
        ids.sort();
        search.insert(w.into(), json!(ids));
    }
    let v = json!({ "rows": rows, "chats": chats, "search": search });
    std::fs::write(out, serde_json::to_string(&normalize(v, Path::new(&root))).unwrap()).unwrap();
}

/// What the original's session cache would hold: every readable session of a folder it
/// indexes (a groupsByProject folder needs a project), with Codex's external titles as aiTitle;
/// the chat gets the slimmed records; search finds a session by its text.
#[test]
fn index_search_and_chat_match_the_electron_original() {
    let exp = expected();
    let root = std::env::temp_dir().join(format!("relay-parity-idx-{}", uuid::Uuid::new_v4().simple()));
    materialize("full", &root);
    let out = root.with_extension("json");
    run_child("m_harnesses::parity_tests::child_index", "full", &root, &out);
    let got: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_file(&out);

    let mut want_rows = Map::new();
    let mut want_chats = Map::new();
    let mut want_search: std::collections::BTreeMap<&str, Vec<String>> = SEARCH_WORDS.iter().map(|(_, w)| (*w, vec![])).collect();
    for (id, h) in exp["full"]["harnesses"].as_object().unwrap() {
        for f in h["folders"].as_array().unwrap() {
            let indexed = !h["info"]["groupsByProject"].as_bool().unwrap() || !f["project"].is_null();
            for t in f["transcripts"].as_array().unwrap() {
                let r = &t["row"];
                let Some(sid) = r["sessionId"].as_str() else { continue };
                if !indexed {
                    want_rows.insert(sid.into(), Value::Null);
                    want_chats.insert(sid.into(), json!({ "missing": true }));
                    continue;
                }
                let ai = if h["titles"].is_object() { h["titles"].get(sid).cloned().unwrap_or(Value::Null) } else { r["aiTitle"].clone() };
                want_rows.insert(sid.into(), json!({ "runtime": r["runtime"], "folder": r["folder"], "projectPath": r["projectPath"], "summary": r["summary"],
                    "created": r["created"], "modified": r["modified"], "messageCount": r["messageCount"], "aiTitle": ai, "sessionFile": r["sessionFile"] }));
                let recs = t["records"].as_array().unwrap();
                want_chats.insert(sid.into(), json!({ "offset": recs.len(), "records": recs, "fresh": true, "runtime": id }));
                let text = format!("{} {} {}", r["summary"].as_str().unwrap_or(""), ai.as_str().unwrap_or(""), r["textContent"].as_str().unwrap_or("")).to_lowercase();
                for (_, w) in SEARCH_WORDS {
                    if text.split(|c: char| !c.is_alphanumeric()).any(|x| x == w) {
                        want_search.get_mut(w).unwrap().push(sid.into());
                    }
                }
            }
        }
    }
    for v in want_search.values_mut() {
        v.sort();
    }
    let want = json!({ "rows": want_rows, "chats": want_chats, "search": want_search });
    let indexed = got["rows"].as_object().unwrap().values().filter(|r| !r.is_null()).count();
    let chats = got["chats"].as_object().unwrap().values().filter(|c| c["records"].as_array().map(|a| !a.is_empty()).unwrap_or(false)).count();
    eprintln!("[parity] {indexed} sessions indexed, {chats} chats with records");
    assert!(indexed >= 20 && chats >= 15, "the index pass found too little: {indexed} rows, {chats} chats");
    let mut problems = vec![];
    diff("index", &want, &got, &mut problems);
    for (id, w) in SEARCH_WORDS {
        assert!(!want["search"][w].as_array().unwrap().is_empty(), "search word {w} finds no {id} session in the fixture");
    }
    if !problems.is_empty() {
        let n = problems.len();
        problems.truncate(80);
        panic!("{n} differences from the Electron original:\n{}", problems.join("\n"));
    }
}
