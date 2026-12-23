// PTY layer tests: plain shells in a temp folder, never an agent CLI.
use super::*;
use std::time::Instant;

fn tmp_dir() -> String {
    let d = std::env::temp_dir().join(format!("rl-term-pty-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// A shell that runs `script` and exits.
fn run_cmd(script: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        (std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()), vec!["/C".into(), script.into()])
    } else {
        ("/bin/sh".into(), vec!["-c".into(), script.into()])
    }
}
/// An interactive shell.
fn interactive() -> (String, Vec<String>) {
    if cfg!(windows) {
        (std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()), vec![])
    } else {
        ("/bin/sh".into(), vec![])
    }
}

fn spawn(id: &str, (prog, args): (String, Vec<String>)) -> Arc<Session> {
    let sp = spawn_pty("t", &prog, &args, &tmp_dir(), &terminal_env(&[]), 120, 30).expect("spawn");
    let st = State { renderer_attached: true, project_path: tmp_dir(), is_plain_terminal: true, opened_at: now_ms(), ..Default::default() };
    start_session(id, st, sp)
}

fn events(id: &str, channel: &str) -> Vec<Value> {
    SENT.lock().iter().filter(|(c, a)| c == channel && a[0] == id).map(|(_, a)| a.clone()).collect()
}
fn data_of(id: &str) -> String {
    events(id, "terminal-data").iter().map(|a| a[1].as_str().unwrap_or("").to_string()).collect()
}
fn wait_for(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    f()
}

#[test]
fn output_then_exit_in_order() {
    let id = "t-echo";
    spawn(id, run_cmd("echo relay-hello-123"));
    assert!(wait_for(20, || !events(id, "process-exited").is_empty()), "no exit");
    let out = data_of(id);
    assert!(out.contains("relay-hello-123"), "output was {out:?}");
    let ex = &events(id, "process-exited")[0];
    assert_eq!(ex[1], 0);
    assert_eq!(ex[3], false);
    // every terminal-data event came before the exit
    let sent = SENT.lock();
    let last_data = sent.iter().rposition(|(c, a)| c == "terminal-data" && a[0] == id).unwrap();
    let exit_at = sent.iter().position(|(c, a)| c == "process-exited" && a[0] == id).unwrap();
    assert!(last_data < exit_at);
    drop(sent);
    assert!(reg_get(id).is_none(), "exited session still registered");
}

#[test]
fn heavy_output_is_batched_and_complete() {
    let id = "t-heavy";
    let script = if cfg!(windows) { "for /L %i in (1,1,3000) do @echo line-%i" } else { "i=1; while [ $i -le 3000 ]; do echo line-$i; i=$((i+1)); done" };
    spawn(id, run_cmd(script));
    assert!(wait_for(60, || !events(id, "process-exited").is_empty()), "no exit");
    let out = data_of(id);
    assert!(out.contains("line-1\r\n") || out.contains("line-1\n"));
    assert!(out.contains("line-3000"), "missing the end");
    let n = events(id, "terminal-data").len();
    assert!(n < 1500, "{n} events for 3000 lines: not batched");
}

#[test]
fn input_reaches_the_shell_and_replay_works() {
    let id = "t-input";
    let s = spawn(id, interactive());
    std::thread::sleep(Duration::from_millis(500));
    terminal_input(id, &json!("echo typed-abc-987\r"));
    assert!(wait_for(20, || data_of(id).contains("typed-abc-987\r\n") || data_of(id).matches("typed-abc-987").count() >= 2), "echo not seen: {:?}", data_of(id));
    // reattach replays the buffer
    let before = events(id, "terminal-data").len();
    let r = reattach(id, &s);
    assert_eq!(r["reattached"], true);
    let after = events(id, "terminal-data");
    assert_eq!(after.len(), before + 1);
    assert!(after.last().unwrap()[1].as_str().unwrap().contains("typed-abc-987"));
    terminal_resize(id, 100, 40);
    terminal_input(id, &json!("exit\r"));
    assert!(wait_for(20, || !events(id, "process-exited").is_empty()), "no exit after `exit`");
}

#[test]
fn stop_kills_the_process_tree() {
    let id = "t-stop";
    // a shell with a child that would run for a minute
    let script = if cfg!(windows) { "ping -n 60 127.0.0.1" } else { "sleep 60" };
    let s = spawn(id, run_cmd(script));
    std::thread::sleep(Duration::from_millis(500));
    let pid = s.pid.expect("pid");
    let r = stop_session(id);
    assert_eq!(r["ok"], true);
    assert!(wait_for(20, || !events(id, "process-exited").is_empty()), "not stopped");
    assert_eq!(events(id, "process-exited")[0][3], true, "stopRequested flag");
    assert_eq!(stop_session(id)["ok"], false);
    #[cfg(windows)]
    {
        let (_, out, _) = util::run("tasklist", &["/FI", &format!("PID eq {pid}"), "/NH"], None);
        assert!(!out.contains(&pid.to_string()), "shell still running");
    }
    let _ = pid;
}

#[test]
fn launch_helpers() {
    assert!(should_start_fresh(true, false, true));
    assert!(!should_start_fresh(false, true, false));
    assert!(should_start_fresh(false, false, false));
    assert!(should_block_archived(false, false, true));
    assert!(!should_block_archived(false, true, true));
    assert_eq!(merge_add_dirs(&json!(" a, b ,"), &["b".into(), "c".into()]), "a,b,c");
    assert_eq!(merge_add_dirs(&Value::Null, &["x".into()]), "x");
    let env = build_pty_env(vec![("ELECTRON_RUN_AS_NODE".to_string(), "1".to_string()), ("PATH".into(), "p".into()), ("WT_SESSION".into(), "x".into())].into_iter());
    assert!(!env.has("ELECTRON_RUN_AS_NODE") && !env.has("WT_SESSION"));
    assert_eq!(env.get("LC_CTYPE"), Some("UTF-8"));
    let env = build_pty_env(vec![("LANG".to_string(), "de_DE.UTF-8".to_string())].into_iter());
    assert!(!env.has("LC_CTYPE"));
}

#[test]
fn resumed_session_keeps_model_and_effort() {
    // the transcript's model replaces a default from another family
    let mut so = json!({ "model": "sonnet" });
    keep_model_and_effort(&mut so, (Some("claude-opus-4-1".into()), Some("high".into())), "x");
    assert_eq!(so, json!({ "model": "claude-opus-4-1", "effort": "high" }));
    // same family: the alias (maybe opus[1m]) stays
    let mut so = json!({ "model": "opus[1m]", "effort": "low" });
    keep_model_and_effort(&mut so, (Some("claude-opus-4-1".into()), Some("high".into())), "x");
    assert_eq!(so, json!({ "model": "opus[1m]", "effort": "high" }));
    // explicit choices win
    let mut so = json!({ "model": "haiku", "explicitModel": true, "effort": "low", "explicitEffort": true });
    let before = so.clone();
    keep_model_and_effort(&mut so, (Some("claude-opus-4-1".into()), Some("high".into())), "x");
    assert_eq!(so, before);
    // nothing in the transcript: untouched; null options become an object only when changed
    let mut so = Value::Null;
    keep_model_and_effort(&mut so, (None, None), "x");
    assert!(so.is_null());
    let mut so = Value::Null;
    keep_model_and_effort(&mut so, (Some("m".into()), None), "x");
    assert_eq!(so, json!({ "model": "m" }));
}

#[test]
fn osc_signals_drive_busy_state() {
    // a session object without a process: feed on_data directly
    let sp = spawn_pty("t", &run_cmd("echo x").0, &run_cmd("echo x").1, &tmp_dir(), &terminal_env(&[]), 80, 24).unwrap();
    let st = State { runtime: Some("claude".into()), ..Default::default() };
    let s = start_session("t-osc", st, sp);
    on_data(&s, "\x1b]0;\u{2810} Working\x07");
    on_data(&s, "\x1b]0;\u{2733} Claude\x07");
    on_data(&s, "\x1b]9;Claude needs your permission to use Bash\x07");
    on_data(&s, "\x1b]9;4;3;\x07");
    on_data(&s, "\x1b[?1049h");
    assert!(s.st.lock().alt_screen);
    let busy: Vec<bool> = events("t-osc", "cli-busy-state").iter().map(|a| a[1].as_bool().unwrap()).collect();
    assert_eq!(busy, vec![true, false, true]);
    let n = events("t-osc", "terminal-notification");
    assert_eq!(n[0][2], "attention");
    assert!(wait_for(20, || !events("t-osc", "process-exited").is_empty()));
}

#[test]
fn background_job_found_only_while_its_process_lives() {
    let home = std::env::temp_dir().join(format!("relay-bgjob-{}", std::process::id()));
    let sessions = home.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let prev = std::env::var_os("RELAY_CLAUDE_HOME");
    unsafe { std::env::set_var("RELAY_CLAUDE_HOME", &home) };
    let me = std::process::id();
    let sid = "efe43c7d-1ade-4da6-88c3-234206f7cc23";
    std::fs::write(sessions.join(format!("{me}.json")), serde_json::json!({ "pid": me, "sessionId": sid, "kind": "bg", "jobId": "efe43c7d" }).to_string()).unwrap();
    // an interactive session, and a background one whose process is gone
    std::fs::write(sessions.join("1.json"), serde_json::json!({ "pid": me, "sessionId": "other", "kind": "interactive" }).to_string()).unwrap();
    std::fs::write(sessions.join("2.json"), serde_json::json!({ "pid": 4_000_000_000u32, "sessionId": "gone", "kind": "bg", "jobId": "gone1234" }).to_string()).unwrap();
    assert_eq!(super::transcript::background_job(sid).as_deref(), Some("efe43c7d"));
    assert_eq!(super::transcript::background_job("other"), None);
    assert_eq!(super::transcript::background_job("gone"), None);
    match prev {
        Some(v) => unsafe { std::env::set_var("RELAY_CLAUDE_HOME", v) },
        None => unsafe { std::env::remove_var("RELAY_CLAUDE_HOME") },
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn first_resize_nudge_keeps_the_newest_size() {
    let id = "t-nudge";
    let (prog, args) = interactive();
    let sp = spawn_pty("t", &prog, &args, &tmp_dir(), &terminal_env(&[]), 120, 30).expect("spawn");
    let st = State { renderer_attached: true, project_path: tmp_dir(), first_resize: true, opened_at: now_ms(), ..Default::default() };
    let s = start_session(id, st, sp);
    // what the page does: the default size at launch, the fitted one a frame later
    terminal_resize(id, 80, 24);
    std::thread::sleep(Duration::from_millis(16));
    terminal_resize(id, 141, 58);
    std::thread::sleep(Duration::from_millis(400));
    // a busy PC takes longer: the size it settles on is what counts
    let read = || match s.way.lock().as_ref().unwrap() { Way::Here(m) => m.get_size().unwrap(), Way::Kept(..) => unreachable!() };
    for _ in 0..50 { if read().cols == 141 { break; } std::thread::sleep(Duration::from_millis(100)); }
    let size = read();
    assert_eq!((size.cols, size.rows), (141, 58));
    close_terminal(id);
    stop_session(id);
}
