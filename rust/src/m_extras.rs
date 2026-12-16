// Claude extras: plugins, skills, slash commands, subagents, hooks, MCP servers, the custom font,
// plans, memory files and account usage (main.js "Relay: skills & plugins" and friends,
// src/claude-auth.js, src/codex-auth.js).
mod cli;
mod library;
pub(crate) mod notes;
mod usage;

use crate::util::{Args, R};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    cli::handle(ch, a)
        .or_else(|| library::handle(ch, a))
        .or_else(|| notes::handle(ch, a))
        .or_else(|| usage::handle(ch, a))
}

/// JavaScript `String(v || '')`.
fn jstr(v: &Value) -> String {
    if !crate::util::truthy(v) {
        return String::new();
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        Value::Bool(b) => b.to_string(),
        Value::Array(x) => x.iter().map(|e| if e.is_null() { String::new() } else { jstr(e) }).collect::<Vec<_>>().join(","),
        _ => "[object Object]".into(),
    }
}

/// JavaScript String.prototype.trim (also drops the BOM, which Rust's trim keeps).
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// Node's path.resolve for one argument: absolute, with `.` and `..` folded.
fn resolve(p: &str) -> PathBuf {
    let pb = PathBuf::from(p);
    let abs = if pb.is_absolute() { pb } else { std::env::current_dir().unwrap_or_default().join(pb) };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A file as text, like fs.readFileSync(f, 'utf8') (bad bytes become U+FFFD, a BOM is kept).
fn read_text(p: &Path) -> std::io::Result<String> {
    let b = std::fs::read(p)?;
    Ok(match String::from_utf8(b) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// Date.prototype.toISOString of a file time.
fn iso(t: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// main.js harnessEnabled(id): not listed in Settings' disabledHarnesses.
fn harness_enabled(id: &str) -> bool {
    let g = crate::m_db::global();
    !g.get("disabledHarnesses").and_then(|x| x.as_array()).map(|l| l.iter().any(|x| x.as_str() == Some(id))).unwrap_or(false)
}

/// Last `n` characters, like str.slice(-n).
fn tail_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n { s.to_string() } else { s.chars().skip(count - n).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jstr_like_js() {
        assert_eq!(jstr(&json!(null)), "");
        assert_eq!(jstr(&json!(0)), "");
        assert_eq!(jstr(&json!("")), "");
        assert_eq!(jstr(&json!("a b")), "a b");
        assert_eq!(jstr(&json!(12)), "12");
        assert_eq!(jstr(&json!(1.5)), "1.5");
        assert_eq!(jstr(&json!({"a":1})), "[object Object]");
    }

    #[test]
    fn resolve_folds_dots() {
        let base = if cfg!(windows) { "C:\\a\\b" } else { "/a/b" };
        let r = resolve(&format!("{base}/../c/./d.md"));
        let want = if cfg!(windows) { "C:\\a\\c\\d.md" } else { "/a/c/d.md" };
        assert_eq!(r.to_string_lossy(), want);
    }

    #[test]
    fn tail_and_trim() {
        assert_eq!(tail_chars("abcdef", 3), "def");
        assert_eq!(tail_chars("ab", 3), "ab");
        assert_eq!(js_trim("\u{FEFF} x \r\n"), "x");
    }
}
