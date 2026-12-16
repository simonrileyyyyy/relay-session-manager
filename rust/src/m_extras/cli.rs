// Plugins and MCP servers through Claude Code's own `claude plugin` / `claude mcp` commands
// (main.js rlClaude and the rl-plugin*, rl-marketplace-add, rl-mcp-* handlers).
use super::{js_trim, jstr, tail_chars};
use crate::util::{ok, Args, R};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "rl-mcp-list" => ok(mcp_list(a.val(0))),
        "rl-mcp-add" => ok(mcp_add(a.val(0), a.val(1))),
        "rl-mcp-remove" => ok(mcp_remove(a.val(0), a.val(1), a.val(2))),
        "rl-plugins" => ok(plugins()),
        "rl-plugin" => ok(plugin(a.val(0), a.val(1))),
        "rl-marketplace-add" => {
            let src = js_trim(&jstr(a.val(0))).to_string();
            ok(done(rl_claude(&["plugin", "marketplace", "add", &src], 180_000, None, &[])))
        }
        _ => None,
    }
}

/// What a `claude` run gave back: `error` is set when it failed (exit code, timeout, not found).
pub struct Out {
    pub error: Option<String>,
    pub out: String,
}

fn done(r: Out) -> Value {
    match r.error {
        Some(e) => json!({ "error": e }),
        None => json!({ "ok": true }),
    }
}

/// /^[\w@./:\-]+$/ (JavaScript's \w is ASCII only)
fn allowed_arg(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_@./:-".contains(&b))
}

/// /^[\w.-]{1,60}$/
fn mcp_name_ok(s: &str) -> bool {
    (1..=60).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

/// The environment Claude runs with: main.js cleanPtyEnv (src/pty-env.js).
fn clean_env(c: &mut Command) {
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy().into_owned();
        if k.starts_with("ELECTRON_") || k.starts_with("GOOGLE_API_KEY") || k == "NODE_OPTIONS" || k == "ORIGINAL_XDG_CURRENT_DESKTOP" || k == "WT_SESSION" {
            c.env_remove(&k);
        }
    }
    if !["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|k| std::env::var_os(k).map(|v| !v.is_empty()).unwrap_or(false)) {
        c.env("LC_CTYPE", "UTF-8");
    }
}

/// Run `claude <args>` (main.js rlClaude). Every argument must pass the name whitelist except the
/// positions in `raw`, which are only ever passed as a real argument (never through a shell):
/// on Windows that needs claude.exe itself, found with `where claude`.
pub fn rl_claude(args: &[&str], timeout_ms: u64, cwd: Option<&str>, raw: &[usize]) -> Out {
    if !args.iter().enumerate().all(|(i, a)| raw.contains(&i) || allowed_arg(a)) {
        return Out { error: Some("That name has characters that are not allowed.".into()), out: String::new() };
    }
    let dir = match cwd {
        Some(d) if !d.is_empty() && std::path::Path::new(d).exists() => std::path::PathBuf::from(d),
        _ => crate::util::home(),
    };
    let cmd_line = format!("claude {}", args.join(" "));

    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let exe = if raw.is_empty() {
            None
        } else {
            let (_, out, _) = crate::util::run("where", &["claude"], None);
            out.lines().map(|l| l.trim()).find(|l| l.to_ascii_lowercase().ends_with(".exe")).map(String::from)
        };
        if !raw.is_empty() && exe.is_none() {
            return Out { error: Some("Could not find claude.exe.".into()), out: String::new() };
        }
        match exe {
            Some(exe) => {
                let mut c = Command::new(exe);
                c.args(args);
                c
            }
            None => {
                // execFile('claude', args, { shell: true }): cmd.exe /d /s /c "claude a b c"
                let mut c = Command::new(std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()));
                c.raw_arg(format!("/d /s /c \"{cmd_line}\""));
                c
            }
        }
    };
    #[cfg(not(windows))]
    let mut c = {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let mut c = Command::new(shell);
        if raw.is_empty() {
            c.arg("-lc").arg(&cmd_line);
        } else {
            // arguments as positional parameters, never parsed by the shell
            c.args(["-lc", "claude \"$@\"", "claude"]).args(args);
        }
        c
    };

    c.current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    clean_env(&mut c);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW (windowsHide)
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return Out { error: Some(tail_chars(js_trim(&format!("spawn claude: {e}")), 500)), out: String::new() },
    };
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let to = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let te = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {}
            Err(_) => break None,
        }
        if started.elapsed() >= Duration::from_millis(timeout_ms) {
            timed_out = true;
            kill_tree(&mut child);
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let out = String::from_utf8_lossy(&to.join().unwrap_or_default()).into_owned();
    let err_out = String::from_utf8_lossy(&te.join().unwrap_or_default()).into_owned();
    let success = !timed_out && status.map(|s| s.success()).unwrap_or(false);
    if success {
        return Out { error: None, out };
    }
    // String(errOut || err.message || 'failed').trim().slice(-500)
    let msg = if !err_out.is_empty() { err_out } else { format!("Command failed: {cmd_line}") };
    Out { error: Some(tail_chars(js_trim(&msg), 500)), out }
}

/// Stop a run that took too long, and whatever it started (claude under cmd.exe), so nothing keeps
/// the output pipes open.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let _ = crate::util::run("taskkill", &["/T", "/F", "/PID", &pid], None);
    }
    let _ = child.kill();
}

static MCP_LINE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(.+?): (.+) - (.+)$").unwrap());
static QUERY: Lazy<Regex> = Lazy::new(|| Regex::new(r"\?[^\s)]*").unwrap());
static LEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[^A-Za-z⏸]+").unwrap());
static CONNECTED: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)connected").unwrap());

fn opt_dir(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// `claude mcp list` lines ("name: target - ✓ Connected") as rows.
pub fn parse_mcp_list(out: &str) -> Vec<Value> {
    let mut list = vec![];
    for line in out.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some(m) = MCP_LINE.captures(line) else { continue };
        let target = QUERY.replace(&m[2], |c: &regex::Captures| if c[0].chars().count() > 1 { "?…".to_string() } else { c[0].to_string() }).into_owned();
        let rest = &m[3];
        let status = LEAD.replace(rest, "");
        let status = js_trim(status.split(" — ").next().unwrap_or("")).to_string();
        let detail = rest.split(" — ").nth(1).unwrap_or("").to_string();
        list.push(json!({ "name": js_trim(&m[1]), "target": target, "status": status, "detail": detail, "ok": CONNECTED.is_match(rest) }));
    }
    list
}

fn mcp_list(project: &Value) -> Value {
    let r = rl_claude(&["mcp", "list"], 90_000, opt_dir(project).as_deref(), &[]);
    if let Some(e) = &r.error {
        if r.out.is_empty() {
            return json!({ "error": e });
        }
    }
    json!({ "list": parse_mcp_list(&r.out) })
}

static WORDS: Lazy<Regex> = Lazy::new(|| Regex::new(r#""[^"]*"|'[^']*'|\S+"#).unwrap());
static ENV_LINE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)$").unwrap());
static ENV_SPLIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"\r?\n|;").unwrap());

/// The server config `claude mcp add-json` gets, or the message to show.
pub fn mcp_config(project: &Value, spec: &Value) -> Result<(String, Value, String), String> {
    let spec = if crate::util::truthy(spec) { spec.clone() } else { json!({}) };
    let name = js_trim(&jstr(spec.get("name").unwrap_or(&Value::Null))).to_string();
    if !mcp_name_ok(&name) {
        return Err("Name: use letters, numbers, dots and dashes.".into());
    }
    let scope = match spec.get("scope").and_then(|s| s.as_str()) {
        Some(s @ ("user" | "local" | "project")) => s.to_string(),
        _ => "user".into(),
    };
    if scope != "user" && !crate::util::truthy(project) {
        return Err("Open a session in that folder first.".into());
    }
    let val = js_trim(&jstr(spec.get("value").unwrap_or(&Value::Null))).to_string();
    if val.is_empty() {
        return Err("Type a command or a URL.".into());
    }
    let mut cfg = Map::new();
    let lower = val.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let sse = spec.get("transport").and_then(|t| t.as_str()) == Some("sse");
        cfg.insert("type".into(), json!(if sse { "sse" } else { "http" }));
        cfg.insert("url".into(), json!(val));
    } else {
        let parts: Vec<String> = WORDS
            .find_iter(&val)
            .map(|m| {
                let w = m.as_str();
                let b = w.as_bytes();
                // /^(["'])(.*)\1$/ : one pair of matching quotes (no line breaks inside)
                if w.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[w.len() - 1] == b[0] && !w[1..w.len() - 1].contains('\n') {
                    w[1..w.len() - 1].to_string()
                } else {
                    w.to_string()
                }
            })
            .collect();
        cfg.insert("type".into(), json!("stdio"));
        cfg.insert("command".into(), json!(parts.first()));
        cfg.insert("args".into(), json!(parts.get(1..).unwrap_or(&[])));
    }
    let mut env = Map::new();
    for ln in ENV_SPLIT.split(&jstr(spec.get("env").unwrap_or(&Value::Null))) {
        if let Some(m) = ENV_LINE.captures(ln) {
            env.insert(m[1].to_string(), json!(&m[2]));
        }
    }
    if !env.is_empty() {
        cfg.insert("env".into(), Value::Object(env));
    }
    Ok((name, Value::Object(cfg), scope))
}

fn mcp_add(project: &Value, spec: &Value) -> Value {
    let (name, cfg, scope) = match mcp_config(project, spec) {
        Ok(x) => x,
        Err(e) => return json!({ "error": e }),
    };
    let cfg = cfg.to_string();
    let r = rl_claude(&["mcp", "add-json", &name, &cfg, "-s", &scope], 60_000, opt_dir(project).as_deref(), &[3]);
    done(r)
}

fn mcp_remove(project: &Value, name: &Value, scope: &Value) -> Value {
    let n = jstr(name);
    if !mcp_name_ok(&n) {
        return json!({ "error": "This server cannot be removed here." });
    }
    let mut args = vec!["mcp", "remove", n.as_str()];
    if let Some(s @ ("user" | "local" | "project")) = scope.as_str() {
        args.push("-s");
        args.push(s);
    }
    done(rl_claude(&args, 60_000, opt_dir(project).as_deref(), &[]))
}

fn plugins() -> Value {
    let r = rl_claude(&["plugin", "list", "--json", "--available"], 180_000, None, &[]);
    if let Some(e) = r.error {
        return json!({ "error": e });
    }
    serde_json::from_str(&r.out).unwrap_or_else(|_| json!({ "error": "Could not read the plugin list." }))
}

fn plugin(action: &Value, id: &Value) -> Value {
    let Some(act @ ("install" | "uninstall" | "enable" | "disable" | "update")) = action.as_str() else {
        return json!({ "error": "Unknown action." });
    };
    let id = jstr(id);
    done(rl_claude(&["plugin", act, &id], 180_000, None, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist() {
        assert!(allowed_arg("my-plugin@market.place/x:y"));
        assert!(!allowed_arg(""));
        assert!(!allowed_arg("a b"));
        assert!(!allowed_arg("a&b"));
        assert!(!allowed_arg("é"));
        assert!(mcp_name_ok("srv.1-a_b"));
        assert!(!mcp_name_ok("bad name"));
        assert!(!mcp_name_ok(&"x".repeat(61)));
    }

    #[test]
    fn refused_before_running() {
        // nothing runs: the argument fails the whitelist first
        let r = rl_claude(&["plugin", "install", "x; rm -rf"], 1000, None, &[]);
        assert_eq!(r.error.as_deref(), Some("That name has characters that are not allowed."));
        let r = rl_claude(&["plugin", "install", ""], 1000, None, &[]);
        assert!(r.error.is_some());
        assert_eq!(plugin(&json!("nuke"), &json!("x")), json!({ "error": "Unknown action." }));
        assert_eq!(mcp_remove(&Value::Null, &json!("a b"), &Value::Null), json!({ "error": "This server cannot be removed here." }));
    }

    #[test]
    fn parses_mcp_list() {
        let out = "Checking MCP server health...\r\n\r\nfivem: node C:\\x\\server.js - ✓ Connected\r\nweb: https://h.example/mcp?token=abc (HTTP) - ✗ Failed to connect\nauth: https://a.example/sse - ⏸ Needs authentication — run /mcp\n";
        let l = parse_mcp_list(out);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], json!({ "name": "fivem", "target": "node C:\\x\\server.js", "status": "Connected", "detail": "", "ok": true }));
        assert_eq!(l[1]["target"], "https://h.example/mcp?… (HTTP)");
        assert_eq!(l[1]["status"], "Failed to connect");
        assert_eq!(l[1]["ok"], false);
        assert_eq!(l[2]["status"], "⏸ Needs authentication");
        assert_eq!(l[2]["detail"], "run /mcp");
    }

    #[test]
    fn mcp_configs() {
        let (n, cfg, scope) = mcp_config(&Value::Null, &json!({ "name": " srv ", "value": "npx -y \"my pkg\" 'a b' c", "env": "A=1;B = two\nbad line" })).unwrap();
        assert_eq!(n, "srv");
        assert_eq!(scope, "user");
        assert_eq!(cfg, json!({ "type": "stdio", "command": "npx", "args": ["-y", "my pkg", "a b", "c"], "env": { "A": "1", "B": "two" } }));
        // key order as JSON.stringify gives it
        assert!(cfg.to_string().starts_with("{\"type\":\"stdio\",\"command\""));
        let (_, cfg, _) = mcp_config(&json!("C:\\p"), &json!({ "name": "w", "value": "HTTPS://x.y/sse", "transport": "sse", "scope": "local" })).unwrap();
        assert_eq!(cfg, json!({ "type": "sse", "url": "HTTPS://x.y/sse" }));
        assert_eq!(mcp_config(&Value::Null, &json!({ "name": "w", "value": "x", "scope": "project" })).unwrap_err(), "Open a session in that folder first.");
        assert_eq!(mcp_config(&Value::Null, &json!({ "name": "w" })).unwrap_err(), "Type a command or a URL.");
        assert_eq!(mcp_config(&Value::Null, &Value::Null).unwrap_err(), "Name: use letters, numbers, dots and dashes.");
    }
}
