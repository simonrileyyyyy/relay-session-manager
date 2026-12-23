// Plans (~/.claude/plans) and memory files (CLAUDE.md and friends): list, read, save, and keep
// them in the search index.
use super::{iso, js_trim, read_text, resolve};
use crate::util::{self, ok, Args, R};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::BufRead;
use std::path::{Path, PathBuf};

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "get-plans" => ok(get_plans()),
        "read-plan" => ok(read_plan(&plans_dir(), a.val(0))),
        "save-plan" => ok(save_plan(&plans_dir(), a.val(0), a.val(1))),
        "get-memories" => ok(get_memories()),
        "read-memory" => ok(read_memory(&claude_dir(), a.val(0))),
        "save-memory" => ok(save_memory(a.val(0), a.val(1))),
        _ => None,
    }
}

fn claude_dir() -> PathBuf {
    util::claude_home()
}
fn plans_dir() -> PathBuf {
    claude_dir().join("plans")
}
fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ------------------------------------------------------------------ search index

/// One row for the search index (db.js upsertSearchEntries).
struct Entry {
    id: String,
    title: String,
    body: String,
}

/// db.js deleteSearchType(kind) then upsertSearchEntries(entries), in one transaction.
fn reindex(kind: &str, entries: &[Entry]) {
    // What the rewrite below leaves behind, in rowid order: an entry whose id is already there
    // (a duplicate in `entries`) is skipped when identical, else moved to the end.
    let mut want: Vec<(&str, &str, &str)> = vec![];
    for e in entries {
        if let Some(i) = want.iter().position(|w| w.0 == e.id) {
            if want[i].1 == e.title && want[i].2 == e.body {
                continue;
            }
            want.remove(i);
        }
        want.push((&e.id, &e.title, &e.body));
    }
    // Usually nothing changed since the last call: then the rows are left as they are (the same
    // ids, titles and texts in the same order) instead of being deleted and written again.
    let unchanged = crate::m_db::read(|c| -> rusqlite::Result<bool> {
        let mut st = c.prepare_cached(
            "SELECT m.id, m.folder IS NULL, f.title, f.body FROM search_map m LEFT JOIN search_fts f ON f.rowid = m.rowid WHERE m.type = ?1 ORDER BY m.rowid",
        )?;
        let mut rows = st.query([kind])?;
        let mut i = 0;
        while let Some(r) = rows.next()? {
            let Some(w) = want.get(i) else { return Ok(false) };
            let (id, no_folder, title, body): (String, bool, Option<String>, Option<String>) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            if !no_folder || id != w.0 || title.as_deref() != Some(w.1) || body.as_deref() != Some(w.2) {
                return Ok(false);
            }
            i += 1;
        }
        Ok(i == want.len())
    });
    if matches!(unchanged, Ok(true)) {
        return;
    }
    crate::m_db::with(|c| {
        let res = (|| -> rusqlite::Result<()> {
            let tx = c.unchecked_transaction()?;
            tx.execute("DELETE FROM search_fts WHERE rowid IN (SELECT rowid FROM search_map WHERE type = ?1)", [kind])?;
            tx.execute("DELETE FROM search_map WHERE type = ?1", [kind])?;
            {
                let mut look = tx.prepare_cached("SELECT rowid, folder FROM search_map WHERE id = ?1 AND type = ?2")?;
                let mut same = tx.prepare_cached("SELECT 1 FROM search_fts WHERE rowid = ?1 AND title = ?2 AND body = ?3")?;
                let mut del_fts = tx.prepare_cached("DELETE FROM search_fts WHERE rowid = ?1")?;
                let mut del_map = tx.prepare_cached("DELETE FROM search_map WHERE rowid = ?1")?;
                let mut ins_map = tx.prepare_cached("INSERT OR REPLACE INTO search_map(id, type, folder) VALUES (?1, ?2, NULL)")?;
                let mut ins_fts = tx.prepare_cached("INSERT OR REPLACE INTO search_fts(rowid, title, body) VALUES (?1, ?2, ?3)")?;
                for e in entries {
                    use rusqlite::OptionalExtension;
                    let existing: Option<(i64, Option<String>)> = look.query_row(rusqlite::params![e.id, kind], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                    if let Some((rowid, folder)) = existing {
                        if folder.is_none() && same.exists(rusqlite::params![rowid, e.title, e.body])? {
                            continue;
                        }
                        del_fts.execute([rowid])?;
                        del_map.execute([rowid])?;
                    }
                    ins_map.execute(rusqlite::params![e.id, kind])?;
                    let rowid = tx.last_insert_rowid();
                    ins_fts.execute(rusqlite::params![rowid, e.title, e.body])?;
                }
            }
            tx.commit()
        })();
        if let Err(e) = res {
            log::warn!("[search] indexing {kind}s: {e}");
        }
    });
}

// ------------------------------------------------------------------ plans

/// The plans, newest first, each with its text (for the search index).
fn list_plans(dir: &Path) -> Vec<(Value, String)> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    let mut plans = vec![];
    for e in rd.flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        if !file.ends_with(".md") {
            continue;
        }
        let fp = dir.join(&file);
        let Ok(meta) = fs::metadata(&fp) else { continue };
        let Ok(content) = read_text(&fp) else { continue };
        let first = content.split('\n').find(|l| !js_trim(l).is_empty());
        let title = match first {
            Some(l) if l.starts_with("# ") => js_trim(&l[2..]).to_string(),
            _ => file[..file.len() - 3].to_string(),
        };
        let modified = meta.modified().map(iso).unwrap_or_default();
        plans.push((json!({ "filename": file, "title": title, "modified": modified }), content));
    }
    // ISO times in the same format sort as text; stable, like Array.prototype.sort
    plans.sort_by(|a, b| b.0["modified"].as_str().cmp(&a.0["modified"].as_str()));
    plans
}

fn get_plans() -> Vec<Value> {
    let plans = list_plans(&plans_dir());
    let entries: Vec<Entry> = plans.iter().map(|(p, body)| Entry { id: p["filename"].as_str().unwrap_or("").into(), title: p["title"].as_str().unwrap_or("").into(), body: body.clone() }).collect();
    if plans_dir().exists() {
        reindex("plan", &entries);
    }
    plans.into_iter().map(|(p, _)| p).collect()
}

fn read_plan(dir: &Path, filename: &Value) -> Value {
    let empty = json!({ "content": "", "filePath": "" });
    let Value::String(f) = filename else { return empty };
    let Some(base) = Path::new(f).file_name() else { return empty };
    let fp = dir.join(base);
    match read_text(&fp) {
        Ok(content) => json!({ "content": content, "filePath": s(&fp) }),
        Err(_) => empty,
    }
}

fn save_plan(dir: &Path, file: &Value, content: &Value) -> Value {
    let Value::String(f) = file else { return json!({ "ok": false, "error": "The \"paths[0]\" argument must be of type string" }) };
    let resolved = resolve(f);
    if !s(&resolved).starts_with(&s(dir)) {
        return json!({ "ok": false, "error": "path outside plans directory" });
    }
    let Value::String(c) = content else { return json!({ "ok": false, "error": "The \"data\" argument must be of type string" }) };
    match fs::write(&resolved, c) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

// ------------------------------------------------------------------ memories

/// main.js folderToShortPath: "-Users-me-dev-my-app" -> "my/app" (the last two dash parts)
fn folder_short(folder: &str) -> String {
    let f = folder.strip_prefix('-').unwrap_or(folder);
    let parts: Vec<&str> = f.split('-').filter(|x| !x.is_empty()).collect();
    parts[parts.len().saturating_sub(2)..].join("/")
}

/// The last two parts of a folder path, split on either slash.
fn path_short(p: &str) -> String {
    let parts: Vec<&str> = p.split(['\\', '/']).filter(|x| !x.is_empty()).collect();
    parts[parts.len().saturating_sub(2)..].join("/")
}

struct MdFile {
    filename: String,
    path: PathBuf,
    modified: String,
    content: String,
}

/// .md files directly in `dir` that have some text (main.js scanMdFiles); stops at the first
/// file it can't read, like the JS.
fn scan_md(dir: &Path) -> Vec<MdFile> {
    let mut out = vec![];
    let Ok(rd) = fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !e.file_type().map(|t| t.is_file()).unwrap_or(false) || !name.ends_with(".md") {
            continue;
        }
        let fp = dir.join(&name);
        let Ok(content) = read_text(&fp) else { break };
        if js_trim(&content).is_empty() {
            continue;
        }
        let Ok(m) = fs::metadata(&fp) else { break };
        out.push(MdFile { filename: name, path: fp, modified: m.modified().map(iso).unwrap_or_default(), content });
    }
    out
}

/// The first cwd recorded in a transcript (harnesses/claude.js extractCwdFromJsonl).
/// Lines without "cwd" are skipped without being parsed.
pub fn cwd_from_jsonl(p: &Path) -> Option<String> {
    let f = fs::File::open(p).ok()?;
    let mut r = std::io::BufReader::with_capacity(256 * 1024, f);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = r.read_until(b'\n', &mut line).ok()?;
        if n == 0 {
            return None;
        }
        if line.is_empty() || memchr_cwd(&line).is_none() {
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&line) {
            if let Some(c) = v.get("cwd").and_then(|c| c.as_str()).filter(|c| !c.is_empty()) {
                return Some(c.to_string());
            }
        }
    }
}

fn memchr_cwd(b: &[u8]) -> Option<usize> {
    memchr::memmem::find(b, b"\"cwd\"")
}

/// The project a ~/.claude/projects folder belongs to (harnesses/claude.js deriveProjectPath).
pub fn derive_project_path(folder: &Path) -> Option<String> {
    let entries: Vec<fs::DirEntry> = fs::read_dir(folder).ok()?.flatten().collect();
    for e in &entries {
        let n = e.file_name().to_string_lossy().into_owned();
        if e.file_type().map(|t| t.is_file()).unwrap_or(false) && n.ends_with(".jsonl") {
            if let Some(c) = cwd_from_jsonl(&folder.join(&n)) {
                return Some(c);
            }
        }
    }
    for e in &entries {
        if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let sub = folder.join(e.file_name());
        let Ok(rd) = fs::read_dir(&sub) else { continue };
        for sf in rd.flatten() {
            let n = sf.file_name().to_string_lossy().into_owned();
            let ft = sf.file_type();
            let jsonl = if ft.as_ref().map(|t| t.is_file()).unwrap_or(false) && n.ends_with(".jsonl") {
                Some(sub.join(&n))
            } else if ft.as_ref().map(|t| t.is_dir()).unwrap_or(false) && n == "subagents" {
                fs::read_dir(sub.join("subagents")).ok().and_then(|r| r.flatten().map(|x| x.file_name().to_string_lossy().into_owned()).find(|x| x.ends_with(".jsonl"))).map(|x| sub.join("subagents").join(x))
            } else {
                None
            };
            if let Some(j) = jsonl {
                if let Some(c) = cwd_from_jsonl(&j) {
                    return Some(c);
                }
            }
        }
    }
    None
}

fn file_json(f: &MdFile, display: &str, source: Option<&str>) -> Value {
    let mut v = json!({ "filename": f.filename, "filePath": s(&f.path), "modified": f.modified, "displayPath": display });
    if let Some(src) = source {
        v["source"] = json!(src);
    }
    v
}

/// (rows for the page, entries for the search index)
fn memories(claude: &Path, hidden: &HashSet<String>) -> (Value, Vec<Entry>) {
    let globals = scan_md(claude);
    let projects_dir = claude.join("projects");
    let folders: Vec<String> = fs::read_dir(&projects_dir)
        .map(|rd| rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != ".git").collect())
        .unwrap_or_default();

    // Reading a transcript per folder is the slow part: do the folders in parallel, keep their order.
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<parking_lot::Mutex<Option<(Value, i64, Vec<Entry>)>>> = (0..folders.len()).map(|_| parking_lot::Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..workers.min(folders.len().max(1)) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= folders.len() {
                    break;
                }
                *slots[i].lock() = project_memories(&projects_dir, &folders[i], hidden);
            });
        }
    });
    let mut projects: Vec<(Value, i64, Vec<Entry>)> = slots.into_iter().filter_map(|sl| sl.into_inner()).collect();
    projects.sort_by(|a, b| b.1.cmp(&a.1));

    let mut entries: Vec<Entry> = globals.iter().map(|f| Entry { id: s(&f.path), title: format!("Global {}", f.filename), body: f.content.clone() }).collect();
    let mut rows = vec![];
    for (row, _, es) in projects {
        rows.push(row);
        entries.extend(es);
    }
    let global_files: Vec<Value> = globals.iter().map(|f| file_json(f, "~/.claude", None)).collect();
    (json!({ "global": { "files": global_files }, "projects": rows }), entries)
}

fn ms(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso).map(|d| d.timestamp_millis()).unwrap_or(i64::MIN)
}

fn project_memories(projects_dir: &Path, folder: &str, hidden: &HashSet<String>) -> Option<(Value, i64, Vec<Entry>)> {
    let folder_path = projects_dir.join(folder);
    let project = derive_project_path(&folder_path);
    if let Some(p) = &project {
        if hidden.contains(p) {
            return None;
        }
    }
    let short = match &project {
        Some(p) => path_short(p),
        None => folder_short(folder),
    };
    let mut files: Vec<(MdFile, String, &str)> = vec![];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for f in scan_md(&folder_path).into_iter().chain(scan_md(&folder_path.join("memory"))) {
        seen.insert(f.path.clone());
        files.push((f, "~/.claude".into(), "claude-home"));
    }
    if let Some(p) = &project {
        let root = Path::new(p);
        for name in ["CLAUDE.md", "GEMINI.md", "agents.md"] {
            let fp = root.join(name);
            if !fp.exists() || seen.contains(&fp) {
                continue;
            }
            let Ok(content) = read_text(&fp) else { continue };
            if js_trim(&content).is_empty() {
                continue;
            }
            let Ok(m) = fs::metadata(&fp) else { continue };
            seen.insert(fp.clone());
            files.push((MdFile { filename: name.into(), path: fp, modified: m.modified().map(iso).unwrap_or_default(), content }, format!("{short}/"), "project"));
        }
        let dot = root.join(".claude");
        for (dir, display) in [(dot.clone(), format!("{short}/.claude/")), (dot.join("commands"), format!("{short}/.claude/commands/"))] {
            for f in scan_md(&dir) {
                if seen.insert(f.path.clone()) {
                    files.push((f, display.clone(), "project"));
                }
            }
        }
    }
    if files.is_empty() {
        return None;
    }
    let newest = files.iter().map(|(f, _, _)| ms(&f.modified)).max().unwrap_or(i64::MIN);
    let rows: Vec<Value> = files.iter().map(|(f, d, src)| file_json(f, d, Some(src))).collect();
    let entries = files.into_iter().map(|(f, _, _)| Entry { id: s(&f.path), title: format!("{short} {}", f.filename), body: f.content }).collect();
    Some((json!({ "folder": folder, "projectPath": project.unwrap_or_default(), "shortName": short, "files": rows }), newest, entries))
}

fn get_memories() -> Value {
    let g = crate::m_db::global();
    let hidden: HashSet<String> = g.get("hiddenProjects").and_then(|h| h.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let (result, entries) = memories(&claude_dir(), &hidden);
    reindex("memory", &entries);
    result
}

fn read_memory(claude: &Path, file: &Value) -> String {
    let Value::String(f) = file else { return String::new() };
    let resolved = resolve(f);
    let r = s(&resolved);
    if !r.ends_with(".md") {
        return String::new();
    }
    if !r.starts_with(&s(claude)) && !resolved.exists() {
        return String::new();
    }
    read_text(&resolved).unwrap_or_default()
}

fn save_memory(file: &Value, content: &Value) -> Value {
    let Value::String(f) = file else { return json!({ "ok": false, "error": "The \"paths[0]\" argument must be of type string" }) };
    let resolved = resolve(f);
    if !s(&resolved).ends_with(".md") {
        return json!({ "ok": false, "error": "not a .md file" });
    }
    if !resolved.exists() {
        return json!({ "ok": false, "error": "file does not exist" });
    }
    let Value::String(c) = content else { return json!({ "ok": false, "error": "The \"data\" argument must be of type string" }) };
    match fs::write(&resolved, c) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-notes-test-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn short_names() {
        assert_eq!(folder_short("-Users-me-dev-my-app"), "my/app");
        assert_eq!(folder_short("C--"), "C");
        assert_eq!(path_short("C:\\Users\\me\\dev\\proj"), "dev/proj");
        assert_eq!(path_short("/x"), "x");
    }

    #[test]
    fn plans() {
        let d = tmp("plans");
        fs::write(d.join("a.md"), "\n\n# Big plan \nbody").unwrap();
        fs::write(d.join("b.md"), "no heading").unwrap();
        fs::write(d.join("c.txt"), "x").unwrap();
        let l = list_plans(&d);
        let mut titles: Vec<&str> = l.iter().map(|(p, _)| p["title"].as_str().unwrap()).collect();
        titles.sort();
        assert_eq!(titles, vec!["Big plan", "b"]);
        assert!(l[0].0["modified"].as_str().unwrap().ends_with('Z'));
        let r = read_plan(&d, &json!(if cfg!(windows) { "..\\..\\a.md" } else { "../../a.md" }));
        assert_eq!(r["content"], "\n\n# Big plan \nbody");
        assert_eq!(r["filePath"], s(&d.join("a.md")));
        assert_eq!(read_plan(&d, &json!(null)), json!({ "content": "", "filePath": "" }));
        assert_eq!(save_plan(&d, &json!(s(&d.join("b.md"))), &json!("new")), json!({ "ok": true }));
        assert_eq!(fs::read_to_string(d.join("b.md")).unwrap(), "new");
        assert_eq!(save_plan(&d, &json!(s(&d.join("..").join("x.md"))), &json!("n")), json!({ "ok": false, "error": "path outside plans directory" }));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn memories_on_a_fake_home() {
        let c = tmp("mem");
        fs::write(c.join("CLAUDE.md"), "global rules").unwrap();
        fs::write(c.join("empty.md"), "  \n").unwrap();
        let proj = c.join("work").join("proj");
        fs::create_dir_all(proj.join(".claude").join("commands")).unwrap();
        fs::write(proj.join("CLAUDE.md"), "project rules").unwrap();
        fs::write(proj.join(".claude").join("commands").join("go.md"), "go").unwrap();
        let pf = c.join("projects").join("C--work-proj");
        fs::create_dir_all(pf.join("memory")).unwrap();
        let line = json!({ "type": "user", "cwd": s(&proj) }).to_string();
        fs::write(pf.join("s1.jsonl"), format!("{{\"type\":\"summary\"}}\n{line}\n")).unwrap();
        fs::write(pf.join("memory").join("MEMORY.md"), "- remember").unwrap();
        // a folder with no transcript and no md: left out; a hidden one: left out
        fs::create_dir_all(c.join("projects").join("-tmp-none")).unwrap();
        let hp = c.join("projects").join("hidden");
        fs::create_dir_all(&hp).unwrap();
        fs::write(hp.join("x.jsonl"), "{\"cwd\":\"/secret/p\"}").unwrap();
        fs::write(hp.join("n.md"), "note").unwrap();
        let hidden: HashSet<String> = ["/secret/p".to_string()].into();
        let (r, entries) = memories(&c, &hidden);
        assert_eq!(r["global"]["files"].as_array().unwrap().len(), 1);
        assert_eq!(r["global"]["files"][0]["displayPath"], "~/.claude");
        assert!(r["global"]["files"][0].get("source").is_none());
        let ps = r["projects"].as_array().unwrap();
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0]["projectPath"], s(&proj));
        assert_eq!(ps[0]["shortName"], "work/proj");
        let shown: Vec<(&str, &str)> = ps[0]["files"].as_array().unwrap().iter().map(|f| (f["filename"].as_str().unwrap(), f["displayPath"].as_str().unwrap())).collect();
        assert_eq!(shown, vec![("MEMORY.md", "~/.claude"), ("CLAUDE.md", "work/proj/"), ("go.md", "work/proj/.claude/commands/")]);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].title, "Global CLAUDE.md");
        assert_eq!(entries[2].title, "work/proj CLAUDE.md");
        // read / save
        let mem = s(&pf.join("memory").join("MEMORY.md"));
        assert_eq!(read_memory(&c, &json!(mem)), "- remember");
        assert_eq!(read_memory(&c, &json!(s(&c.join("nope.txt")))), "");
        assert_eq!(save_memory(&json!(mem), &json!("- changed")), json!({ "ok": true }));
        assert_eq!(save_memory(&json!(s(&c.join("new.md"))), &json!("x")), json!({ "ok": false, "error": "file does not exist" }));
        assert_eq!(save_memory(&json!(s(&c.join("a.txt"))), &json!("x")), json!({ "ok": false, "error": "not a .md file" }));
        let _ = fs::remove_dir_all(&c);
    }

    #[test]
    fn cwd_in_subagent_transcript() {
        let d = tmp("cwd");
        let sub = d.join("1234").join("subagents");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.jsonl"), "{\"cwd\":\"\"}\r\n{\"cwd\":\"D:\\\\x\"}").unwrap();
        assert_eq!(derive_project_path(&d), Some("D:\\x".into()));
        let _ = fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
pub(crate) fn test_memories(claude: &Path, hidden: &HashSet<String>) -> (Value, usize) {
    let (v, e) = memories(claude, hidden);
    (v, e.len())
}
#[cfg(test)]
pub(crate) fn test_get_memories(claude: &Path) -> Value {
    let (result, entries) = memories(claude, &HashSet::new());
    reindex("memory", &entries);
    result
}
