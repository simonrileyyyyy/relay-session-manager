// Node-compatible helpers: path.resolve / relative / normalize, fs.realpathSync, error
// messages with Node's codes, String(value), Date parsing and localeCompare. The ported
// code leans on Node's exact semantics for its path-safety checks, so these follow them.
use serde_json::Value;
use std::cmp::Ordering;

#[cfg(windows)]
pub const SEP: char = '\\';
#[cfg(not(windows))]
pub const SEP: char = '/';

fn is_sep(c: char) -> bool {
    if cfg!(windows) { c == '/' || c == '\\' } else { c == '/' }
}

/// A path split into its root ("C:\\", "\\\\server\\share\\", "/", "C:" or "") and segments.
#[derive(Debug, Clone)]
struct Parts {
    root: String,
    absolute: bool,
    segs: Vec<String>,
}

fn split(p: &str) -> Parts {
    #[cfg(windows)]
    {
        let s: String = p.replace('/', "\\");
        let b = s.as_bytes();
        // UNC: \\server\share
        if s.starts_with("\\\\") && !s.starts_with("\\\\?\\") && !s.starts_with("\\\\.\\") {
            let rest = &s[2..];
            let mut it = rest.splitn(3, '\\');
            let server = it.next().unwrap_or("");
            let share = it.next().unwrap_or("");
            if !server.is_empty() && !share.is_empty() {
                let tail = it.next().unwrap_or("");
                return Parts { root: format!("\\\\{server}\\{share}\\"), absolute: true, segs: segs(tail) };
            }
        }
        if let Some(rest) = s.strip_prefix("\\\\?\\").or_else(|| s.strip_prefix("\\\\.\\")) {
            return split(rest);
        }
        if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
            let drive = &s[..2];
            if b.len() >= 3 && b[2] == b'\\' {
                return Parts { root: format!("{drive}\\"), absolute: true, segs: segs(&s[3..]) };
            }
            return Parts { root: drive.to_string(), absolute: false, segs: segs(&s[2..]) };
        }
        if s.starts_with('\\') {
            return Parts { root: "\\".into(), absolute: true, segs: segs(&s[1..]) };
        }
        Parts { root: String::new(), absolute: false, segs: segs(&s) }
    }
    #[cfg(not(windows))]
    {
        if let Some(rest) = p.strip_prefix('/') {
            return Parts { root: "/".into(), absolute: true, segs: segs(rest) };
        }
        Parts { root: String::new(), absolute: false, segs: segs(p) }
    }
}

fn segs(s: &str) -> Vec<String> {
    s.split(is_sep).filter(|x| !x.is_empty()).map(String::from).collect()
}

/// Collapse "." and ".." (".." above an absolute root is dropped, kept on a relative path).
fn collapse(absolute: bool, segs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for s in segs {
        match s.as_str() {
            "." => {}
            ".." => {
                if out.last().map(|l| l != "..").unwrap_or(false) {
                    out.pop();
                } else if !absolute {
                    out.push("..".into());
                }
            }
            _ => out.push(s.clone()),
        }
    }
    out
}

fn join_parts(root: &str, segs: &[String]) -> String {
    let body = segs.join(&SEP.to_string());
    format!("{root}{body}")
}

/// path.isAbsolute
pub fn is_absolute(p: &str) -> bool {
    if p.is_empty() {
        return false;
    }
    #[cfg(windows)]
    {
        let b = p.as_bytes();
        if is_sep(p.chars().next().unwrap()) {
            return true;
        }
        return b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\');
    }
    #[cfg(not(windows))]
    {
        p.starts_with('/')
    }
}

fn cwd_string() -> String {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| SEP.to_string())
}

/// path.resolve(p): absolute, normalised, no trailing separator (except a bare root).
pub fn resolve(p: &str) -> String {
    resolve2(&cwd_string(), p)
}

/// path.resolve(base, p)
pub fn resolve2(base: &str, p: &str) -> String {
    let pp = split(p);
    let full = if pp.absolute {
        pp
    } else {
        let bp = split(&if is_absolute(base) { base.to_string() } else { resolve2(&cwd_string(), base) });
        // "C:foo" on another drive: that drive's root (Node uses the per-drive cwd when known)
        if !pp.root.is_empty() && !bp.root.to_ascii_lowercase().starts_with(&pp.root.to_ascii_lowercase()) {
            Parts { root: format!("{}{}", pp.root, SEP), absolute: true, segs: pp.segs }
        } else {
            let mut s = bp.segs.clone();
            s.extend(pp.segs);
            Parts { root: bp.root, absolute: true, segs: s }
        }
    };
    let segs = collapse(true, &full.segs);
    join_parts(&full.root, &segs)
}


/// path.normalize: like resolve but keeps a relative path relative and a trailing separator.
pub fn normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let parts = split(p);
    let trailing = p.chars().last().map(is_sep).unwrap_or(false);
    let segs = collapse(parts.absolute, &parts.segs);
    let mut out = join_parts(&parts.root, &segs);
    if out.is_empty() {
        out = ".".into();
    }
    if trailing && !segs.is_empty() {
        out.push(SEP);
    }
    out
}

/// path.join(a, b)
pub fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        return normalize(b);
    }
    if b.is_empty() {
        return normalize(a);
    }
    normalize(&format!("{a}{SEP}{b}"))
}

fn eq_seg(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

/// path.relative(from, to)
pub fn relative(from: &str, to: &str) -> String {
    let f = split(&resolve(from));
    let t = split(&resolve(to));
    if !eq_seg(&f.root, &t.root) {
        return resolve(to);
    }
    let mut i = 0;
    while i < f.segs.len() && i < t.segs.len() && eq_seg(&f.segs[i], &t.segs[i]) {
        i += 1;
    }
    let mut out: Vec<String> = (i..f.segs.len()).map(|_| "..".to_string()).collect();
    out.extend(t.segs[i..].iter().cloned());
    out.join(&SEP.to_string())
}

/// path.dirname
pub fn dirname(p: &str) -> String {
    let parts = split(p);
    if parts.segs.is_empty() {
        return if parts.root.is_empty() { ".".into() } else { parts.root };
    }
    let segs = &parts.segs[..parts.segs.len() - 1];
    let out = join_parts(&parts.root, segs);
    if out.is_empty() { ".".into() } else { out }
}

/// path.basename
pub fn basename(p: &str) -> String {
    split(p).segs.last().cloned().unwrap_or_default()
}

/// path.extname
pub fn extname(p: &str) -> String {
    let b = basename(p);
    match b.rfind('.') {
        Some(0) | None => String::new(),
        Some(i) => b[i..].to_string(),
    }
}

/// project-files.js isWithinRoot: root itself or anything below it.
pub fn is_within_root(root: &str, target: &str) -> bool {
    let rel = relative(root, target);
    rel.is_empty() || (rel != ".." && !rel.starts_with(&format!("..{SEP}")) && !is_absolute(&rel))
}

/// fs.realpathSync (Windows: without the \\?\ prefix).
pub fn realpath(p: &str) -> Result<String, NodeErr> {
    let target = if p.is_empty() { cwd_string() } else { p.to_string() };
    std::fs::canonicalize(&target)
        .map(|r| crate::m_core::strip_verbatim(r).to_string_lossy().into_owned())
        .map_err(|e| NodeErr::io(&e, "realpath", &target))
}

/// projects.js realOrResolved: realpath of the longest existing ancestor, the rest joined back on.
pub fn real_or_resolved(p: &str) -> String {
    let resolved = resolve(p);
    let mut current = resolved.clone();
    let mut tail: Vec<String> = vec![];
    loop {
        if let Ok(r) = realpath(&current) {
            let mut out = r;
            for t in tail.iter().rev() {
                out = join(&out, t);
            }
            return out;
        }
        let parent = dirname(&current);
        if parent == current {
            return resolved;
        }
        tail.push(basename(&current));
        current = parent;
    }
}

/// projects.js isInside (string prefix, as in the JS).
pub fn is_inside(child: &str, parent: &str) -> bool {
    if child == parent {
        return true;
    }
    if parent.ends_with(SEP) { child.starts_with(parent) } else { child.starts_with(&format!("{parent}{SEP}")) }
}

pub fn is_directory(p: &str) -> bool {
    !p.is_empty() && std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

pub fn exists(p: &str) -> bool {
    !p.is_empty() && std::fs::metadata(p).is_ok()
}

pub fn home() -> String {
    crate::util::home().to_string_lossy().into_owned()
}

/// An error with Node's message and code, e.g. "ENOENT: no such file or directory, stat 'x'".
#[derive(Debug, Clone)]
pub struct NodeErr {
    pub message: String,
    pub code: Option<String>,
}
impl NodeErr {
    pub fn msg(m: impl Into<String>) -> Self {
        NodeErr { message: m.into(), code: None }
    }
    pub fn with_code(m: impl Into<String>, code: &str) -> Self {
        NodeErr { message: m.into(), code: Some(code.into()) }
    }
    pub fn io(e: &std::io::Error, syscall: &str, path: &str) -> Self {
        use std::io::ErrorKind as K;
        let (code, text) = match e.kind() {
            K::NotFound => ("ENOENT", "no such file or directory"),
            K::PermissionDenied => ("EPERM", "operation not permitted"),
            K::AlreadyExists => ("EEXIST", "file already exists"),
            K::IsADirectory => ("EISDIR", "illegal operation on a directory"),
            K::NotADirectory => ("ENOTDIR", "not a directory"),
            K::DirectoryNotEmpty => ("ENOTEMPTY", "directory not empty"),
            K::ResourceBusy => ("EBUSY", "resource busy or locked"),
            K::InvalidInput | K::InvalidFilename => ("EINVAL", "invalid argument"),
            _ => ("EIO", ""),
        };
        let text = if text.is_empty() { e.to_string() } else { text.to_string() };
        NodeErr { message: format!("{code}: {text}, {syscall} '{path}'"), code: Some(code.into()) }
    }
}
impl std::fmt::Display for NodeErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl From<String> for NodeErr {
    fn from(s: String) -> Self {
        NodeErr::msg(s)
    }
}
impl From<&str> for NodeErr {
    fn from(s: &str) -> Self {
        NodeErr::msg(s)
    }
}

/// JavaScript String(value)
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        Value::Number(n) => js_number(n.as_f64().unwrap_or(0.0)),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { js_string(x) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

pub fn js_number(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else if f == f.trunc() && f.abs() < 1e21 {
        format!("{}", f as i64)
    } else {
        format!("{f}")
    }
}

/// JavaScript Number(value) (NaN when not numeric).
pub fn js_to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => if *b { 1.0 } else { 0.0 },
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i64::from_str_radix(h, 16).map(|x| x as f64).unwrap_or(f64::NAN)
            } else if t == "Infinity" || t == "+Infinity" {
                f64::INFINITY
            } else if t == "-Infinity" {
                f64::NEG_INFINITY
            } else if t.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) {
                t.parse().unwrap_or(f64::NAN)
            } else {
                f64::NAN
            }
        }
        Value::Array(a) if a.is_empty() => 0.0,
        Value::Array(a) if a.len() == 1 => js_to_number(&a[0]),
        _ => f64::NAN,
    }
}

/// Date.parse for the forms the app writes and reads (ISO 8601 / RFC 3339, date-only as UTC,
/// date-time without zone as local time). Milliseconds since the epoch, None when invalid.
pub fn date_parse(s: &str) -> Option<i64> {
    use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
    let t = s.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Some(d.timestamp_millis());
    }
    if let Ok(d) = DateTime::parse_from_rfc2822(t) {
        return Some(d.timestamp_millis());
    }
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(t, f) {
            return Local.from_local_datetime(&d).earliest().map(|x| x.timestamp_millis());
        }
    }
    None
}

/// new Date(ms).toISOString()
pub fn iso_from_ms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn mtime_ms(m: &std::fs::Metadata) -> f64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

pub fn birthtime_ms(m: &std::fs::Metadata) -> f64 {
    m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

/// UTF-16 length, as JavaScript's String length.
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JavaScript's `<` on strings (UTF-16 code units).
pub fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

// --- localeCompare (an approximation of ICU's root collation) ---
//
// Primary: punctuation and symbols before digits before letters, letters without case or
// accents; then accents; then case (lowercase first). Good enough for file and project names.

fn primary_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() {
        if c.is_numeric() { 2 } else { 3 }
    } else {
        1
    }
}

fn fold(c: char) -> char {
    let l = c.to_lowercase().next().unwrap_or(c);
    match l {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        _ => l,
    }
}

fn primary_cmp(a: &[char], b: &[char]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let o = primary_class(*x).cmp(&primary_class(*y)).then_with(|| fold(*x).cmp(&fold(*y)));
        if o != Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

fn tertiary_cmp(a: &[char], b: &[char]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let lx = x.to_lowercase().next().unwrap_or(*x);
        let ly = y.to_lowercase().next().unwrap_or(*y);
        // accents (secondary) before case (tertiary)
        if lx != ly {
            return lx.cmp(&ly);
        }
        if x != y {
            // lowercase first
            return if x.is_lowercase() { Ordering::Less } else { Ordering::Greater };
        }
    }
    Ordering::Equal
}

/// a.localeCompare(b)
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    primary_cmp(&ac, &bc).then_with(|| tertiary_cmp(&ac, &bc))
}

/// a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' })
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0, 0);
    while i < ac.len() && j < bc.len() {
        let (x, y) = (ac[i], bc[j]);
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let si = i;
            while i < ac.len() && ac[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < bc.len() && bc[j].is_ascii_digit() {
                j += 1;
            }
            let na: String = ac[si..i].iter().collect::<String>();
            let nb: String = bc[sj..j].iter().collect::<String>();
            let na = na.trim_start_matches('0');
            let nb = nb.trim_start_matches('0');
            let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if o != Ordering::Equal {
                return o;
            }
            continue;
        }
        let o = primary_class(x).cmp(&primary_class(y)).then_with(|| fold(x).cmp(&fold(y)));
        if o != Ordering::Equal {
            return o;
        }
        i += 1;
        j += 1;
    }
    (ac.len() - i).cmp(&(bc.len() - j))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn win_paths() {
        assert_eq!(resolve("C:/a/b/../c/"), "C:\\a\\c");
        assert_eq!(resolve("C:\\"), "C:\\");
        assert_eq!(resolve2("C:\\root", "..\\x"), "C:\\x");
        assert_eq!(relative("C:\\a\\b", "C:\\a\\b\\c\\d"), "c\\d");
        assert_eq!(relative("C:\\a\\b", "c:\\A\\B"), "");
        assert_eq!(relative("C:\\a\\b", "C:\\a\\x"), "..\\x");
        assert_eq!(relative("C:\\a", "D:\\a"), "D:\\a");
        assert!(is_within_root("C:\\a", "C:\\a\\b"));
        assert!(is_within_root("C:\\a", "C:\\a"));
        assert!(!is_within_root("C:\\a", "C:\\ab"));
        assert!(!is_within_root("C:\\a", "D:\\a"));
        assert_eq!(dirname("C:\\a\\b"), "C:\\a");
        assert_eq!(dirname("C:\\a"), "C:\\");
        assert_eq!(dirname("C:\\"), "C:\\");
        assert_eq!(normalize("c:/x/./y/"), "c:\\x\\y\\");
        assert_eq!(join("C:/top", "src/a.ts"), "C:\\top\\src\\a.ts");
        assert!(is_absolute("\\x"));
        assert!(!is_absolute("C:x"));
        assert_eq!(extname("a.tar.gz"), ".gz");
        assert_eq!(extname(".env"), "");
    }

    #[test]
    fn collation() {
        assert_eq!(natural_cmp("file2", "file10"), Ordering::Less);
        assert_eq!(natural_cmp("B", "a"), Ordering::Greater);
        assert_eq!(natural_cmp("a", "A"), Ordering::Equal);
        assert_eq!(locale_cmp("a", "B"), Ordering::Less);
        assert_eq!(locale_cmp("a", "A"), Ordering::Less);
        assert_eq!(locale_cmp("_x", "a"), Ordering::Less);
    }
}
