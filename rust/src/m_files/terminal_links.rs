// terminal-file-links.js: turn a file reference printed in a terminal ("src/a.ts:12:3",
// "C:\x\y.md", "file:///...", "vscode://file/...") into files that exist. Only local files and
// known editor URIs are parsed; a URI is never handed to a shell.
use crate::m_projects::node;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};

const EDITOR_SCHEMES: [&str; 4] = ["vscode:", "vscode-insiders:", "cursor:", "windsurf:"];

static LOC_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?::(\d+)(?::(\d+))?|#L(\d+)(?:C(\d+))?(?:-L?\d+(?:C\d+)?)?)$").unwrap());
static SCHEME_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^([a-z][a-z\d+.-]*:)").unwrap());
static DRIVE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z]:[/\\]").unwrap());
static NAME_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[^:/\\]+:\d+(?::\d+)?$").unwrap());
static DRIVE_REL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z]:[^/\\]").unwrap());
static FILE_URL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^file://(?:localhost)?/").unwrap());
static WIN_URL_DRIVE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^/([a-z]:[/\\])").unwrap());

#[derive(Clone, Debug, PartialEq)]
pub struct Loc {
    pub path: String,
    pub line: Option<u64>,
    pub column: Option<u64>,
}

fn has_control(s: &str) -> bool {
    s.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f)
}

fn safe_int(s: &str) -> Option<u64> {
    let f: f64 = s.parse().ok()?;
    if f.fract() != 0.0 || f > 9007199254740991.0 {
        return None;
    }
    Some(f as u64)
}

pub fn split_file_location(value: &str) -> Loc {
    let whole = Loc { path: value.to_string(), line: None, column: None };
    let Some(c) = LOC_RE.captures(value) else { return whole };
    let line = c.get(1).or(c.get(3)).and_then(|m| safe_int(m.as_str()));
    let column = match c.get(2).or(c.get(4)) {
        Some(m) => safe_int(m.as_str()),
        None => Some(1),
    };
    match (line, column) {
        (Some(l), Some(col)) if l >= 1 && col >= 1 => Loc { path: value[..c.get(0).unwrap().start()].to_string(), line: Some(l), column: Some(col) },
        _ => whole,
    }
}

fn is_abs(p: &str) -> bool {
    node::is_absolute(p)
}

/// Candidates for one reference: { filePath, line?, column? }.
pub fn parse_reference(reference: &str, cwd: Option<&str>) -> Vec<Loc> {
    let win = cfg!(windows);
    if reference.is_empty() || node::js_len(reference) > 4096 || has_control(reference) {
        return vec![];
    }
    let mut value = reference.to_string();
    let mut uri_loc: Option<Loc> = None;
    let scheme = SCHEME_RE.captures(&value).map(|c| c[1].to_lowercase());
    // A drive letter is a path, not a URI scheme.
    if let Some(scheme) = scheme {
        if !DRIVE_RE.is_match(&value) && !NAME_LINE_RE.is_match(&value) {
            if scheme != "file:" && !EDITOR_SCHEMES.contains(&scheme.as_str()) {
                return vec![];
            }
            let Ok(url) = tauri::Url::parse(&value) else { return vec![] };
            if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
                return vec![];
            }
            if let Some(h) = url.fragment() {
                let hash = format!("#{h}");
                let l = split_file_location(&hash);
                if l.line.is_some() {
                    uri_loc = Some(l);
                }
            }
            if url.query().map(|q| !q.is_empty()).unwrap_or(false) {
                return vec![];
            }
            if scheme == "file:" {
                if !FILE_URL_RE.is_match(reference) {
                    return vec![];
                }
                if url.host_str().map(|h| !h.is_empty() && h != "localhost").unwrap_or(false) {
                    return vec![];
                }
                match file_url_to_path(url.path(), win) {
                    Some(p) => value = p,
                    None => return vec![],
                }
            } else {
                if url.host_str() != Some("file") {
                    return vec![];
                }
                let Ok(decoded) = crate::m_files::preview_assets::decode_uri_component(url.path()) else { return vec![] };
                value = decoded;
                if win {
                    value = WIN_URL_DRIVE_RE.replace(&value, "$1").into_owned();
                }
            }
        }
    }
    if has_control(&value) || value.starts_with("//") || value.starts_with("\\\\") || value.starts_with("/\\") || value.starts_with("\\/") {
        return vec![];
    }
    if value.starts_with("~/") || (win && value.starts_with("~\\")) {
        value = node::join(&node::home(), &value[2..]);
    }
    let location = split_file_location(&value);
    let mut candidates = vec![Loc { path: value.clone(), line: None, column: None }];
    if location.path != value {
        candidates.push(location);
    }
    let mut out = vec![];
    for mut c in candidates {
        if c.path.is_empty() {
            continue;
        }
        if !win && DRIVE_RE.is_match(&c.path) {
            continue;
        }
        if win && DRIVE_REL_RE.is_match(&c.path) {
            continue;
        }
        if !is_abs(&c.path) {
            let Some(base) = cwd.filter(|b| is_abs(b)) else { continue };
            if c.path.starts_with('~') {
                continue;
            }
            c.path = node::resolve2(base, &c.path);
        }
        if win && !DRIVE_RE.is_match(&c.path) {
            continue;
        }
        let fp = node::normalize(&c.path);
        if fp.starts_with("//") || fp.starts_with("\\\\") || fp.starts_with("/\\") || fp.starts_with("\\/") {
            continue;
        }
        let (mut line, mut column) = (c.line, c.column);
        if let Some(u) = &uri_loc {
            line = u.line;
            column = u.column;
        }
        out.push(Loc { path: fp, line, column });
    }
    out
}

/// url.fileURLToPath for the current platform (None where Node throws).
fn file_url_to_path(pathname: &str, win: bool) -> Option<String> {
    if win {
        let lower = pathname.to_ascii_lowercase();
        if lower.contains("%2f") || lower.contains("%5c") {
            return None;
        }
        let p = crate::m_files::preview_assets::decode_uri_component(&pathname.replace('/', "\\")).ok()?;
        let b = p.as_bytes();
        // "\C:\..." -> "C:\..."
        if b.len() < 3 || !b[1].is_ascii_alphabetic() || b[2] != b':' {
            return None;
        }
        Some(p[1..].to_string())
    } else {
        if pathname.to_ascii_lowercase().contains("%2f") {
            return None;
        }
        crate::m_files::preview_assets::decode_uri_component(pathname).ok()
    }
}

fn loc_json(l: &Loc) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("filePath".into(), json!(l.path));
    if let Some(line) = l.line {
        m.insert("line".into(), json!(line));
        m.insert("column".into(), json!(l.column));
    }
    m
}

/// resolve-terminal-files: one result per reference: the file ({filePath, line?, column?,
/// mtimeMs, size}), a choice between the session folder and the project folder
/// ({choices: [...]}) or null.
pub fn resolve_terminal_files(references: &Value, context: &Value) -> Value {
    let Some(list) = references.as_array() else { return json!([]) };
    if list.len() > 32 {
        return json!([]);
    }
    let bases = [(context.get("cwd"), "Session working directory"), (context.get("projectRoot"), "Project folder")];
    let one = |reference: &Value| -> Value {
        let Some(r) = reference.as_str() else { return Value::Null };
        for c in parse_reference(r, None) {
            if let Ok(m) = std::fs::metadata(&c.path) {
                if m.is_file() {
                    let mut o = loc_json(&c);
                    o.insert("mtimeMs".into(), json!(node::mtime_ms(&m)));
                    o.insert("size".into(), json!(m.len()));
                    return Value::Object(o);
                }
            }
        }
        let mut choices: Vec<(String, Map<String, Value>)> = vec![];
        for (base, label) in bases.iter() {
            let Some(Value::String(b)) = base else { continue };
            if !is_abs(b) {
                continue;
            }
            for c in parse_reference(r, Some(b)) {
                match std::fs::metadata(&c.path) {
                    Ok(m) if m.is_file() => {}
                    _ => continue,
                }
                let Ok(real) = node::realpath(&c.path) else { continue };
                if !choices.iter().any(|(rp, _)| *rp == real) {
                    let mut o = loc_json(&c);
                    o.insert("label".into(), json!(label));
                    choices.push((real, o));
                }
                break;
            }
        }
        let targets: Vec<Value> = choices.into_iter().map(|(_, o)| Value::Object(o)).collect();
        if targets.len() > 1 {
            json!({ "choices": targets })
        } else {
            targets.into_iter().next().unwrap_or(Value::Null)
        }
    };
    Value::Array(list.iter().map(one).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations() {
        assert_eq!(split_file_location("a.ts:12:3"), Loc { path: "a.ts".into(), line: Some(12), column: Some(3) });
        assert_eq!(split_file_location("a.ts:12"), Loc { path: "a.ts".into(), line: Some(12), column: Some(1) });
        assert_eq!(split_file_location("a.md#L10C2-L12"), Loc { path: "a.md".into(), line: Some(10), column: Some(2) });
        assert_eq!(split_file_location("a.ts:0").line, None);
        assert_eq!(split_file_location("a.ts:99999999999999999999").line, None);
    }

    #[test]
    #[cfg(windows)]
    fn references() {
        let r = parse_reference("C:\\x\\y.ts:3", None);
        assert_eq!(r.len(), 2);
        assert_eq!(r[1].path, "C:\\x\\y.ts");
        assert_eq!(r[1].line, Some(3));
        assert!(parse_reference("https://x.com/a", None).is_empty());
        assert!(parse_reference("c:foo", None).is_empty());
        assert!(parse_reference("\\\\server\\share\\x", None).is_empty());
        let f = parse_reference("file:///C:/a%20b/c.txt#L4", None);
        assert_eq!(f[0].path, "C:\\a b\\c.txt");
        assert_eq!(f[0].line, Some(4));
        let v = parse_reference("vscode://file/c:/p/q.rs:7:2", None);
        assert_eq!(v.last().unwrap().path, "c:\\p\\q.rs");
        assert_eq!(v.last().unwrap().line, Some(7));
        assert!(parse_reference("file://evil/x", None).is_empty());
        let rel = parse_reference("src/a.ts:5", Some("C:\\proj"));
        assert_eq!(rel[1].path, "C:\\proj\\src\\a.ts");
        assert!(parse_reference("src/a.ts", None).is_empty());
        assert_eq!(parse_reference("foo.ts:12", Some("C:\\p"))[1].path, "C:\\p\\foo.ts");
    }
}
