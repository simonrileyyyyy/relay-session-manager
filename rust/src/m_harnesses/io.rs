// Shared transcript readers and JavaScript-compatible helpers for the harnesses
// (port of src/harnesses/io.js and src/jsonl-scan.js).
//
// Newer CLIs compress finished transcripts (codex writes rollout-*.jsonl.zst),
// so every reader goes through these instead of std::fs directly.
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_TEXT: usize = 256 * 1024 * 1024;
const CHUNK_BYTES: usize = 256 * 1024;

// ---------- JavaScript-compatible helpers ----------

/// JavaScript truthiness of a JSON value.
pub fn truthy(v: Option<&Value>) -> bool {
    v.map(crate::util::truthy).unwrap_or(false)
}

/// A field as a string when it is a non-empty string (`x.f` used as a truthy string).
pub fn tstr<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
        _ => None,
    }
}

/// A field as a string when it is a string (possibly empty).
pub fn sstr<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// JS `Number(x)` for a JSON value (NaN when not a number).
pub fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse::<f64>().unwrap_or(f64::NAN) }
        }
        Some(Value::Bool(b)) => if *b { 1.0 } else { 0.0 },
        Some(Value::Null) => 0.0,
        None => f64::NAN,
        _ => f64::NAN,
    }
}

/// A finite number as JSON (integers stay integers, like JSON.stringify).
pub fn jnum(x: f64) -> Value {
    if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.007_199_254_740_992e15 {
        Value::from(x as i64)
    } else if x.is_finite() {
        Value::from(x)
    } else {
        Value::Null
    }
}

/// JS Number → String for the values that matter here.
pub fn js_num_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.fract() == 0.0 && x.abs() < 1e21 {
        // shortest round-trip digits, padded with zeros (JS never prints the exact binary value)
        let e = format!("{:e}", x.abs());
        let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
        let mut s = digits.clone();
        let want = (exp + 1) as usize;
        while s.len() < want {
            s.push('0');
        }
        s.truncate(want.max(1));
        return if x < 0.0 { format!("-{s}") } else { s };
    }
    format!("{x}")
}

/// JS `String(v)`.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map(js_num_string).unwrap_or_else(|| n.to_string()),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                o => js_string(o),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(x == null ? '' : x)`
pub fn js_string_or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) => js_string(x),
    }
}

/// Length in UTF-16 code units, like JS `.length`.
pub fn len16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)` counted in UTF-16 code units. A surrogate pair cut in half
/// leaves a lone surrogate in JS, which becomes U+FFFD once encoded.
pub fn slice16(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let l = c.len_utf16();
        if used + l > n {
            if used < n {
                out.push('\u{FFFD}');
            }
            break;
        }
        used += l;
        out.push(c);
    }
    out
}

/// JS `.trim()` (Rust's trim covers the same whitespace closely enough).
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// `new Date(ms).toISOString()`
pub fn iso_ms(ms: f64) -> String {
    let ms = if ms.is_finite() { ms.trunc() as i64 } else { 0 };
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms).unwrap_or_default();
    dt.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// `Date.parse(s)`: ISO strings (with or without zone), dates, and a few common forms.
pub fn date_parse(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp_millis() as f64);
    }
    if let Ok(d) = chrono::DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z") {
        return Some(d.timestamp_millis() as f64);
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(n) = chrono::NaiveDateTime::parse_from_str(s, f) {
            // no zone: JS reads a date-time as local time
            use chrono::TimeZone;
            if let Some(d) = chrono::Local.from_local_datetime(&n).earliest() {
                return Some(d.timestamp_millis() as f64);
            }
        }
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis() as f64);
    }
    if let Ok(d) = chrono::DateTime::parse_from_rfc2822(s) {
        return Some(d.timestamp_millis() as f64);
    }
    None
}

/// path.resolve(a) === path.resolve(b), case-insensitively (the harnesses' `same`).
pub fn same_dir(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => {
            norm_abs(a).to_lowercase() == norm_abs(b).to_lowercase()
        }
        _ => false,
    }
}

/// path.resolve(p) as a string.
pub fn norm_abs(p: &str) -> String {
    let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    resolve(&cwd, p)
}

#[cfg(windows)]
const SEP: char = '\\';
#[cfg(not(windows))]
const SEP: char = '/';

/// path.normalize for this platform.
pub fn normalize(p: &str) -> String {
    #[cfg(windows)]
    {
        let s = p.replace('/', "\\");
        // prefix: drive "C:" or UNC "\\server\share"
        let (prefix, rest) = if s.len() >= 2 && s.as_bytes()[1] == b':' {
            (s[..2].to_string(), &s[2..])
        } else if let Some(r) = s.strip_prefix("\\\\") {
            let mut it = r.splitn(3, '\\');
            let server = it.next().unwrap_or("");
            let share = it.next().unwrap_or("");
            let rest = it.next().unwrap_or("");
            (format!("\\\\{server}\\{share}"), if rest.is_empty() { "" } else { &s[s.len() - rest.len() - 1..] })
        } else {
            (String::new(), s.as_str())
        };
        let absolute = rest.starts_with('\\');
        let mut out: Vec<&str> = Vec::new();
        for part in rest.split('\\') {
            match part {
                "" | "." => {}
                ".." => {
                    if out.last().map(|l| *l != "..").unwrap_or(false) {
                        out.pop();
                    } else if !absolute {
                        out.push("..");
                    }
                }
                x => out.push(x),
            }
        }
        let trailing = rest.ends_with('\\') && !out.is_empty();
        let mut r = prefix;
        if absolute {
            r.push('\\');
        }
        r.push_str(&out.join("\\"));
        if trailing {
            r.push('\\');
        }
        if r.is_empty() {
            r.push('.');
        }
        r
    }
    #[cfg(not(windows))]
    {
        let absolute = p.starts_with('/');
        let mut out: Vec<&str> = Vec::new();
        for part in p.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if out.last().map(|l| *l != "..").unwrap_or(false) {
                        out.pop();
                    } else if !absolute {
                        out.push("..");
                    }
                }
                x => out.push(x),
            }
        }
        let trailing = p.ends_with('/') && !out.is_empty();
        let mut r = String::new();
        if absolute {
            r.push('/');
        }
        r.push_str(&out.join("/"));
        if trailing {
            r.push('/');
        }
        if r.is_empty() {
            r.push('.');
        }
        r
    }
}

/// Is `p` absolute (path.isAbsolute)?
pub fn is_absolute(p: &str) -> bool {
    #[cfg(windows)]
    {
        let b = p.as_bytes();
        p.starts_with('/') || p.starts_with('\\') || (b.len() >= 3 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
    }
    #[cfg(not(windows))]
    {
        p.starts_with('/')
    }
}

/// path.resolve(base, p) without a trailing separator.
pub fn resolve(base: &str, p: &str) -> String {
    #[cfg(windows)]
    let joined = {
        let b = p.as_bytes();
        if b.len() >= 3 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
            p.to_string()
        } else if p.starts_with("\\\\") || p.starts_with("//") {
            p.to_string()
        } else if p.starts_with('\\') || p.starts_with('/') {
            // root-relative: the drive of the base
            let bb = base.as_bytes();
            if bb.len() >= 2 && bb[1] == b':' { format!("{}{}", &base[..2], p) } else { p.to_string() }
        } else if p.is_empty() {
            base.to_string()
        } else {
            format!("{base}\\{p}")
        }
    };
    #[cfg(not(windows))]
    let joined = if p.starts_with('/') { p.to_string() } else if p.is_empty() { base.to_string() } else { format!("{base}/{p}") };
    let mut n = normalize(&joined);
    while n.len() > 1 && n.ends_with(SEP) && !(cfg!(windows) && n.len() == 3 && n.as_bytes()[1] == b':') {
        n.pop();
    }
    n
}

/// path.relative(from, to) (case-insensitive on Windows).
pub fn relative(from: &str, to: &str) -> String {
    let f = norm_abs(from);
    let t = norm_abs(to);
    let fp: Vec<&str> = f.split(SEP).filter(|s| !s.is_empty()).collect();
    let tp: Vec<&str> = t.split(SEP).filter(|s| !s.is_empty()).collect();
    let eq = |a: &str, b: &str| if cfg!(windows) { a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase() } else { a == b };
    if cfg!(windows) && !fp.is_empty() && !tp.is_empty() && !eq(fp[0], tp[0]) {
        return t; // different drives
    }
    let mut i = 0;
    while i < fp.len() && i < tp.len() && eq(fp[i], tp[i]) {
        i += 1;
    }
    let mut parts: Vec<&str> = Vec::new();
    for _ in i..fp.len() {
        parts.push("..");
    }
    parts.extend_from_slice(&tp[i..]);
    parts.join(&SEP.to_string())
}

// ---------- File stat (real or virtual) ----------

#[derive(Clone, Debug)]
pub struct FStat {
    pub mtime_ms: f64,
    pub birth_ms: f64,
    pub size: u64,
}
impl FStat {
    /// `stat.mtime.toISOString()`: Node builds the Date from the rounded milliseconds
    /// (unlike `new Date(stat.mtimeMs)`, which truncates).
    pub fn mtime_iso(&self) -> String {
        iso_ms(self.mtime_ms.round())
    }
    /// `stat.birthtime.toISOString()` (rounded, like mtime_iso).
    pub fn birth_iso(&self) -> String {
        iso_ms(self.birth_ms.round())
    }
}

pub fn time_ms(t: std::io::Result<SystemTime>) -> f64 {
    match t {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as f64 * 1e3 + d.subsec_nanos() as f64 / 1e6,
            Err(e) => -(e.duration().as_secs_f64() * 1e3),
        },
        Err(_) => 0.0,
    }
}

pub fn meta_stat(m: &std::fs::Metadata) -> FStat {
    FStat { mtime_ms: time_ms(m.modified()), birth_ms: time_ms(m.created()), size: m.len() }
}

/// fs.statSync on a real path.
pub fn fs_stat(p: &Path) -> Option<FStat> {
    std::fs::metadata(p).ok().map(|m| meta_stat(&m))
}

/// statOf: a transcript path, real or virtual. None when missing.
pub fn stat_of(file: &str) -> Option<FStat> {
    for h in super::all() {
        if let Some(r) = h.virtual_stat(file) {
            return r;
        }
    }
    fs_stat(Path::new(file))
}

/// Index stamp for a folder that belongs to a virtual agent, else None.
pub fn folder_mtime(dir: &Path) -> Option<f64> {
    for h in super::all() {
        if let Some(m) = h.virtual_folder_mtime(dir) {
            return Some(m);
        }
    }
    None
}

/// Does `dir` resolve to the same path as `root`?
pub fn same_path(dir: &Path, root: &Path) -> bool {
    norm_abs(&dir.to_string_lossy()) == norm_abs(&root.to_string_lossy())
}

/// "dev:ino" as Node prints them for a file, used to tell an atomic replacement apart.
pub fn dev_ino(f: &File) -> String {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) };
        if ok == 0 {
            return "0:0".into();
        }
        let ino = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
        format!("{}:{}", info.dwVolumeSerialNumber, js_num_string(ino as f64))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match f.metadata() {
            Ok(m) => format!("{}:{}", js_num_string(m.dev() as f64), js_num_string(m.ino() as f64)),
            Err(_) => "0:0".into(),
        }
    }
}

// ---------- Readers ----------

fn is_zst(p: &str) -> bool {
    p.to_ascii_lowercase().ends_with(".zst")
}

/// Whole file as text; transparently zstd-decompresses *.zst (capped like the JS).
pub fn read_text(file: &str) -> Result<String, String> {
    if is_zst(file) {
        let f = File::open(file).map_err(|e| e.to_string())?;
        let dec = zstd::stream::read::Decoder::new(f).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        dec.take(MAX_TEXT as u64 + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        if buf.len() > MAX_TEXT {
            return Err("zstd output too large".into());
        }
        return Ok(String::from_utf8_lossy(&buf).into_owned());
    }
    let b = std::fs::read(file).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// Call `on_line` for each line of a (possibly compressed) text file, streaming.
/// Lines are split on '\n' exactly as `text.split('\n')` does (the last piece included).
pub fn for_each_line(file: &str, mut on_line: impl FnMut(&str)) -> Result<(), String> {
    let f = File::open(file).map_err(|e| e.to_string())?;
    let mut r: Box<dyn BufRead> = if is_zst(file) {
        Box::new(BufReader::new(zstd::stream::read::Decoder::new(f).map_err(|e| e.to_string())?.take(MAX_TEXT as u64)))
    } else {
        Box::new(BufReader::with_capacity(CHUNK_BYTES, f))
    };
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = r.read_until(b'\n', &mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        let ends_nl = buf.last() == Some(&b'\n');
        if ends_nl {
            buf.pop();
        }
        on_line(&String::from_utf8_lossy(&buf));
        if !ends_nl {
            return Ok(());
        }
    }
    on_line(""); // split('\n') always yields a last piece
    Ok(())
}

/// The first `bytes` of a file as text (decompressing *.zst first).
pub fn read_head(file: &str, bytes: usize) -> Result<String, String> {
    let mut f = File::open(file).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(bytes.min(1 << 20));
    if is_zst(file) {
        let dec = zstd::stream::read::Decoder::new(f).map_err(|e| e.to_string())?;
        dec.take(bytes as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    } else {
        (&mut f).take(bytes as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Every JSON line of a .jsonl / .jsonl.zst file, bad lines skipped.
pub fn read_jsonl(file: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for_each_line(file, |line| {
        if trim(line).is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            out.push(v);
        }
    })?;
    Ok(out)
}

/// Parse a whole .json file, or None.
pub fn read_json(file: &Path) -> Option<Value> {
    let t = read_text(&file.to_string_lossy()).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{FEFF}')).ok()
}

/// Can this JSON text have the key `quoted_key` (given with its quotes, plain ASCII letters)?
/// Only if the text contains it as is, or contains a `\u` escape that could spell it.
pub fn may_have_key(text: &[u8], quoted_key: &[u8]) -> bool {
    memchr::memmem::find(text, quoted_key).is_some() || memchr::memmem::find(text, b"\\u").is_some()
}

/// JSON.parse of one line (whitespace around it allowed).
pub fn parse(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok()
}

pub struct Scan {
    pub consumed: u64,
    pub read: u64,
    pub tail: String,
    pub stopped: bool,
}

/// Walk the complete lines of a file from `start`, holding at most one chunk (plus the
/// current line) in memory. `on_line` returns false to stop. Reads only through `end`.
/// `consumed` is just past the last complete line; `tail` is the trailing partial line.
pub fn scan_lines(f: &mut File, start: u64, end: u64, mut on_line: impl FnMut(&str) -> bool) -> Result<Scan, String> {
    let mut consumed = start;
    let mut read = 0u64;
    let mut pending: Vec<u8> = Vec::new();
    let mut pos = start;
    let mut buf = vec![0u8; CHUNK_BYTES];
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    while pos < end {
        let want = ((end - pos) as usize).min(CHUNK_BYTES);
        let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("JSONL file truncated during scan".into());
        }
        read += n as u64;
        let data = &buf[..n];
        let mut from = 0;
        while let Some(i) = memchr::memchr(b'\n', &data[from..]) {
            let nl = from + i;
            // borrowed when the line is valid UTF-8 (no copy of a ~1 MB line)
            let stop = if pending.is_empty() {
                let line = String::from_utf8_lossy(&data[from..nl]);
                !line.is_empty() && !on_line(&line)
            } else {
                pending.extend_from_slice(&data[from..nl]);
                let stop = {
                    let line = String::from_utf8_lossy(&pending);
                    !line.is_empty() && !on_line(&line)
                };
                pending.clear();
                stop
            };
            consumed = pos + nl as u64 + 1;
            if stop {
                return Ok(Scan { consumed, read, tail: String::new(), stopped: true });
            }
            from = nl + 1;
        }
        if from < n {
            pending.extend_from_slice(&data[from..n]);
        }
        pos += n as u64;
    }
    let tail = String::from_utf8_lossy(&pending).into_owned();
    Ok(Scan { consumed, read, tail, stopped: false })
}

/// Best-effort: is one of these programs on PATH (or in npm's global bin)?
pub fn on_path(names: &[&str]) -> bool {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(a).join("npm"));
        }
    }
    let home = crate::util::home();
    dirs.push(home.join(".local").join("bin"));
    dirs.push("/usr/local/bin".into());
    dirs.push("/opt/homebrew/bin".into());
    let exts: &[&str] = if cfg!(windows) { &[".cmd", ".exe", ".ps1", ""] } else { &[""] };
    for d in &dirs {
        if d.as_os_str().is_empty() {
            continue;
        }
        for n in names {
            for e in exts {
                if d.join(format!("{n}{e}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

/// Read-only SQLite rows as JSON objects (for the agents that keep sessions in a database).
pub fn sqlite_rows(c: &rusqlite::Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Result<Vec<Value>, String> {
    // cached: the same few queries run on every page call (a statement is compiled once)
    let mut st = c.prepare_cached(sql).map_err(|e| e.to_string())?;
    let names: Vec<String> = st.column_names().into_iter().map(|s| s.to_string()).collect();
    let rows = st
        .query_map(p, |r| {
            let mut m = serde_json::Map::new();
            for (i, n) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(x) => Value::from(x),
                    rusqlite::types::ValueRef::Real(x) => Value::from(x),
                    rusqlite::types::ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
                    rusqlite::types::ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
                };
                m.insert(n.clone(), v);
            }
            Ok(Value::Object(m))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|x| x.ok()).collect())
}

/// Open another program's SQLite database read-only.
pub fn open_ro(file: &Path, busy_ms: u64) -> Option<rusqlite::Connection> {
    if !file.exists() {
        return None;
    }
    let c = rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let _ = c.busy_timeout(std::time::Duration::from_millis(busy_ms));
    Some(c)
}

/// The names of a database's tables.
pub fn tables_of(c: &rusqlite::Connection) -> std::collections::HashSet<String> {
    sqlite_rows(c, "SELECT name FROM sqlite_master WHERE type='table'", &[])
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r.get("name").and_then(|x| x.as_str()).map(String::from))
        .collect()
}

/// Run a program with a timeout, returning stdout when it exited 0.
pub fn run_timeout(exe: &str, args: &[&str], via_shell: bool, timeout_ms: u64) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut c = if via_shell && cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/D").arg("/S").arg("/C").arg(exe).args(args);
        c
    } else {
        let mut c = Command::new(exe);
        c.args(args);
        c
    };
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let mut child = c.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = (&mut out).take(64 * 1024 * 1024).read_to_end(&mut v);
        v
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };
    let bytes = reader.join().unwrap_or_default();
    match status {
        Some(s) if s.success() => Some(String::from_utf8_lossy(&bytes).into_owned()),
        _ => None,
    }
}

/// `fileURLToPath` for file:// URLs (percent-decoded; Windows drive and UNC forms).
pub fn file_url_to_path(u: &str) -> Option<String> {
    let rest = u.strip_prefix("file://").or_else(|| u.strip_prefix("file:"))?;
    let (host, path) = match rest.find('/') {
        Some(0) => ("", rest),
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let decoded = percent_decode(path);
    if cfg!(windows) {
        if !host.is_empty() && host != "localhost" {
            return Some(format!("\\\\{}{}", host, decoded.replace('/', "\\")));
        }
        let p = decoded.strip_prefix('/').unwrap_or(&decoded);
        let b = p.as_bytes();
        if b.len() >= 2 && b[1] == b':' {
            return Some(p.replace('/', "\\"));
        }
        None
    } else {
        Some(decoded)
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Directory entries (name, is_dir, is_file); empty when unreadable.
pub fn ls(d: &Path) -> Vec<(String, bool, bool)> {
    match std::fs::read_dir(d) {
        Ok(rd) => rd
            .flatten()
            .map(|e| {
                let ft = e.file_type().ok();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    ft.map(|t| t.is_dir()).unwrap_or(false),
                    ft.map(|t| t.is_file()).unwrap_or(false),
                )
            })
            .collect(),
        Err(_) => vec![],
    }
}

pub fn env_path(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn local_app_data() -> PathBuf {
    env_path("LOCALAPPDATA").unwrap_or_else(|| crate::util::home().join("AppData").join("Local"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn js_numbers() {
        assert_eq!(js_num_string(1152921504606846976.0), "1152921504606847000");
        assert_eq!(js_num_string(12345.0), "12345");
        assert_eq!(js_num_string(1.5), "1.5");
        assert_eq!(slice16("a😀b", 2), "a\u{FFFD}");
        assert_eq!(slice16("héllo", 3), "hél");
        assert_eq!(iso_ms(0.0), "1970-01-01T00:00:00.000Z");
        // stat.mtime rounds, new Date(stat.mtimeMs) truncates
        let st = FStat { mtime_ms: 1796040000000.6, birth_ms: 1796040000000.4, size: 0 };
        assert_eq!(st.mtime_iso(), "2026-11-30T12:00:00.001Z");
        assert_eq!(st.birth_iso(), "2026-11-30T12:00:00.000Z");
        assert_eq!(iso_ms(st.mtime_ms), "2026-11-30T12:00:00.000Z");
    }
    #[test]
    fn paths() {
        #[cfg(windows)]
        {
            assert_eq!(normalize("C:/a/./b/../c"), "C:\\a\\c");
            assert_eq!(resolve("C:\\x", "\\y\\z"), "C:\\y\\z");
            assert_eq!(resolve("C:\\x", "y"), "C:\\x\\y");
            assert_eq!(relative("C:\\x", "C:\\x\\y\\z.txt"), "y\\z.txt");
            assert_eq!(file_url_to_path("file:///C:/a%20b/c").unwrap(), "C:\\a b\\c");
        }
    }
}
