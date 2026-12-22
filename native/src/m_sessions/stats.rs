// get-stats / refresh-stats (main.js + src/stats-refresh.js): Claude's own usage stats,
// cached by Claude in ~/.claude/stats-cache.json. A refresh runs `claude "/stats"` in a
// hidden terminal until the stats screen shows, answering the folder-trust prompt if asked.
use crate::m_harnesses::{claude, io};
use once_cell::sync::Lazy;
use parking_lot::{Condvar, Mutex};
use regex::Regex;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn stats_cache_path() -> PathBuf {
    claude::claude_home().join("stats-cache.json")
}

pub fn get_stats() -> Value {
    if super::cache::disabled_ids().contains("claude") {
        return Value::Null;
    }
    let p = stats_cache_path();
    if !p.exists() {
        return Value::Null;
    }
    match std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(v) => v,
        None => {
            log::error!("Error reading stats cache");
            Value::Null
        }
    }
}

fn read_stats_cache(p: &Path) -> Option<(Value, f64)> {
    let t = std::fs::read_to_string(p).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    if !v.is_object() {
        return None;
    }
    Some((v, io::fs_stat(p)?.mtime_ms))
}

pub fn strip_terminal(s: &str) -> String {
    static OSC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)\x1b\].*?(?:\x07|\x1b\\)").unwrap());
    static CSI: Lazy<Regex> = Lazy::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*([@-~])").unwrap());
    static ESC: Lazy<Regex> = Lazy::new(|| Regex::new(r"\x1b[^\[\]].?").unwrap());
    let a = OSC.replace_all(s, "");
    let b = CSI.replace_all(&a, |c: &regex::Captures| if matches!(&c[1], "G" | "H" | "f") { " " } else { "" });
    ESC.replace_all(&b, "").into_owned()
}

pub fn selected_trust_option(s: &str) -> Option<String> {
    static R: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[❯›>]\s*(?:\d+\.\s*)?(Yes|No)\b").unwrap());
    R.captures_iter(s).last().map(|c| c[1].to_lowercase())
}

struct Shell {
    path: String,
    args: Vec<String>,
}

/// resolveShell (shell-profiles.js) for the profiles a stats refresh can use.
fn resolve_shell(profile: &str) -> Shell {
    let pf = |k: &str, d: &str| io::env_path(k).unwrap_or_else(|| PathBuf::from(d));
    if !profile.is_empty() && profile != "auto" && cfg!(windows) {
        let found: Option<Shell> = match profile {
            "cmd" => Some(Shell { path: std::env::var("COMSPEC").unwrap_or_else(|_| "C:\\WINDOWS\\system32\\cmd.exe".into()), args: vec![] }),
            "pwsh" => ["7", "7-preview"]
                .iter()
                .map(|v| pf("ProgramFiles", "C:\\Program Files").join("PowerShell").join(v).join("pwsh.exe"))
                .find(|p| p.exists())
                .map(|p| Shell { path: p.to_string_lossy().into_owned(), args: vec![] }),
            "powershell" => Some(Shell {
                path: pf("SystemRoot", "C:\\WINDOWS").join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe").to_string_lossy().into_owned(),
                args: vec![],
            }),
            "git-bash" => git_bash().map(|p| Shell { path: p, args: vec![] }),
            "msys2" => Some(Shell { path: "C:\\msys64\\usr\\bin\\bash.exe".into(), args: vec![] }),
            p if p.starts_with("wsl:") => Some(Shell { path: "wsl.exe".into(), args: vec!["-d".into(), p[4..].to_string()] }),
            _ => None,
        };
        if let Some(s) = found {
            if s.path == "wsl.exe" || Path::new(&s.path).exists() {
                return s;
            }
        }
    }
    if let Some(sh) = std::env::var_os("SHELL").map(PathBuf::from).filter(|p| p.exists()) {
        return Shell { path: sh.to_string_lossy().into_owned(), args: vec![] };
    }
    if cfg!(windows) {
        if let Some(p) = git_bash().or_else(|| Some("C:\\msys64\\usr\\bin\\bash.exe".to_string()).filter(|p| Path::new(p).exists())) {
            return Shell { path: p, args: vec![] };
        }
        return Shell { path: std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".into()), args: vec![] };
    }
    for s in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
        if Path::new(s).exists() {
            return Shell { path: s.into(), args: vec![] };
        }
    }
    Shell { path: "/bin/sh".into(), args: vec![] }
}
fn git_bash() -> Option<String> {
    let pf = |k: &str, d: &str| io::env_path(k).unwrap_or_else(|| PathBuf::from(d));
    [
        pf("ProgramFiles", "C:\\Program Files").join("Git").join("bin").join("bash.exe"),
        pf("ProgramFiles(x86)", "C:\\Program Files (x86)").join("Git").join("bin").join("bash.exe"),
        pf("LOCALAPPDATA", "").join("Programs").join("Git").join("bin").join("bash.exe"),
    ]
    .into_iter()
    .find(|p| p.exists())
    .map(|p| p.to_string_lossy().into_owned())
}
/// shellArgs(shellPath, cmd, extraArgs) for a command.
fn shell_args(shell: &str, cmd: &str, extra: &[String]) -> Vec<String> {
    let base = Path::new(shell).file_name().map(|b| b.to_string_lossy().to_lowercase()).unwrap_or_default();
    let bash_like = base.contains("bash") || base.contains("zsh") || base == "sh";
    if base == "wsl.exe" || base == "wsl" {
        let mut v = extra.to_vec();
        v.extend(["--", "bash", "-l", "-i", "-c", cmd].iter().map(|s| s.to_string()));
        return v;
    }
    let v: Vec<&str> = if bash_like {
        vec!["-l", "-i", "-c", cmd]
    } else if base == "fish" || base == "nu" {
        vec!["-l", "-c", cmd]
    } else if base.contains("powershell") || base.contains("pwsh") {
        vec!["-NoLogo", "-Command", cmd]
    } else {
        vec!["/C", cmd]
    };
    v.into_iter().map(String::from).collect()
}

/// runStatsCommand: Ok(()) once the stats screen rendered, Err(message) otherwise.
fn run_stats_command(timeout: Duration) -> Result<(), String> {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    let global = crate::m_db::global();
    let profile = global.get("shellProfile").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("auto").to_string();
    let sh = resolve_shell(&profile);
    let args = shell_args(&sh.path, "claude \"/stats\"", &sh.args);
    let start_err = || "Could not start Claude to refresh stats.".to_string();
    let pair = native_pty_system().openpty(PtySize { rows: 40, cols: 120, pixel_width: 0, pixel_height: 0 }).map_err(|_| start_err())?;
    let mut cmd = CommandBuilder::new(&sh.path);
    cmd.args(&args);
    cmd.cwd(crate::util::home());
    let keys: Vec<String> = cmd.iter_full_env_as_str().map(|(k, _)| k.to_string()).collect();
    for k in &keys {
        if k.starts_with("ELECTRON_") || k.starts_with("GOOGLE_API_KEY") || k == "NODE_OPTIONS" || k == "ORIGINAL_XDG_CURRENT_DESKTOP" || k == "WT_SESSION" {
            cmd.env_remove(k);
        }
    }
    if !["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|k| cmd.get_env(k).map(|v| !v.is_empty()).unwrap_or(false)) {
        cmd.env("LC_CTYPE", "UTF-8");
    }
    for (k, v) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "iTerm.app"), ("TERM_PROGRAM_VERSION", "3.6.6"), ("FORCE_COLOR", "3"), ("ITERM_SESSION_ID", "1")] {
        cmd.env(k, v);
    }
    let mut child = pair.slave.spawn_command(cmd).map_err(|_| start_err())?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|_| start_err())?;
    let mut writer = pair.master.take_writer().map_err(|_| start_err())?;
    let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => {
                    let _ = tx.send(None);
                    break;
                }
                Ok(n) => {
                    if tx.send(Some(String::from_utf8_lossy(&buf[..n]).into_owned())).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let deadline = Instant::now() + timeout;
    let mut output = String::new();
    let (mut trust, mut moved, mut confirmed) = (false, false, false);
    let mut input: Option<(Instant, &'static str)> = None;
    static TRUST: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)trust[^\r\n]*folder").unwrap());
    static STREAK: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)streak").unwrap());
    let result = loop {
        let now = Instant::now();
        if now >= deadline {
            break Err("Stats refresh timed out.".to_string());
        }
        if let Some((at, key)) = input {
            if now >= at {
                input = None;
                let sel = selected_trust_option(&strip_terminal(&output));
                let ok = if key == "\r" { sel.as_deref() == Some("yes") } else { sel.as_deref() == Some("no") };
                if ok {
                    if key == "\r" {
                        confirmed = true;
                    } else {
                        moved = true;
                    }
                    output.clear();
                    if writer.write_all(key.as_bytes()).and_then(|_| writer.flush()).is_err() {
                        break Err("Could not confirm the folder trust prompt.".into());
                    }
                }
            }
        }
        if let Ok(Some(_)) = child.try_wait() {
            // drain what is already there before deciding
            while let Ok(Some(d)) = rx.try_recv() {
                output.push_str(&d);
            }
            if STREAK.is_match(&strip_terminal(&output)) && (confirmed || !trust) {
                break Ok(());
            }
            break Err("Claude exited before stats finished.".into());
        }
        let wait = input.map(|(at, _)| at.saturating_duration_since(now)).unwrap_or(Duration::from_millis(100)).min(Duration::from_millis(100));
        match rx.recv_timeout(wait) {
            Ok(Some(d)) => {
                output.push_str(&d);
                if output.len() > 65536 {
                    let mut cut = output.len() - 65536;
                    while !output.is_char_boundary(cut) {
                        cut += 1;
                    }
                    output.drain(..cut);
                }
                let text = strip_terminal(&output);
                if !confirmed {
                    if TRUST.is_match(&text) {
                        trust = true;
                    }
                    if trust {
                        let sel = selected_trust_option(&text);
                        if input.is_none() {
                            if sel.as_deref() == Some("no") && !moved {
                                input = Some((Instant::now() + Duration::from_millis(1000), "\x1b[B"));
                            } else if sel.as_deref() == Some("yes") {
                                input = Some((Instant::now() + Duration::from_millis(if moved { 100 } else { 1000 }), "\r"));
                            }
                        }
                        continue;
                    }
                }
                if STREAK.is_match(&text) {
                    break Ok(());
                }
            }
            Ok(None) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {}
        }
    };
    let _ = child.kill();
    result
}

type Shared = Arc<(Mutex<Option<Value>>, Condvar)>;
static IN_FLIGHT: Mutex<Option<Shared>> = Mutex::new(None);

/// refresh-stats: { stats, statsError, usage }. Concurrent callers share one refresh.
pub fn refresh_stats() -> Value {
    if super::cache::disabled_ids().contains("claude") {
        return json!({ "stats": null, "usage": {} });
    }
    let (shared, owner) = {
        let mut g = IN_FLIGHT.lock();
        match g.as_ref() {
            Some(s) => (s.clone(), false),
            None => {
                let s: Shared = Arc::new((Mutex::new(None), Condvar::new()));
                *g = Some(s.clone());
                (s, true)
            }
        }
    };
    if !owner {
        let mut v = shared.0.lock();
        while v.is_none() {
            shared.1.wait(&mut v);
        }
        return v.clone().unwrap();
    }
    let usage = std::thread::spawn(|| match crate::dispatch("get-usage", &crate::util::Args(vec![])) {
        Ok(v) if !v.is_null() => v,
        _ => json!({}),
    });
    let mut result = refresh_stats_cache(&stats_cache_path(), || run_stats_command(Duration::from_secs(10)), chrono::Utc::now());
    if let Some(e) = result.get("statsError").and_then(|x| x.as_str()) {
        log::warn!("Error refreshing stats: {e}");
    }
    result["usage"] = usage.join().unwrap_or_else(|_| json!({}));
    *shared.0.lock() = Some(result.clone());
    shared.1.notify_all();
    *IN_FLIGHT.lock() = None;
    result
}

/// refreshStatsCache: run, then judge whether the cache moved forward.
pub fn refresh_stats_cache(path: &Path, run: impl FnOnce() -> Result<(), String>, now: chrono::DateTime<chrono::Utc>) -> Value {
    let before = read_stats_cache(path);
    let mut error = run().err();
    let after = read_stats_cache(path);
    if error.is_none() {
        match &after {
            None => error = Some("Stats refresh finished without a readable cache.".into()),
            Some((stats, mtime)) => {
                let yesterday = (now - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
                let last = stats.get("lastComputedDate").and_then(|x| x.as_str());
                static D: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
                let current = last.map(|l| D.is_match(l) && l >= yesterday.as_str()).unwrap_or(false);
                let advanced = match &before {
                    None => true,
                    Some((bs, bm)) => {
                        *mtime > *bm || match (last, bs.get("lastComputedDate").and_then(|x| x.as_str())) {
                            (Some(l), Some(b)) => l > b,
                            _ => false,
                        }
                    }
                };
                if !current && !advanced {
                    error = Some("Stats cache did not advance after refreshing.".into());
                }
            }
        }
    }
    let stats = after.map(|a| a.0).or(before.map(|b| b.0)).unwrap_or(Value::Null);
    json!({ "stats": stats, "statsError": error })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trust_prompt() {
        let s = "\x1b[2J\x1b]0;title\x07Do you trust the files in this folder?\r\n\x1b[1G❯ 1. Yes, proceed\r\n  2. No, exit";
        let t = strip_terminal(s);
        assert!(t.contains("trust the files in this folder"));
        assert_eq!(selected_trust_option(&t).as_deref(), Some("yes"));
    }
    #[test]
    fn cache_judgement() {
        let dir = std::env::temp_dir().join(format!("relay-stats-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("stats-cache.json");
        let now = chrono::Utc::now();
        let today = now.format("%Y-%m-%d").to_string();
        let r = refresh_stats_cache(&p, || {
            std::fs::write(&p, format!("{{\"lastComputedDate\":\"{today}\"}}")).unwrap();
            Ok(())
        }, now);
        assert_eq!(r["statsError"], Value::Null);
        assert_eq!(r["stats"]["lastComputedDate"], json!(today));
        std::fs::write(&p, "{\"lastComputedDate\":\"2001-01-01\"}").unwrap();
        let r = refresh_stats_cache(&p, || Ok(()), now);
        assert_eq!(r["statsError"], json!("Stats cache did not advance after refreshing."));
        let r = refresh_stats_cache(&p, || Err("x".into()), now);
        assert_eq!(r["statsError"], json!("x"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
