// The session tables of relay.db (session_cache, session_meta, cache_meta, search_*),
// as db.js reads and writes them. Every function takes the connection, so a caller can
// run several of them inside one transaction while it holds m_db's lock.
use crate::m_harnesses::{io, Sess};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::HashMap;

pub fn rows(c: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Vec<Value> {
    match io::sqlite_rows(c, sql, p) {
        Ok(r) => r,
        Err(e) => {
            log::warn!("[sessions-db] {e}: {sql}");
            vec![]
        }
    }
}

fn exec(c: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> usize {
    match c.execute(sql, p) {
        Ok(n) => n,
        Err(e) => {
            log::warn!("[sessions-db] {e}: {sql}");
            0
        }
    }
}

/// Run `f` in one BEGIN IMMEDIATE transaction (withImmediateTransaction).
pub fn tx<T>(c: &Connection, f: impl FnOnce(&Connection) -> T) -> T {
    let began = c.execute_batch("BEGIN IMMEDIATE").is_ok();
    let r = f(c);
    if began {
        if let Err(e) = c.execute_batch("COMMIT") {
            log::warn!("[sessions-db] commit: {e}");
            let _ = c.execute_batch("ROLLBACK");
        }
    }
    r
}

// ---------- settings (through this connection) ----------

pub fn get_setting(c: &Connection, key: &str) -> Value {
    c.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .map(|s| serde_json::from_str(&s).unwrap_or(Value::String(s)))
        .unwrap_or(Value::Null)
}
pub fn set_setting(c: &Connection, key: &str, v: &Value) {
    exec(c, "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", &[&key, &v.to_string()]);
}
pub fn global(c: &Connection) -> Value {
    match get_setting(c, "global") {
        Value::Object(m) => Value::Object(m),
        _ => Value::Object(Default::default()),
    }
}
pub fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
}

// ---------- session_meta ----------

pub fn get_meta(c: &Connection, id: &str) -> Option<Value> {
    rows(c, "SELECT * FROM session_meta WHERE sessionId = ?", &[&id]).into_iter().next()
}
pub fn all_meta(c: &Connection) -> HashMap<String, Value> {
    rows(c, "SELECT * FROM session_meta", &[])
        .into_iter()
        .filter_map(|r| Some((r.get("sessionId")?.as_str()?.to_string(), r)))
        .collect()
}
pub fn set_name(c: &Connection, id: &str, name: Option<&str>) {
    exec(c, "INSERT INTO session_meta (sessionId, name) VALUES (?, ?) ON CONFLICT(sessionId) DO UPDATE SET name = excluded.name", &[&id, &name]);
}
pub fn toggle_star(c: &Connection, id: &str) -> Value {
    exec(
        c,
        "INSERT INTO session_meta (sessionId, starred) VALUES (?, 1) ON CONFLICT(sessionId) DO UPDATE SET starred = CASE WHEN starred = 1 THEN 0 ELSE 1 END",
        &[&id],
    );
    get_meta(c, id).and_then(|r| r.get("starred").cloned()).unwrap_or(Value::Null)
}
pub fn set_archived(c: &Connection, id: &str, archived: i64) {
    exec(c, "INSERT INTO session_meta (sessionId, archived) VALUES (?, ?) ON CONFLICT(sessionId) DO UPDATE SET archived = excluded.archived", &[&id, &archived]);
}

// ---------- session_cache ----------

pub fn is_cache_populated(c: &Connection) -> bool {
    c.query_row("SELECT COUNT(*) FROM session_cache", [], |r| r.get::<_, i64>(0)).unwrap_or(0) > 0
}
pub fn is_search_populated(c: &Connection) -> bool {
    c.query_row("SELECT COUNT(*) FROM search_map WHERE type = ?", ["session"], |r| r.get::<_, i64>(0)).unwrap_or(0) > 0
}
/// The sidebar's columns (no search text or parser state).
pub fn all_cached(c: &Connection) -> Vec<Value> {
    rows(
        c,
        "SELECT sessionId, folder, projectPath, summary, firstPrompt, created, modified, messageCount, slug, aiTitle, fileMtime, runtime, sessionFile FROM session_cache",
        &[],
    )
}
pub fn cached_by_folder(c: &Connection, folder: &str) -> Vec<(String, Option<String>)> {
    rows(c, "SELECT sessionId, fileMtime FROM session_cache WHERE folder = ?", &[&folder])
        .into_iter()
        .filter_map(|r| Some((r.get("sessionId")?.as_str()?.to_string(), r.get("fileMtime").and_then(|x| x.as_str()).map(String::from))))
        .collect()
}
pub fn cached_session(c: &Connection, id: &str) -> Option<Value> {
    rows(c, "SELECT * FROM session_cache WHERE sessionId = ?", &[&id]).into_iter().next()
}
pub fn upsert_sessions(c: &Connection, sessions: &[Sess]) {
    let sql = "INSERT INTO session_cache (sessionId, folder, projectPath, summary, firstPrompt, created, modified, messageCount, slug, aiTitle, fileMtime, runtime, sessionFile, customTitle, textContent, headHash, indexedBytes, firstTimestamp, lastTimestamp)
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    ON CONFLICT(sessionId) DO UPDATE SET
      folder = excluded.folder, projectPath = excluded.projectPath,
      summary = excluded.summary, firstPrompt = excluded.firstPrompt,
      created = excluded.created, modified = excluded.modified,
      messageCount = excluded.messageCount, slug = excluded.slug,
      aiTitle = excluded.aiTitle, fileMtime = excluded.fileMtime,
      runtime = excluded.runtime, sessionFile = excluded.sessionFile,
      customTitle = excluded.customTitle, textContent = excluded.textContent,
      headHash = excluded.headHash, indexedBytes = excluded.indexedBytes,
      firstTimestamp = excluded.firstTimestamp, lastTimestamp = excluded.lastTimestamp";
    let Ok(mut st) = c.prepare_cached(sql) else { return };
    let nz = |s: &Option<String>| s.clone().filter(|x| !x.is_empty());
    let ne = |s: &str| if s.is_empty() { None } else { Some(s.to_string()) };
    for s in sessions {
        let r = st.execute(params![
            s.session_id,
            s.folder,
            s.project_path,
            s.summary,
            s.first_prompt,
            s.created,
            s.modified,
            s.message_count,
            nz(&s.slug),
            nz(&s.ai_title),
            ne(&s.file_mtime),
            if s.runtime.is_empty() { "claude".to_string() } else { s.runtime.clone() },
            nz(&s.session_file),
            nz(&s.custom_title),
            ne(&s.text_content),
            nz(&s.head_hash),
            s.indexed_bytes,
            nz(&s.first_timestamp),
            nz(&s.last_timestamp),
        ]);
        if let Err(e) = r {
            log::warn!("[sessions-db] upsert {}: {e}", s.session_id);
        }
    }
}
pub fn update_ai_title(c: &Connection, id: &str, title: Option<&str>, runtime: &str) -> usize {
    exec(c, "UPDATE session_cache SET aiTitle = ? WHERE sessionId = ? AND runtime = ?", &[&title, &id, &runtime])
}
pub fn delete_cached_session(c: &Connection, id: &str) {
    exec(c, "DELETE FROM session_cache WHERE sessionId = ?", &[&id]);
}
pub fn move_session(c: &Connection, id: &str, folder: &str, project: &str, file: &str) {
    exec(c, "UPDATE session_cache SET folder = ?, projectPath = ?, sessionFile = ? WHERE sessionId = ?", &[&folder, &project, &file, &id]);
    exec(c, "UPDATE search_map SET folder = ? WHERE type = 'session' AND id = ?", &[&folder, &id]);
}
pub fn delete_cached_folder(c: &Connection, folder: &str) {
    exec(c, "DELETE FROM session_cache WHERE folder = ?", &[&folder]);
    exec(c, "DELETE FROM cache_meta WHERE folder = ?", &[&folder]);
}

// ---------- cache_meta ----------

pub struct FolderMeta {
    pub project_path: Option<String>,
    pub index_mtime_ms: f64,
}
/// Every folder's meta, in table order.
pub fn all_folder_meta(c: &Connection) -> Vec<(String, FolderMeta)> {
    rows(c, "SELECT * FROM cache_meta", &[])
        .into_iter()
        .filter_map(|r| {
            Some((
                r.get("folder")?.as_str()?.to_string(),
                FolderMeta {
                    project_path: r.get("projectPath").and_then(|x| x.as_str()).map(String::from),
                    index_mtime_ms: r.get("indexMtimeMs").and_then(|x| x.as_f64()).unwrap_or(0.0),
                },
            ))
        })
        .collect()
}
pub fn set_folder_meta(c: &Connection, folder: &str, project: Option<&str>, mtime: f64) {
    exec(
        c,
        "INSERT INTO cache_meta (folder, projectPath, indexMtimeMs) VALUES (?, ?, ?) ON CONFLICT(folder) DO UPDATE SET projectPath = excluded.projectPath, indexMtimeMs = excluded.indexMtimeMs",
        &[&folder, &project, &mtime],
    );
}

// ---------- full-text search ----------

pub struct SearchEntry {
    pub id: String,
    pub ty: &'static str,
    pub folder: Option<String>,
    pub title: String,
    pub body: String,
}
/// Replace changed search rows; identical ones are left alone (db.js upsertSearchEntries).
pub fn upsert_search(c: &Connection, entries: &[SearchEntry]) {
    for e in entries {
        let existing: Option<(i64, Option<String>)> = c
            .query_row("SELECT rowid, folder FROM search_map WHERE id = ? AND type = ?", params![e.id, e.ty], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .ok()
            .flatten();
        if let Some((rowid, folder)) = &existing {
            if *folder == e.folder {
                let same = c
                    .query_row("SELECT 1 FROM search_fts WHERE rowid = ? AND title = ? AND body = ?", params![rowid, e.title, e.body], |_| Ok(()))
                    .optional()
                    .ok()
                    .flatten()
                    .is_some();
                if same {
                    continue;
                }
            }
            exec(c, "DELETE FROM search_fts WHERE rowid = ?", &[rowid]);
            exec(c, "DELETE FROM search_map WHERE rowid = ?", &[rowid]);
        }
        if exec(c, "INSERT OR REPLACE INTO search_map(id, type, folder) VALUES (?, ?, ?)", &[&e.id, &e.ty, &e.folder]) > 0 {
            let rowid = c.last_insert_rowid();
            exec(c, "INSERT OR REPLACE INTO search_fts(rowid, title, body) VALUES (?, ?, ?)", &[&rowid, &e.title, &e.body]);
        }
    }
}
pub fn delete_search_session(c: &Connection, id: &str) {
    exec(c, "DELETE FROM search_fts WHERE rowid IN (SELECT rowid FROM search_map WHERE type = 'session' AND id = ?)", &[&id]);
    exec(c, "DELETE FROM search_map WHERE type = 'session' AND id = ?", &[&id]);
}
pub fn delete_search_folder(c: &Connection, folder: &str) {
    exec(c, "DELETE FROM search_fts WHERE rowid IN (SELECT rowid FROM search_map WHERE type = 'session' AND folder = ?)", &[&folder]);
    exec(c, "DELETE FROM search_map WHERE type = 'session' AND folder = ?", &[&folder]);
}
pub fn update_search_title(c: &Connection, id: &str, ty: &str, title: &str) {
    let _ = c.execute("UPDATE search_fts SET title = ? WHERE rowid = (SELECT rowid FROM search_map WHERE id = ? AND type = ?)", params![title, id, ty]);
}

fn quote(q: &str) -> String {
    format!("\"{}\"", q.replace('"', "\"\""))
}
/// searchByType: rows of { id, snippet }.
pub fn search_by_type(c: &Connection, ty: &str, query: &str, limit: i64, title_only: bool) -> Vec<Value> {
    let escaped = quote(query);
    let m = if title_only { format!("title:{escaped}") } else { escaped };
    let scope: Option<String> = None;
    let sql = "SELECT search_map.id, snippet(search_fts, 1, '<mark>', '</mark>', '...', 40) as snippet
    FROM search_fts
    JOIN search_map ON search_fts.rowid = search_map.rowid
    WHERE search_map.type = ? AND search_fts MATCH ?
      AND (? IS NULL OR search_map.id IN (SELECT value FROM json_each(?)))
    ORDER BY rank
    LIMIT ?";
    io::sqlite_rows(c, sql, &[&ty, &m, &scope, &scope, &limit]).unwrap_or_default()
}
pub fn search_session_ids(c: &Connection, query: &str, ids: &[String]) -> Vec<String> {
    if io::trim(query).is_empty() || ids.is_empty() {
        return vec![];
    }
    let scope = serde_json::to_string(ids).unwrap_or_default();
    let sql = "SELECT search_map.id
    FROM search_map
    CROSS JOIN search_fts ON search_fts.rowid = search_map.rowid
    WHERE search_map.type = 'session'
      AND search_map.id IN (SELECT value FROM json_each(?))
      AND search_fts MATCH ?";
    io::sqlite_rows(c, sql, &[&scope, &quote(query)])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| r.get("id").and_then(|x| x.as_str()).map(String::from))
        .collect()
}
