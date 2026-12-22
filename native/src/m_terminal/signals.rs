// The small per-agent pieces open-terminal and the PTY output reader need from
// a harness (src/harnesses/*.js): what an OSC 0 title or OSC 9 notification
// means, whether a launch needs its id detected afterwards, the env tag and the
// program name. They are pure and tiny, so they are ported here; the full
// harness (launch argv, transcripts) lives in m_harnesses.
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

pub const DEFAULT_HARNESS: &str = "claude";
const KNOWN: &[&str] = &["claude", "codex", "gemini", "opencode", "amp", "kiro", "cursor", "copilot", "antigravity"];

/// getHarness(id): unknown ids (and rows written before the column existed) are Claude.
pub fn harness_id(runtime: &str) -> &'static str {
    KNOWN.iter().find(|k| **k == runtime).copied().unwrap_or(DEFAULT_HARNESS)
}

fn info_str(id: &str, key: &str) -> Option<String> {
    crate::m_harnesses::info(id).and_then(|v| v.get(key).and_then(|x| x.as_str()).map(String::from)).filter(|s| !s.is_empty())
}

pub fn label(id: &str) -> String {
    if let Some(l) = info_str(id, "label") {
        return l;
    }
    match id {
        "claude" => "Claude",
        "codex" => "Codex",
        "gemini" => "Gemini",
        "opencode" => "OpenCode",
        "amp" => "Amp",
        "kiro" => "Kiro",
        "cursor" => "Cursor",
        "copilot" => "Copilot",
        "antigravity" => "Antigravity",
        _ => id,
    }
    .to_string()
}

/// harness.launchBinary ? harness.launchBinary() : harness.binary
pub fn launch_binary(id: &str) -> String {
    if let Some(b) = info_str(id, "launchBinary").or_else(|| info_str(id, "binary")) {
        return b;
    }
    match id {
        "cursor" => "cursor-agent",
        "kiro" => "kiro-cli",
        "antigravity" => "agy",
        other => other,
    }
    .to_string()
}

/// harness.needsIdDetection({ isNew, options })
pub fn needs_id_detection(id: &str, is_new: bool, options: &Value) -> bool {
    match id {
        "claude" => options.get("forkFrom").map(crate::util::truthy).unwrap_or(false),
        "codex" | "amp" | "kiro" | "opencode" | "antigravity" => is_new,
        _ => false,
    }
}

/// harness.originatorTag (codex only)
pub fn originator_tag(id: &str, temp_id: &str) -> Option<String> {
    if id != "codex" {
        return None;
    }
    Some(format!("relay_{}", temp_id.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()))
}

/// harness.launchEnv (codex only): stamps the env so the transcript can be recognised.
pub fn launch_env(id: &str, temp_id: &str) -> Vec<(String, String)> {
    match originator_tag(id, temp_id) {
        Some(tag) => vec![("CODEX_INTERNAL_ORIGINATOR_OVERRIDE".into(), tag)],
        None => vec![],
    }
}

fn first_char(s: &str) -> Option<char> {
    s.chars().next()
}
fn is_braille(c: char) -> bool {
    (0x2800..=0x28FF).contains(&(c as u32))
}

static RE_AMP_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*◆|input needed").unwrap());
static RE_ACTION_REQ: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)action required").unwrap());
static RE_GEMINI_READY: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^ready\b").unwrap());

/// harness.parseTitleState(title): "busy" | "idle" | "attention" | None
pub fn parse_title_state(id: &str, title: &str) -> Option<&'static str> {
    match id {
        "claude" => {
            let c = first_char(title)? as u32;
            if (0x2800..=0x28FF).contains(&c) || (0x25D0..=0x25D3).contains(&c) {
                Some("busy")
            } else if c == 0x2733 {
                Some("idle")
            } else {
                None
            }
        }
        "codex" => {
            if title.is_empty() {
                None
            } else if RE_ACTION_REQ.is_match(title) {
                Some("attention")
            } else if title.chars().any(is_braille) {
                Some("busy")
            } else {
                Some("idle")
            }
        }
        "amp" => {
            if title.is_empty() {
                return None;
            }
            if RE_AMP_ATTN.is_match(title) {
                return Some("attention");
            }
            if title.chars().take(3).any(is_braille) {
                return Some("busy");
            }
            if title.contains("- amp -") { Some("idle") } else { None }
        }
        "gemini" => {
            let t = js_trim(title);
            if t.is_empty() {
                None
            } else if t.starts_with('✋') || RE_ACTION_REQ.is_match(t) {
                Some("attention")
            } else if t.starts_with('◇') || RE_GEMINI_READY.is_match(t) {
                Some("idle")
            } else if t.starts_with('✦') {
                Some("busy")
            } else {
                None
            }
        }
        "copilot" => {
            let t = js_trim(title);
            if t.is_empty() {
                None
            } else if t.starts_with('🤖') {
                Some("busy")
            } else {
                Some("idle")
            }
        }
        _ => None,
    }
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

static RE_CLAUDE_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)attention|approval|permission|needs your|wants to enter").unwrap());
static RE_CLAUDE_IDLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)waiting for your input").unwrap());
static RE_CODEX_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^approval requested\b").unwrap());
static RE_AMP_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)waiting for approval|input needed").unwrap());
static RE_AMP_N_IDLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)agent is ready").unwrap());
static RE_GEM_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)attention|approval|permission|action required").unwrap());
static RE_GEM_N_IDLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)complete|finished|done").unwrap());
static RE_COP_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)permission|approval|attention|input").unwrap());
static RE_CUR_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)input|approval|permission").unwrap());
static RE_KIRO_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)approval|permission|attention").unwrap());
static RE_OC_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)permission|needs input|needs response|attention").unwrap());
static RE_OC_N_IDLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)session done|done|finished").unwrap());
static RE_AGY_N_ATTN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)input|approval|approve|permission|allow").unwrap());

/// harness.classifyNotification(message): "attention" | "idle" | None
pub fn classify_notification(id: &str, msg: &str) -> Option<&'static str> {
    let pair = |attn: &Regex, idle: Option<&Regex>, idle_if_any: bool| -> Option<&'static str> {
        if attn.is_match(msg) {
            return Some("attention");
        }
        if let Some(r) = idle {
            if r.is_match(msg) {
                return Some("idle");
            }
            return None;
        }
        if idle_if_any && !msg.is_empty() { Some("idle") } else { None }
    };
    match id {
        "claude" => pair(&RE_CLAUDE_ATTN, Some(&RE_CLAUDE_IDLE), false),
        "codex" => {
            let t = js_trim(msg);
            if t.is_empty() {
                None
            } else if RE_CODEX_ATTN.is_match(t) {
                Some("attention")
            } else {
                Some("idle")
            }
        }
        "amp" => pair(&RE_AMP_N_ATTN, Some(&RE_AMP_N_IDLE), false),
        "gemini" => pair(&RE_GEM_N_ATTN, Some(&RE_GEM_N_IDLE), false),
        "copilot" => pair(&RE_COP_N_ATTN, None, true),
        "cursor" => pair(&RE_CUR_N_ATTN, None, true),
        "kiro" => pair(&RE_KIRO_N_ATTN, None, true),
        "opencode" => pair(&RE_OC_N_ATTN, Some(&RE_OC_N_IDLE), false),
        "antigravity" => pair(&RE_AGY_N_ATTN, None, true),
        _ => None,
    }
}

/// progressBusyState (harnesses/index.js): what an OSC 9;4 report means.
pub fn progress_busy_state(level: &str, title_busy: bool) -> Option<&'static str> {
    match level {
        "0" => {
            if title_busy {
                None
            } else {
                Some("idle")
            }
        }
        "1" | "2" | "3" => Some("busy"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles() {
        assert_eq!(parse_title_state("claude", "\u{2810} Working"), Some("busy"));
        assert_eq!(parse_title_state("claude", "\u{25D1} Working"), Some("busy"));
        assert_eq!(parse_title_state("claude", "\u{2733} Claude Code"), Some("idle"));
        assert_eq!(parse_title_state("claude", "bash"), None);
        assert_eq!(parse_title_state("codex", "[ ! ] Action Required"), Some("attention"));
        assert_eq!(parse_title_state("codex", "proj"), Some("idle"));
        assert_eq!(parse_title_state("amp", "x - amp - y"), Some("idle"));
        assert_eq!(parse_title_state("kiro", "x"), None);
    }

    #[test]
    fn notifications() {
        assert_eq!(classify_notification("claude", "Claude needs your permission to use Bash"), Some("attention"));
        assert_eq!(classify_notification("claude", "Claude is waiting for your input"), Some("idle"));
        assert_eq!(classify_notification("claude", "hello"), None);
        assert_eq!(classify_notification("codex", "Approval requested: rm"), Some("attention"));
        assert_eq!(classify_notification("codex", "done!"), Some("idle"));
        assert_eq!(classify_notification("cursor", ""), None);
        assert_eq!(progress_busy_state("0", true), None);
        assert_eq!(progress_busy_state("3", false), Some("busy"));
    }

    #[test]
    fn launch_bits() {
        assert!(needs_id_detection("claude", false, &json!({"forkFrom": "x"})));
        assert!(!needs_id_detection("claude", true, &json!({})));
        assert_eq!(originator_tag("codex", "ab-12").as_deref(), Some("relay_ab12"));
        assert_eq!(harness_id("nope"), "claude");
    }
}
