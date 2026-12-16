// projects.js: a project is a piece of work with a folder on disk.
//
// A project owns a root folder under the projects root (default ~/Relay), attaches zero or
// more folders (the cwds sessions run in), and files sessions under itself or under one of
// its tracks. CLAUDE.md / AGENTS.md is the brief every session below it reads, plan.md the
// plan, plan-tracker.md the fixed-format checklist Relay reads for progress, todos.md the
// follow-ups. Rows live in projects / project_folders / tracks; the session <-> project link
// is session_meta.projectId / trackId.
use super::node::{self, NodeErr};
use super::{git, notify_changed, plan, store, templates};
use crate::m_db;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const DEFAULT_ROOT_NAME: &str = "Relay";
pub const REPOS_DIR: &str = "repos";
pub const ADDED_FILES_DIR: &str = "added-files";
const SLUG_MAX: usize = 60;
const ENV_FILE_MAX_BYTES: u64 = 1024 * 1024;
pub const ENV_SKIP_DIRS: [&str; 5] = [".git", "node_modules", "vendor", ".venv", "venv"];
pub const BRIEF_FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];
pub const PROJECT_FILES: [&str; 4] = ["plan.md", "plan-tracker.md", "todos.md", "memory.md"];

// --- small accessors on db rows ---

pub fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        _ => String::new(),
    }
}
/// row.k || null
pub fn opt(v: &Value, k: &str) -> Option<String> {
    match v.get(k) {
        Some(Value::String(x)) if !x.is_empty() => Some(x.clone()),
        _ => None,
    }
}
fn num(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).unwrap_or(0)
}
fn err(msg: impl Into<String>) -> Value {
    json!({ "error": msg.into() })
}
fn is_str_trimmed(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(x)) => Some(x.trim().to_string()),
        _ => None,
    }
}
/// `patch.k !== undefined` (the page's null arrives as null, so it counts as given)
fn given(patch: &Value, k: &str) -> bool {
    patch.as_object().map(|m| m.contains_key(k)).unwrap_or(false)
}

// --- Root and slugs ---

fn expand_home(p: &str) -> String {
    if p == "~" {
        return node::home();
    }
    if p.starts_with("~/") || p.starts_with(&format!("~{}", node::SEP)) {
        return node::join(&node::home(), &p[2..]);
    }
    p.to_string()
}

/// Where new projects are created. A global-only setting, like hiddenProjects.
pub fn projects_root() -> String {
    let global = m_db::global();
    let configured = global.get("projectsRoot").and_then(|v| v.as_str()).map(|s| s.trim().to_string()).unwrap_or_default();
    if configured.is_empty() { node::join(&node::home(), DEFAULT_ROOT_NAME) } else { node::resolve(&expand_home(&configured)) }
}

/// Lowercase, runs of non [a-z0-9] become "-", trimmed, at most SLUG_MAX chars.
pub fn slugify(name: &str) -> String {
    let lower = name.to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    if out.len() > SLUG_MAX {
        out.truncate(SLUG_MAX);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

pub fn unique_slug(name: &str) -> String {
    let mut base = slugify(name);
    if base.is_empty() {
        base = "project".into();
    }
    if store::get_project_by_slug(&base).is_none() {
        return base;
    }
    let mut n = 2;
    loop {
        let c = format!("{base}-{n}");
        if store::get_project_by_slug(&c).is_none() {
            return c;
        }
        n += 1;
    }
}

// --- The brief ---
//
// Everything Relay owns sits in one block between markers, rewritten whole on every sync.
// Anything outside the markers is the user's and is never touched.

const MANAGED_START: &str = "<!-- relay:managed -->";
const MANAGED_END: &str = "<!-- /relay:managed -->";
const MANAGED_NOTE: &str = "<!-- Managed by Relay: this block is replaced on update. Put your own notes outside it. -->";

fn folders_section(folder_paths: &[String]) -> String {
    let mut lines = vec!["## Attached folders".to_string()];
    if folder_paths.is_empty() {
        lines.push("No folders are attached yet. Attach the repos this project works in from the project settings in Relay.".into());
    } else {
        lines.push("These attached folders are part of the project's working context. Unless the user specifies otherwise, interpret their requests\u{2014}including questions, explanations, investigations, reviews, planning, and changes\u{2014}in the context of these folders. Inspect the relevant attached folders to understand the request and ground your response in their contents. The project folder holds shared plans, notes, drafts, and context; it is not the full scope of the work. The first time you work in an attached folder in a session, read its own instructions (CLAUDE.md or AGENTS.md at its root) and follow them there. Once read, they hold for the rest of the session; do not re-read them before each task.".into());
        for p in folder_paths {
            lines.push(format!("- {p}"));
        }
    }
    lines.join("\n") + "\n"
}

fn brief_rules(root: &str) -> String {
    let plan = node::join(root, "plan.md");
    let tracker = node::join(root, "plan-tracker.md");
    let todos = node::join(root, "todos.md");
    let memory = node::join(root, "memory.md");
    format!(
        "## Working rules
- This folder is the project. Keep plans, notes and drafts here, not in the attached folders.
- When the user asks for a plan, write it to {plan} in whatever form fits the work.
- Whenever you write or change a plan, also keep {tracker} up to date: one
  \"## Phase N: title\" heading per phase, each with \"- [ ]\" checkbox items under it.
  Tick an item when it is finished and the heading's own checkbox when the whole
  phase is done. Relay reads this file to show progress.
- Keep follow-ups and ideas in {todos} as \"- [ ]\" checkbox lines. When asked to
  add a todo, append it there. Tick a todo when it is done. Work that is already
  a phase or an item in the tracker does not belong in the todos as well.
- Anything you want to remember across sessions goes in {memory}.
- Read {plan}, {tracker} or {todos} only when the user brings up the plan or
  the todos. Not at the start of a session, and not again before each task.
  What you have already read stays current until you change it.
- These files may not exist yet. Create them when you first need them.
"
    )
}

/// The one block Relay owns: title, folder, rules, attached folders.
pub fn managed_block(name: &str, root: &str, folder_paths: &[String]) -> String {
    format!("{MANAGED_START}\n{MANAGED_NOTE}\n# {name}\nProject folder: {root}\n\n{}\n{}{MANAGED_END}\n", brief_rules(root), folders_section(folder_paths))
}

pub fn default_brief(name: &str, root: &str, folder_paths: &[String], header: Option<&str>) -> String {
    let block = managed_block(name, root, folder_paths);
    match header {
        Some(h) if !h.is_empty() => format!("{block}\n{h}"),
        _ => block,
    }
}

fn write_if_missing(file: &str, content: &str) -> std::io::Result<bool> {
    if node::exists(file) {
        return Ok(false);
    }
    std::fs::write(file, content)?;
    Ok(true)
}

/// Only the brief is written up front; plan, tracker, todos and memory are the agent's.
fn write_project_files(root: &str, name: &str, folder_paths: &[String], header: Option<&str>) -> std::io::Result<()> {
    let brief = default_brief(name, root, folder_paths, header);
    for f in BRIEF_FILES {
        write_if_missing(&node::join(root, f), &brief)?;
    }
    Ok(())
}

/// Replace every complete managed block (the first keeps the new block, the rest go).
/// Same as the JS regex /<!-- relay:managed -->(?:(?!<!-- relay:managed -->)[\s\S])*?<!-- \/relay:managed -->\r?\n?/g:
/// a block never spans another start marker, so an unclosed legacy header cannot eat a later block.
pub fn replace_managed(text: &str, block: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len() + block.len());
    let mut inserted = false;
    let mut pos = 0;
    let mut copied = 0;
    while let Some(off) = text[pos..].find(MANAGED_START) {
        let start = pos + off;
        let body = start + MANAGED_START.len();
        let end = text[body..].find(MANAGED_END).map(|e| body + e);
        let next_start = text[body..].find(MANAGED_START).map(|e| body + e);
        match end {
            Some(e) if next_start.map(|n| n >= e).unwrap_or(true) => {
                let mut stop = e + MANAGED_END.len();
                if text[stop..].starts_with("\r\n") {
                    stop += 2;
                } else if text[stop..].starts_with('\n') {
                    stop += 1;
                }
                out.push_str(&text[copied..start]);
                if !inserted {
                    inserted = true;
                    out.push_str(block.trim_end());
                    out.push('\n');
                }
                copied = stop;
                pos = stop;
            }
            _ => match next_start {
                Some(n) => pos = n,
                None => break,
            },
        }
    }
    out.push_str(&text[copied..]);
    (out, inserted)
}

fn trim_start_js(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// Replace the managed block in one brief file; when the markers are missing the block goes
/// back at the top and the user's own text stays below.
fn sync_brief_file(file: &str, block: &str) -> std::io::Result<bool> {
    if !node::exists(file) {
        return Ok(false);
    }
    let text = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
    let (mut next, inserted) = replace_managed(&text, block);
    if !inserted {
        next = format!("{}\n\n{}", block.trim_end(), trim_start_js(&next));
    }
    if next != text {
        std::fs::write(file, next)?;
    }
    Ok(true)
}

fn folder_paths(project_id: &str) -> Vec<String> {
    store::list_project_folders(project_id).iter().map(|f| s(f, "path")).collect()
}

/// Keep the managed block in CLAUDE.md and AGENTS.md current. Only the project root.
pub fn sync_project_brief(project_id: &str) {
    let Some(p) = store::get_project(project_id) else { return };
    let root = s(&p, "root");
    let block = managed_block(&s(&p, "name"), &root, &folder_paths(project_id));
    for f in BRIEF_FILES {
        if let Err(e) = sync_brief_file(&node::join(&root, f), &block) {
            log::error!("[projects] could not update {f} in {root}: {e}");
        }
    }
}

/// Bring every project's brief up to date at startup (normally writes nothing).
pub fn sync_all_project_briefs() {
    for p in store::list_projects() {
        sync_project_brief(&s(&p, "id"));
    }
}

/// Save the brief from the project page: CLAUDE.md and AGENTS.md get the same text, and the
/// managed block is re-synced. Returns the text as written.
pub fn save_brief(project_id: &str, content: &Value) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let Value::String(content) = content else { return err("Brief must be text") };
    let text = if content.ends_with('\n') || content.is_empty() { content.clone() } else { format!("{content}\n") };
    let root = s(&p, "root");
    for f in BRIEF_FILES {
        let path = node::join(&root, f);
        if let Err(e) = std::fs::write(&path, &text) {
            return err(format!("Could not write the brief: {}", NodeErr::io(&e, "open", &path)));
        }
    }
    sync_project_brief(project_id);
    let saved = std::fs::read(node::join(&root, "CLAUDE.md")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    json!({ "ok": true, "content": saved })
}

/// Create one of the agent-owned files when the user opens it before any session has.
pub fn create_project_file(project_id: &str, name: &Value, content: &Value) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let name_s = name.as_str().unwrap_or("");
    if !PROJECT_FILES.contains(&name_s) {
        return err(format!("Not a project file: {}", node::js_string(name)));
    }
    let file = node::join(&s(&p, "root"), name_s);
    if node::exists(&file) {
        return json!({ "ok": true, "filePath": file, "created": false });
    }
    let label = name_s.strip_suffix(".md").unwrap_or(name_s).replace('-', " ");
    let text = match content {
        Value::String(c) => c.clone(),
        _ => format!("# {} {label}\n\n", s(&p, "name")),
    };
    if let Err(e) = std::fs::write(&file, text) {
        return err(NodeErr::io(&e, "open", &file).message);
    }
    json!({ "ok": true, "filePath": file, "created": true })
}

/// Files the user has dropped into this project's durable context folder.
pub fn added_files_at_root(root: &str) -> (String, Vec<Value>) {
    let dir = node::join(root, ADDED_FILES_DIR);
    let mut files: Vec<(String, Value)> = vec![];
    let is_dir = std::fs::symlink_metadata(&dir).map(|m| m.is_dir()).unwrap_or(false);
    if is_dir {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let Ok(ft) = e.file_type() else { continue };
                if !ft.is_file() {
                    continue;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                let fp = node::join(&dir, &name);
                let Ok(m) = std::fs::symlink_metadata(&fp) else { continue };
                files.push((
                    name.clone(),
                    json!({
                        "name": name, "relativePath": node::join(ADDED_FILES_DIR, &name), "type": "file",
                        "size": m.len(), "modified": node::iso_from_ms(node::mtime_ms(&m) as i64),
                    }),
                ));
            }
        }
    }
    files.sort_by(|a, b| node::natural_cmp(&a.0, &b.0));
    (dir, files.into_iter().map(|x| x.1).collect())
}

const RECENT_FILES_MAX_DEPTH: usize = 6;
const RECENT_FILES_MAX_ENTRIES: usize = 5000;

/// The newest files in the project folder by creation time; skips the briefs, repos/,
/// hidden entries and dependency folders. Symlinks are not followed.
pub fn list_recent_project_files(project_id: &str, limit: &Value) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let n = node::js_to_number(limit);
    let n = if n.is_nan() || n == 0.0 { 5.0 } else { n };
    let count = n.min(50.0).max(1.0) as usize;
    let root = s(&p, "root");
    let mut found: Vec<(f64, String, Value)> = vec![];
    let mut visited = 0usize;
    fn walk(root: &str, rel: &str, depth: usize, visited: &mut usize, found: &mut Vec<(f64, String, Value)>) {
        let dir = if rel.is_empty() { root.to_string() } else { node::join(root, rel) };
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for e in rd.flatten() {
            *visited += 1;
            if *visited > RECENT_FILES_MAX_ENTRIES {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let child = if rel.is_empty() { name.clone() } else { node::join(rel, &name) };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if (rel.is_empty() && name == REPOS_DIR) || ENV_SKIP_DIRS.contains(&name.as_str()) || depth >= RECENT_FILES_MAX_DEPTH {
                    continue;
                }
                walk(root, &child, depth + 1, visited, found);
            } else if ft.is_file() && !(rel.is_empty() && BRIEF_FILES.contains(&name.as_str())) {
                let Ok(m) = std::fs::symlink_metadata(node::join(root, &child)) else { continue };
                // Filesystems that do not record creation time report 0; use mtime there.
                let b = node::birthtime_ms(&m);
                let added = if b > 0.0 { b } else { node::mtime_ms(&m) };
                found.push((added, child.clone(), json!({ "name": name, "relativePath": child, "added": node::iso_from_ms(added as i64), "size": m.len() })));
            }
        }
    }
    walk(&root, "", 0, &mut visited, &mut found);
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| node::locale_cmp(&a.1, &b.1)));
    json!({ "ok": true, "files": found.into_iter().take(count).map(|x| x.2).collect::<Vec<_>>() })
}

/// "brief (2).pdf" on collisions.
fn unique_added_file_path(dir: &str, name: &str) -> String {
    let first = node::join(dir, name);
    if !node::exists(&first) {
        return first;
    }
    let ext = node::extname(name);
    let stem = &name[..name.len() - ext.len()];
    let mut n = 2;
    loop {
        let c = node::join(dir, &format!("{stem} ({n}){ext}"));
        if !node::exists(&c) {
            return c;
        }
        n += 1;
    }
}

/// Copy dropped files into <project>/added-files without overwriting anything.
pub fn add_project_files(project_id: &str, sources: &Value) -> Value {
    let Some(p) = store::get_project(project_id) else { return err("Project not found") };
    let list = match sources {
        Value::Array(a) if !a.is_empty() => a,
        _ => return err("No files were dropped"),
    };
    let root = s(&p, "root");
    let dir = node::join(&root, ADDED_FILES_DIR);
    let mut added: Vec<String> = vec![];
    let mut errors: Vec<String> = vec![];
    let mut seen: Vec<String> = vec![];
    for raw in list {
        let source = match raw {
            Value::String(x) if node::is_absolute(x) => node::resolve(x),
            _ => String::new(),
        };
        if source.is_empty() {
            let raw_s = if crate::util::truthy(raw) { node::js_string(raw) } else { "File".into() };
            let b = node::basename(&raw_s);
            errors.push(format!("{}: Source path must be absolute", if b.is_empty() { "File".to_string() } else { b }));
            continue;
        }
        if seen.contains(&source) {
            continue;
        }
        seen.push(source.clone());
        let label = {
            let b = node::basename(&source);
            if b.is_empty() { node::js_string(raw) } else { b }
        };
        let attempt = || -> Result<String, String> {
            let m = std::fs::symlink_metadata(&source).map_err(|e| NodeErr::io(&e, "lstat", &source).message)?;
            if !m.is_file() {
                return Err("Only files can be added".into());
            }
            std::fs::create_dir_all(&dir).map_err(|e| NodeErr::io(&e, "mkdir", &dir).message)?;
            let dm = std::fs::symlink_metadata(&dir).map_err(|e| NodeErr::io(&e, "lstat", &dir).message)?;
            if !dm.is_dir() {
                return Err(format!("{ADDED_FILES_DIR} must be a regular folder"));
            }
            let root_real = node::realpath(&root).map_err(|e| e.message)?;
            let dir_real = node::realpath(&dir).map_err(|e| e.message)?;
            if node::dirname(&dir_real) != root_real {
                return Err(format!("{ADDED_FILES_DIR} must be inside the project folder"));
            }
            let dest = unique_added_file_path(&dir, &label);
            copy_excl(&source, &dest).map_err(|e| NodeErr::io(&e, "copyfile", &dest).message)?;
            Ok(node::basename(&dest))
        };
        match attempt() {
            Ok(n) => added.push(n),
            Err(e) => errors.push(format!("{label}: {e}")),
        }
    }
    if !added.is_empty() {
        notify_changed();
    }
    let (dir_path, files) = added_files_at_root(&root);
    json!({ "ok": true, "dirPath": dir_path, "files": files, "added": added, "errors": errors })
}

/// copyFile with COPYFILE_EXCL: never overwrite.
fn copy_excl(src: &str, dst: &str) -> std::io::Result<()> {
    let mut from = std::fs::File::open(src)?;
    let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(dst)?;
    let r = std::io::copy(&mut from, &mut to);
    if let Err(e) = r {
        drop(to);
        let _ = std::fs::remove_file(dst);
        return Err(e);
    }
    if let Ok(m) = std::fs::metadata(src) {
        let _ = std::fs::set_permissions(dst, m.permissions());
        if let Ok(t) = m.modified() {
            let _ = to.set_modified(t);
        }
    }
    Ok(())
}

// --- Validation helpers ---

struct FolderSpec {
    path: String,
    mode: String,
    branch: String,
    copy_env: Vec<String>,
}

fn normalize_folder_spec(spec: &Value) -> Result<FolderSpec, String> {
    if !spec.is_object() {
        return Err("Folder must be an object".into());
    }
    let fp = is_str_trimmed(spec.get("path")).unwrap_or_default();
    if fp.is_empty() || !node::is_absolute(&fp) {
        return Err("Folder path must be absolute".into());
    }
    if !node::is_directory(&fp) {
        return Err(format!("Not a directory: {fp}"));
    }
    let mode_v = spec.get("mode").cloned().unwrap_or(Value::Null);
    let mode = if crate::util::truthy(&mode_v) { mode_v } else { json!("in-place") };
    let mode_s = mode.as_str().unwrap_or("");
    if mode_s != "in-place" && mode_s != "worktree" {
        return Err(format!("Unknown folder mode: {}", node::js_string(&mode)));
    }
    // Only a worktree needs .env copied; an in-place folder already has its own.
    let copy_env = if mode_s == "worktree" {
        spec.get("copyEnv").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
    } else {
        vec![]
    };
    Ok(FolderSpec { path: node::resolve(&fp), mode: mode_s.into(), branch: is_str_trimmed(spec.get("branch")).unwrap_or_default(), copy_env })
}

fn branch_name_ok(b: &str) -> bool {
    !b.is_empty() && !b.starts_with('-') && b.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

// --- Tree node shape handed to the page ---

pub fn track_node(row: &Value) -> Value {
    json!({
        "id": row.get("id"), "projectId": row.get("projectId"), "name": row.get("name"),
        "cwd": opt(row, "cwd"), "cli": opt(row, "cli"),
        "status": opt(row, "status").unwrap_or_else(|| "active".into()),
        "sortOrder": num(row, "sortOrder"), "created": row.get("created"),
        "sessions": [],
    })
}

pub fn project_node(row: &Value, folder_rows: &[&Value], track_rows: &[&Value]) -> Value {
    let (dir, files) = added_files_at_root(&s(row, "root"));
    let shared = match row.get("sharedBranch") {
        None => true,
        Some(v) => crate::util::truthy(v),
    };
    json!({
        "id": row.get("id"), "name": row.get("name"), "slug": row.get("slug"), "root": row.get("root"),
        "status": opt(row, "status").unwrap_or_else(|| "active".into()),
        "sharedBranch": shared,
        "branchName": opt(row, "branchName"),
        "defaultCwd": opt(row, "defaultCwd"),
        "snoozedUntil": opt(row, "snoozedUntil"),
        "snoozedAt": opt(row, "snoozedAt"),
        "created": row.get("created"), "modified": row.get("modified"),
        "lastActivity": null, "sessionCount": 0,
        "addedFilesPath": dir,
        "addedFiles": files,
        "folders": folder_rows.iter().map(|f| json!({
            "path": f.get("path"), "mode": opt(f, "mode").unwrap_or_else(|| "in-place".into()),
            "sourcePath": opt(f, "sourcePath"), "branch": opt(f, "branch"), "sortOrder": num(f, "sortOrder"),
        })).collect::<Vec<_>>(),
        "tracks": track_rows.iter().map(|t| track_node(t)).collect::<Vec<_>>(),
        "sessions": [],
    })
}

pub fn load_project_node(id: &str) -> Value {
    let Some(row) = store::get_project(id) else { return Value::Null };
    let f = store::list_project_folders(id);
    let t = store::list_tracks(id);
    project_node(&row, &f.iter().collect::<Vec<_>>(), &t.iter().collect::<Vec<_>>())
}

fn now() -> String {
    crate::util::now_iso()
}

fn is_harness_id(id: &str) -> bool {
    crate::m_harnesses::launchable_ids().iter().any(|x| x == id) || crate::m_harnesses::info(id).is_some()
}

// --- Create / update / delete ---

pub fn create_project(spec: &Value) -> Value {
    let name = is_str_trimmed(spec.get("name")).unwrap_or_default();
    if name.is_empty() {
        return err("Project name is required");
    }
    let mut folders: Vec<FolderSpec> = vec![];
    if let Some(list) = spec.get("folders").and_then(|v| v.as_array()) {
        for raw in list {
            match normalize_folder_spec(raw) {
                Err(e) => return err(e),
                Ok(f) => {
                    if !folders.iter().any(|x| x.path == f.path) {
                        folders.push(f);
                    }
                }
            }
        }
    }
    let branch_name = is_str_trimmed(spec.get("branchName")).filter(|b| !b.is_empty());
    if let Some(b) = &branch_name {
        if !branch_name_ok(b) {
            return err(format!("Invalid branch name: {b}"));
        }
    }
    let mut template = None;
    if let Some(t) = spec.get("template").filter(|v| crate::util::truthy(v)) {
        template = templates::read_template(t);
        if template.is_none() {
            return err(format!("Unknown template: {}", node::js_string(t)));
        }
    }

    let slug = unique_slug(&name);
    let root_dir = projects_root();
    let root = node::join(&root_dir, &slug);
    if node::exists(&root) {
        return err(format!("A folder named \"{slug}\" already exists in {root_dir}"));
    }

    // In-place folders are listed in the brief right away; worktree folders are added after
    // the row exists, since their path is only known once the checkout is made.
    let in_place: Vec<String> = folders.iter().filter(|f| f.mode == "in-place").map(|f| f.path.clone()).collect();
    let made = (|| -> Result<(), String> {
        std::fs::create_dir_all(&root).map_err(|e| NodeErr::io(&e, "mkdir", &root).message)?;
        let header = match &template {
            Some(t) => templates::apply_template(t, &root, &name, &slug).map_err(|e| e.to_string())?,
            None => None,
        };
        write_project_files(&root, &name, &in_place, header.as_deref()).map_err(|e| e.to_string())
    })();
    if let Err(e) = made {
        return err(format!("Could not create {root}: {e}"));
    }

    let now = now();
    let id = uuid::Uuid::new_v4().to_string();
    let shared = match spec.get("sharedBranch") {
        None => true,
        Some(v) => crate::util::truthy(v),
    };
    store::insert_project(&store::NewProject { id: &id, name: &name, slug: &slug, root: &root, shared_branch: shared, branch_name: branch_name.as_deref(), now: &now });
    for (i, p) in in_place.iter().enumerate() {
        store::upsert_project_folder(&id, p, "in-place", None, None, i as i64);
    }
    // A template's tracks start in the project folder and inherit the default CLI unless the
    // template names one.
    if let Some(t) = &template {
        for (i, tr) in t.tracks.iter().enumerate() {
            let cli = tr.cli.as_deref().filter(|c| is_harness_id(c));
            store::insert_track(&uuid::Uuid::new_v4().to_string(), &id, &tr.name, None, cli, i as i64, &now);
        }
    }

    let mut errors: Vec<String> = vec![];
    for f in folders.iter().filter(|f| f.mode == "worktree") {
        let project = store::get_project(&id).unwrap_or(Value::Null);
        let r = attach_worktree(&project, &f.path, &json!(f.branch), &f.copy_env, false);
        if let Some(e) = r.get("error").and_then(|e| e.as_str()) {
            errors.push(format!("{}: {e}", f.path));
        }
    }

    default_start_to_first_folder(&id);
    log::info!("[projects] created \"{name}\" at {root}");
    plan::refresh_plan_watchers();
    notify_changed();
    json!({ "ok": true, "project": load_project_node(&id), "errors": errors })
}

pub fn update_project(id: &str, patch: &Value) -> Value {
    let Some(row) = store::get_project(id) else { return err("Project not found") };
    let mut clean: Vec<(&str, Value)> = vec![];
    let get = |k: &str| patch.get(k).cloned().unwrap_or(Value::Null);
    let mut new_name = None;
    if let Some(Value::String(n)) = patch.get("name") {
        let n = n.trim().to_string();
        if n.is_empty() {
            return err("Project name is required");
        }
        new_name = Some(n.clone());
        clean.push(("name", json!(n)));
    }
    let mut new_status: Option<String> = None;
    if given(patch, "status") {
        let st = get("status");
        match st.as_str() {
            Some(x) if x == "active" || x == "done" => {
                new_status = Some(x.into());
                clean.push(("status", st.clone()));
            }
            _ => return err(format!("Unknown status: {}", node::js_string(&st))),
        }
    }
    if given(patch, "sharedBranch") {
        clean.push(("sharedBranch", json!(crate::util::truthy(&get("sharedBranch")))));
    }
    if given(patch, "branchName") {
        clean.push(("branchName", is_str_trimmed(patch.get("branchName")).filter(|b| !b.is_empty()).map(Value::from).unwrap_or(Value::Null)));
    }
    if given(patch, "defaultCwd") {
        match normalize_cwd_within_project(&row, &get("defaultCwd")) {
            Err(e) => return err(e),
            Ok(c) => clean.push(("defaultCwd", c.map(Value::from).unwrap_or(Value::Null))),
        }
    }
    if given(patch, "snoozedUntil") {
        let status = new_status.clone().unwrap_or_else(|| s(&row, "status"));
        match normalize_snooze(&row, &get("snoozedUntil"), &status) {
            Err(e) => return err(e),
            Ok((u, a)) => {
                clean.push(("snoozedUntil", u));
                clean.push(("snoozedAt", a));
            }
        }
    } else if new_status.as_deref() == Some("done") && opt(&row, "snoozedUntil").is_some() {
        // Finishing a project ends its snooze; Done is not a place to wake up into.
        clean.push(("snoozedUntil", Value::Null));
        clean.push(("snoozedAt", Value::Null));
    }
    if clean.is_empty() {
        return json!({ "ok": true, "project": load_project_node(id) });
    }
    clean.push(("modified", json!(now())));
    store::update_project(id, &clean);
    // The brief's title comes from the project name, so a rename rewrites it.
    if new_name.is_some() {
        sync_project_brief(id);
    }
    notify_changed();
    json!({ "ok": true, "project": load_project_node(id) })
}

/// A snooze is a wake time in the future, or null to wake now. Snoozing again to the same
/// instant keeps the original snoozedAt.
fn normalize_snooze(row: &Value, value: &Value, status: &str) -> Result<(Value, Value), String> {
    match value {
        Value::Null => return Ok((Value::Null, Value::Null)),
        Value::String(x) if x.is_empty() => return Ok((Value::Null, Value::Null)),
        Value::String(_) => {}
        _ => return Err("Wake time must be an ISO date".into()),
    }
    let wake = node::date_parse(value.as_str().unwrap_or("")).ok_or("Wake time must be an ISO date")?;
    if wake <= node::now_ms() {
        return Err("Wake time must be in the future".into());
    }
    if status == "done" {
        return Err("A finished project cannot be snoozed".into());
    }
    let iso = node::iso_from_ms(wake);
    let same = opt(row, "snoozedUntil").and_then(|u| node::date_parse(&u)) == Some(wake) && opt(row, "snoozedAt").is_some();
    let at = if same { json!(opt(row, "snoozedAt")) } else { json!(now()) };
    Ok((json!(iso), at))
}

/// Rows only. The folder on disk and every session stay.
pub fn delete_project(id: &str) -> Value {
    let Some(row) = store::get_project(id) else { return err("Project not found") };
    store::delete_project(id);
    log::info!("[projects] removed \"{}\" (folder kept at {})", s(&row, "name"), s(&row, "root"));
    plan::refresh_plan_watchers();
    notify_changed();
    json!({ "ok": true, "root": row.get("root") })
}

fn next_sort_order(rows: &[Value]) -> i64 {
    rows.iter().fold(-1, |m, f| m.max(num(f, "sortOrder"))) + 1
}

pub fn attach_folder(id: &str, spec: &Value) -> Value {
    let Some(row) = store::get_project(id) else { return err("Project not found") };
    let n = match normalize_folder_spec(spec) {
        Err(e) => return err(e),
        Ok(n) => n,
    };
    if n.mode == "worktree" {
        return attach_worktree(&row, &n.path, &json!(n.branch), &n.copy_env, true);
    }
    let existing = store::list_project_folders(id);
    if existing.iter().any(|f| s(f, "path") == n.path) {
        return json!({ "ok": true, "project": load_project_node(id) });
    }
    store::upsert_project_folder(id, &n.path, "in-place", None, None, next_sort_order(&existing));
    store::update_project(id, &[("modified", json!(now()))]);
    if existing.is_empty() {
        default_start_to_first_folder(id); // later folders never move an existing choice
    }
    sync_project_brief(id);
    notify_changed();
    json!({ "ok": true, "project": load_project_node(id) })
}

// --- .env files ---

/// A sample file is listed but never picked by default: it is usually tracked already.
fn is_env_sample(name: &str) -> bool {
    let b = node::basename(name).to_lowercase();
    ["example", "sample", "template", "dist"].iter().any(|x| b == format!(".env.{x}"))
}

/// The .env files recursively within a folder (`.env` and `.env.*`), sorted, as relative
/// paths. Hidden directories, dependency folders, symlinks and big files are skipped.
pub fn list_env_files(dir: &str) -> Vec<String> {
    let root = if dir.trim().is_empty() { String::new() } else { node::resolve(dir.trim()) };
    if root.is_empty() || !node::is_directory(&root) {
        return vec![];
    }
    let mut names = vec![];
    let mut pending = vec![String::new()];
    while let Some(rel_dir) = pending.pop() {
        let Ok(rd) = std::fs::read_dir(node::join(&root, &rel_dir)) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = node::join(&rel_dir, &name);
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !name.starts_with('.') && !ENV_SKIP_DIRS.contains(&name.as_str()) {
                    pending.push(rel);
                }
                continue;
            }
            // Do not follow symlinks, including links to directories outside the repo.
            if !ft.is_file() {
                continue;
            }
            if name != ".env" && !name.starts_with(".env.") {
                continue;
            }
            match std::fs::metadata(node::join(&root, &rel)) {
                Ok(m) if m.len() <= ENV_FILE_MAX_BYTES => names.push(rel),
                _ => continue,
            }
        }
    }
    names.sort_by(|a, b| node::js_cmp(a, b));
    names
}

/// The names the dialog ticks for the user: everything but the samples.
pub fn default_env_selection(dir: &str) -> Vec<String> {
    list_env_files(dir).into_iter().filter(|n| !is_env_sample(n)).collect()
}

/// Copy the named .env files; a name the source does not have is ignored and an existing
/// destination is never overwritten.
pub fn copy_env_files(source: &str, target: &str, names: &[String]) -> (Vec<String>, Vec<String>) {
    if names.is_empty() {
        return (vec![], vec![]);
    }
    let available = list_env_files(source);
    let mut copied = vec![];
    let mut skipped = vec![];
    for name in names {
        if !available.contains(name) {
            skipped.push(name.clone());
            continue;
        }
        let dest = node::join(target, name);
        if node::exists(&dest) {
            skipped.push(name.clone());
            continue;
        }
        let r = (|| -> std::io::Result<()> {
            // Create missing parents, but never copy through a destination symlink.
            let mut parent = target.to_string();
            let parts: Vec<&str> = name.split(node::SEP).collect();
            for part in &parts[..parts.len().saturating_sub(1)] {
                parent = node::join(&parent, part);
                if let Err(e) = std::fs::create_dir(&parent) {
                    if e.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
                let m = std::fs::symlink_metadata(&parent)?;
                if !m.is_dir() || m.file_type().is_symlink() {
                    return Err(std::io::Error::other("Unsafe destination directory"));
                }
            }
            copy_excl(&node::join(source, name), &dest)
        })();
        match r {
            Ok(()) => copied.push(name.clone()),
            Err(e) => {
                log::error!("[projects] could not copy {name} into {target}: {e}");
                skipped.push(name.clone());
            }
        }
    }
    (copied, skipped)
}

/// The branch a project's worktrees use: one shared name, or per folder.
fn worktree_branch_for(project: &Value, requested: &Value) -> String {
    let shared = match project.get("sharedBranch") {
        None => true,
        Some(v) => crate::util::truthy(v),
    };
    if shared {
        return opt(project, "branchName").unwrap_or_else(|| s(project, "slug"));
    }
    match requested {
        Value::String(r) if !r.trim().is_empty() => r.trim().to_string(),
        _ => s(project, "slug"),
    }
}

/// Check a repository out under <project>/repos/<name> on the project's branch and attach it.
fn attach_worktree(project: &Value, path: &str, branch_req: &Value, copy_env: &[String], notify: bool) -> Value {
    let source = if path.trim().is_empty() { String::new() } else { node::resolve(path.trim()) };
    if source.is_empty() || !node::is_directory(&source) {
        return err(format!("Not a directory: {}", if source.is_empty() { path.to_string() } else { source }));
    }
    let top = match git::repo_root(&source) {
        Ok(t) => t,
        Err(_) => return err(format!("{source} is not inside a git repository")),
    };
    if node::real_or_resolved(&top) != node::real_or_resolved(&source) {
        return err(format!("{source} is not the root of a git repository ({top} is)"));
    }
    let branch = worktree_branch_for(project, branch_req);
    if !branch_name_ok(&branch) {
        return err(format!("Invalid branch name: {branch}"));
    }
    let pid = s(project, "id");
    let root = s(project, "root");
    let existing = store::list_project_folders(&pid);
    if existing.iter().any(|f| s(f, "sourcePath") == source) {
        return err("That repository is already attached on a branch");
    }
    let target = node::join(&node::join(&root, REPOS_DIR), &node::basename(&source));
    if node::exists(&target) {
        return err(format!("{target} already exists"));
    }
    if existing.iter().any(|f| s(f, "path") == target) {
        return err("That folder is already attached");
    }
    if let Err(e) = std::fs::create_dir_all(node::join(&root, REPOS_DIR)) {
        return err(format!("git worktree add failed: {e}"));
    }
    if let Err(e) = git::worktree_add(&source, &target, &branch) {
        return err(format!("git worktree add failed: {e}"));
    }
    // The checkout has tracked files only: bring the picked .env files across. Never fatal.
    let (copied, _) = copy_env_files(&source, &target, copy_env);
    if !copied.is_empty() {
        log::info!("[projects] copied {} into {target}", copied.join(", "));
    }
    store::upsert_project_folder(&pid, &target, "worktree", Some(&source), Some(&branch), next_sort_order(&existing));
    if existing.is_empty() {
        default_start_to_first_folder(&pid);
    }
    store::update_project(&pid, &[("modified", json!(now()))]);
    sync_project_brief(&pid);
    log::info!("[projects] worktree {target} on {branch} from {source}");
    if notify {
        notify_changed();
    }
    json!({
        "ok": true, "project": load_project_node(&pid),
        "folder": { "path": target, "mode": "worktree", "sourcePath": source, "branch": branch },
        "copiedEnv": copied,
    })
}

/// Detach a folder. For a worktree, removeWorktree also deletes the checkout (never the
/// branch); a dirty checkout is refused with dirty: true unless force is set.
pub fn detach_folder(id: &str, folder_path: &Value, opts: &Value) -> Value {
    let Some(row) = store::get_project(id) else { return err("Project not found") };
    let fp = folder_path.as_str().unwrap_or("").to_string();
    let folder = store::list_project_folders(id).into_iter().find(|f| folder_path.is_string() && s(f, "path") == fp);
    let mut removed = false;
    if let Some(f) = &folder {
        if s(f, "mode") == "worktree" && crate::util::truthy(opts.get("removeWorktree").unwrap_or(&Value::Null)) && node::exists(&s(f, "path")) {
            let force = crate::util::truthy(opts.get("force").unwrap_or(&Value::Null));
            match git::worktree_remove(&s(f, "sourcePath"), &s(f, "path"), force) {
                Ok(()) => removed = true,
                Err(e) => return json!({ "error": format!("Could not remove the worktree: {e}"), "dirty": git::is_dirty_worktree_error(&e) }),
            }
        }
    }
    store::delete_project_folder(id, &fp);
    // A default or track cwd that pointed into the detached folder falls back to the project
    // folder rather than a place the project no longer works in.
    let detached = node::real_or_resolved(&fp);
    if let Some(dc) = opt(&row, "defaultCwd") {
        if node::is_inside(&node::real_or_resolved(&dc), &detached) {
            store::update_project(id, &[("defaultCwd", Value::Null)]);
            default_start_to_first_folder(id); // the next attached folder, if any
        }
    }
    for t in store::list_tracks(id) {
        if let Some(c) = opt(&t, "cwd") {
            if node::is_inside(&node::real_or_resolved(&c), &detached) {
                store::update_track(&s(&t, "id"), &[("cwd", Value::Null)]);
            }
        }
    }
    store::update_project(id, &[("modified", json!(now()))]);
    sync_project_brief(id);
    notify_changed();
    json!({ "ok": true, "project": load_project_node(id), "worktreeRemoved": removed })
}

// --- Where sessions start by default ---
//
// Once the user attaches their real folder, sessions start THERE (the agent saves its output
// relative to its cwd). The project folder still reaches the session as an extra directory.
pub fn default_start_to_first_folder(id: &str) {
    let Some(row) = store::get_project(id) else { return };
    if opt(&row, "defaultCwd").is_some() {
        return;
    }
    if let Some(first) = store::list_project_folders(id).first() {
        if let Some(p) = opt(first, "path") {
            store::update_project(id, &[("defaultCwd", json!(p))]);
        }
    }
}

/// Once: projects made before this rule get the same default (setting migrated:defaultStart).
pub fn migrate_default_start() {
    if crate::util::truthy(&m_db::get_setting("migrated:defaultStart")) {
        return;
    }
    for p in store::list_projects() {
        default_start_to_first_folder(&s(&p, "id"));
    }
    m_db::set_setting("migrated:defaultStart", &json!(true));
}

// --- Launch context ---

/// Extra directories for a session that belongs to a project: the project folder and every
/// attached folder, except the cwd itself and anything already under it. `worktree` is true
/// when the cwd is inside one of the project's worktrees (the caller must then not ask the
/// CLI for another worktree on top of it).
#[allow(dead_code)]
pub fn launch_context(project_id: &str, cwd: &str) -> Option<Value> {
    let project = store::get_project(project_id)?;
    let root = s(&project, "root");
    let real = node::real_or_resolved(if cwd.is_empty() { &root } else { cwd });
    let folders = store::list_project_folders(project_id);
    let mut candidates = vec![root.clone()];
    candidates.extend(folders.iter().map(|f| s(f, "path")));
    let mut add_dirs: Vec<String> = vec![];
    for p in candidates {
        let rp = node::real_or_resolved(&p);
        if rp == real || node::is_inside(&rp, &real) {
            continue;
        }
        if !add_dirs.contains(&p) {
            add_dirs.push(p);
        }
    }
    let worktree = folders.iter().any(|f| s(f, "mode") == "worktree" && node::is_inside(&real, &node::real_or_resolved(&s(f, "path"))));
    let env = if add_dirs.is_empty() { json!({}) } else { json!({ "CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD": "1" }) };
    Some(json!({ "addDirs": add_dirs, "env": env, "worktree": worktree }))
}

/// addDirs travels as a comma-separated string (see harnesses buildLaunchArgs).
#[allow(dead_code)]
pub fn merge_add_dirs(existing: &str, extra: &[String]) -> String {
    let mut list: Vec<String> = existing.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    for d in extra {
        if !list.contains(d) {
            list.push(d.clone());
        }
    }
    list.join(",")
}

// --- Tracks ---

/// Where sessions start (a project's default or a track): the project folder, an attached
/// folder or inside one of them; None = not set.
fn normalize_cwd_within_project(project: &Value, cwd: &Value) -> Result<Option<String>, String> {
    let c = match cwd {
        Value::Null => return Ok(None),
        Value::String(x) if x.is_empty() => return Ok(None),
        Value::String(x) if node::is_absolute(x) => x.clone(),
        _ => return Err("Folder must be an absolute path".into()),
    };
    let resolved = node::resolve(&c);
    if !node::is_directory(&resolved) {
        return Err(format!("Not a directory: {resolved}"));
    }
    let real = node::real_or_resolved(&resolved);
    let mut allowed = vec![s(project, "root")];
    allowed.extend(store::list_project_folders(&s(project, "id")).iter().map(|f| s(f, "path")));
    if !allowed.iter().any(|p| node::is_inside(&real, &node::real_or_resolved(p))) {
        return Err("Folder must be the project folder, an attached folder, or inside one of them".into());
    }
    Ok(Some(resolved))
}

fn normalize_track_cli(cli: &Value) -> Result<Option<String>, String> {
    match cli {
        Value::Null => Ok(None),
        Value::String(x) if x.is_empty() => Ok(None),
        Value::String(x) if is_harness_id(x) => Ok(Some(x.clone())),
        other => Err(format!("Unknown CLI: {}", node::js_string(other))),
    }
}

pub fn create_track(project_id: &str, spec: &Value) -> Value {
    let Some(project) = store::get_project(project_id) else { return err("Project not found") };
    let name = is_str_trimmed(spec.get("name")).unwrap_or_default();
    if name.is_empty() {
        return err("Track name is required");
    }
    let cwd = match normalize_cwd_within_project(&project, spec.get("cwd").unwrap_or(&Value::Null)) {
        Err(e) => return err(e),
        Ok(c) => c,
    };
    let cli = match normalize_track_cli(spec.get("cli").unwrap_or(&Value::Null)) {
        Err(e) => return err(e),
        Ok(c) => c,
    };
    let existing = store::list_tracks(project_id);
    let sort_order = next_sort_order(&existing);
    let id = uuid::Uuid::new_v4().to_string();
    let created = now();
    store::insert_track(&id, project_id, &name, cwd.as_deref(), cli.as_deref(), sort_order, &created);
    store::update_project(project_id, &[("modified", json!(created))]);
    notify_changed();
    let row = json!({ "id": id, "projectId": project_id, "name": name, "cwd": cwd, "cli": cli, "status": "active", "sortOrder": sort_order, "created": created });
    json!({ "ok": true, "track": track_node(&row), "project": load_project_node(project_id) })
}

pub fn update_track(id: &str, patch: &Value) -> Value {
    let Some(track) = store::get_track(id) else { return err("Track not found") };
    let Some(project) = store::get_project(&s(&track, "projectId")) else { return err("Project not found") };
    let mut clean: Vec<(&str, Value)> = vec![];
    if let Some(Value::String(n)) = patch.get("name") {
        let n = n.trim().to_string();
        if n.is_empty() {
            return err("Track name is required");
        }
        clean.push(("name", json!(n)));
    }
    if given(patch, "cwd") {
        match normalize_cwd_within_project(&project, &patch["cwd"]) {
            Err(e) => return err(e),
            Ok(c) => clean.push(("cwd", c.map(Value::from).unwrap_or(Value::Null))),
        }
    }
    if given(patch, "cli") {
        match normalize_track_cli(&patch["cli"]) {
            Err(e) => return err(e),
            Ok(c) => clean.push(("cli", c.map(Value::from).unwrap_or(Value::Null))),
        }
    }
    if given(patch, "status") {
        match patch["status"].as_str() {
            Some(x) if x == "active" || x == "done" => clean.push(("status", json!(x))),
            _ => return err(format!("Unknown status: {}", node::js_string(&patch["status"]))),
        }
    }
    if given(patch, "sortOrder") {
        let n = node::js_to_number(&patch["sortOrder"]);
        let n = if n.is_nan() { 0.0 } else { n };
        clean.push(("sortOrder", if n.fract() == 0.0 { json!(n as i64) } else { json!(n) }));
    }
    if clean.is_empty() {
        return json!({ "ok": true, "track": track_node(&track) });
    }
    store::update_track(id, &clean);
    store::update_project(&s(&track, "projectId"), &[("modified", json!(now()))]);
    notify_changed();
    json!({ "ok": true, "track": store::get_track(id).map(|t| track_node(&t)).unwrap_or(Value::Null) })
}

/// Sessions keep their project and a snapshot of the deleted track's name.
pub fn delete_track(id: &str, archive_sessions: bool) -> Value {
    let Some(track) = store::get_track(id) else { return err("Track not found") };
    let ids = store::delete_track(id, archive_sessions);
    store::update_project(&s(&track, "projectId"), &[("modified", json!(now()))]);
    notify_changed();
    json!({ "ok": true, "projectId": track.get("projectId"), "formerTrackName": track.get("name"), "sessionIds": ids })
}

// --- Session assignment ---

/// Explicitly file a session. No project clears both ids.
pub fn assign_session(session_id: &str, project_id: Option<&str>, track_id: Option<&str>) -> Value {
    if session_id.is_empty() {
        return err("Session id is required");
    }
    let Some(pid) = project_id.filter(|p| !p.is_empty()) else {
        store::set_session_assignment(session_id, None, None);
        notify_changed();
        return json!({ "ok": true });
    };
    if store::get_project(pid).is_none() {
        return err("Project not found");
    }
    let mut clean = None;
    if let Some(t) = track_id.filter(|t| !t.is_empty()) {
        match store::get_track(t) {
            Some(tr) if s(&tr, "projectId") == pid => clean = Some(t),
            _ => return err("Track not found in that project"),
        }
    }
    store::set_session_assignment(session_id, Some(pid), clean);
    notify_changed();
    json!({ "ok": true })
}

/// For a brand-new session whose launch options carry a projectId: file it there.
/// Returns {projectId, trackId} as recorded, or None.
#[allow(dead_code)]
pub fn record_launch_assignment(session_id: &str, options: &Value) -> Option<Value> {
    let pid = options.get("projectId").and_then(|v| v.as_str()).filter(|s| !s.is_empty())?;
    store::get_project(pid)?;
    let mut tid = options.get("trackId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from);
    if let Some(t) = &tid {
        match store::get_track(t) {
            Some(tr) if s(&tr, "projectId") == pid => {}
            _ => tid = None,
        }
    }
    store::set_session_assignment(session_id, Some(pid), tid.as_deref());
    Some(json!({ "projectId": pid, "trackId": tid }))
}

// --- The tree ---

fn date_ms(v: &Value) -> f64 {
    match v {
        Value::String(x) => node::date_parse(x).map(|m| m as f64).unwrap_or(f64::NAN),
        Value::Null => 0.0,
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// new Date(b) - new Date(a), NaN treated as equal (as Array.sort does)
fn by_date_desc(a: &Value, b: &Value) -> std::cmp::Ordering {
    let d = date_ms(b) - date_ms(a);
    if d.is_nan() || d == 0.0 {
        std::cmp::Ordering::Equal
    } else if d < 0.0 {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Greater
    }
}

fn js_gt(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => node::js_cmp(x, y) == std::cmp::Ordering::Greater,
        _ => false,
    }
}

/// Every project with its folders, tracks and sessions (sessions as the Sessions tab shows them).
pub fn build_project_tree(show_archived: bool) -> Value {
    let rows = store::list_projects();
    if rows.is_empty() {
        return json!({ "projects": [] });
    }
    let folder_rows = store::list_all_project_folders();
    let track_rows = store::list_all_tracks();
    let mut nodes: Vec<Value> = vec![];
    let mut index: HashMap<String, usize> = HashMap::new();
    for r in &rows {
        let id = s(r, "id");
        let f: Vec<&Value> = folder_rows.iter().filter(|x| s(x, "projectId") == id).collect();
        let t: Vec<&Value> = track_rows.iter().filter(|x| s(x, "projectId") == id).collect();
        index.insert(id, nodes.len());
        nodes.push(project_node(r, &f, &t));
    }
    let roots: Vec<(String, String)> = rows.iter().map(|r| (s(r, "id"), node::real_or_resolved(&s(r, "root")))).collect();
    let mut cwd_cache: HashMap<String, Option<String>> = HashMap::new();

    for session in super::tree_sessions(show_archived) {
        let mut pid = opt(&session, "projectId").filter(|p| index.contains_key(p));
        if pid.is_none() {
            if let Some(cwd) = opt(&session, "projectPath") {
                pid = cwd_cache
                    .entry(cwd.clone())
                    .or_insert_with(|| {
                        let real = node::real_or_resolved(&cwd);
                        roots.iter().find(|(_, root)| node::is_inside(&real, root)).map(|(id, _)| id.clone())
                    })
                    .clone();
            }
        }
        let Some(pid) = pid else { continue };
        let node_v = &mut nodes[index[&pid]];
        let tid = opt(&session, "trackId");
        let track_pos = tid.and_then(|t| node_v["tracks"].as_array().and_then(|a| a.iter().position(|x| s(x, "id") == t)));
        match track_pos {
            Some(i) => node_v["tracks"][i]["sessions"].as_array_mut().unwrap().push(session),
            None => node_v["sessions"].as_array_mut().unwrap().push(session),
        }
    }

    for n in nodes.iter_mut() {
        let mut latest = Value::Null;
        let mut count = 0;
        {
            let ss = n["sessions"].as_array_mut().unwrap();
            ss.sort_by(|a, b| by_date_desc(&a["modified"], &b["modified"]));
            count += ss.len();
            for x in ss.iter() {
                if !crate::util::truthy(&latest) || js_gt(&x["modified"], &latest) {
                    latest = x["modified"].clone();
                }
            }
        }
        for t in n["tracks"].as_array_mut().unwrap() {
            let ts = t["sessions"].as_array_mut().unwrap();
            ts.sort_by(|a, b| by_date_desc(&a["modified"], &b["modified"]));
            count += ts.len();
            for x in ts.iter() {
                if !crate::util::truthy(&latest) || js_gt(&x["modified"], &latest) {
                    latest = x["modified"].clone();
                }
            }
        }
        n["lastActivity"] = latest;
        n["sessionCount"] = json!(count);
    }

    let key = |n: &Value| -> Value {
        if n["status"] == "active" && crate::util::truthy(&n["lastActivity"]) { n["lastActivity"].clone() } else { n["modified"].clone() }
    };
    nodes.sort_by(|a, b| {
        if a["status"] != b["status"] {
            return if a["status"] == "active" { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        by_date_desc(&key(a), &key(b))
    });
    json!({ "projects": nodes })
}

// --- Live git state of attached folders (cached 30 s per path) ---

const GIT_STATUS_TTL_MS: i64 = 30 * 1000;
static GIT_STATUS_CACHE: Lazy<Mutex<HashMap<String, (i64, Value)>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// {git:false} | {git:true, branch, dirty, ahead, behind}
pub fn folder_git_info(folder: &str, force: bool) -> Value {
    if !force {
        if let Some((at, v)) = GIT_STATUS_CACHE.lock().get(folder) {
            if node::now_ms() - at < GIT_STATUS_TTL_MS {
                return v.clone();
            }
        }
    }
    let mut status = json!({ "git": false });
    if git::is_git_repo(folder) {
        match git::status(folder) {
            Ok(st) => status = json!({ "git": true, "branch": st.branch, "dirty": st.dirty, "ahead": st.ahead, "behind": st.behind }),
            Err(e) => log::info!("[projects] git status failed for {folder} {e}"),
        }
    }
    GIT_STATUS_CACHE.lock().insert(folder.to_string(), (node::now_ms(), status.clone()));
    status
}

/// {ok, byPath: {path: folderGitInfo}} for every folder of a project (in parallel).
pub fn folder_git_status(project_id: &str, force: bool) -> Result<Value, String> {
    if store::get_project(project_id).is_none() {
        return Err("Project not found".into());
    }
    let paths: Vec<String> = store::list_project_folders(project_id).iter().map(|f| s(f, "path")).collect();
    let results: Vec<(String, Value)> = std::thread::scope(|sc| {
        let hs: Vec<_> = paths.iter().map(|p| sc.spawn(move || (p.clone(), folder_git_info(p, force)))).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut by = Map::new();
    for (p, v) in results {
        by.insert(p, v);
    }
    Ok(json!({ "ok": true, "byPath": by }))
}
