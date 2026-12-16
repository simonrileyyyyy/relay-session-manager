// The project tables (db.js: projects, project_folders, tracks, plan_links and the
// session_meta assignment columns), through m_db.
use crate::m_db;
use rusqlite::types::Value as Sql;
use serde_json::Value;

pub fn sql(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

fn one(sql_text: &str, p: &[&dyn rusqlite::ToSql]) -> Option<Value> {
    m_db::rows(sql_text, p).into_iter().next()
}

pub fn list_projects() -> Vec<Value> {
    m_db::rows("SELECT * FROM projects ORDER BY created", &[])
}
pub fn get_project(id: &str) -> Option<Value> {
    if id.is_empty() {
        return None;
    }
    one("SELECT * FROM projects WHERE id = ?1", &[&id])
}
pub fn get_project_by_slug(slug: &str) -> Option<Value> {
    one("SELECT * FROM projects WHERE slug = ?1", &[&slug])
}

pub struct NewProject<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub slug: &'a str,
    pub root: &'a str,
    pub shared_branch: bool,
    pub branch_name: Option<&'a str>,
    pub now: &'a str,
}
pub fn insert_project(p: &NewProject) {
    m_db::exec(
        "INSERT INTO projects (id, name, slug, root, status, sharedBranch, branchName, created, modified) VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6, ?7, ?7)",
        &[&p.id, &p.name, &p.slug, &p.root, &(p.shared_branch as i64), &p.branch_name, &p.now],
    );
}

const PROJECT_PATCH_KEYS: [&str; 8] = ["name", "status", "sharedBranch", "branchName", "defaultCwd", "snoozedUntil", "snoozedAt", "modified"];
const TRACK_PATCH_KEYS: [&str; 5] = ["name", "cwd", "cli", "status", "sortOrder"];

/// Only whitelisted columns change, in one UPDATE (db.js updatePatch).
fn update_patch(table: &str, allowed: &[&str], id: &str, patch: &[(&str, Value)]) -> usize {
    let mut sets = vec![];
    let mut values: Vec<Sql> = vec![];
    for key in allowed {
        let Some((_, v)) = patch.iter().find(|(k, _)| k == key) else { continue };
        sets.push(format!("{key} = ?"));
        values.push(if *key == "sharedBranch" { Sql::Integer(crate::util::truthy(v) as i64) } else { sql(v) });
    }
    if sets.is_empty() {
        return 0;
    }
    values.push(Sql::Text(id.to_string()));
    let q = format!("UPDATE {table} SET {} WHERE id = ?", sets.join(", "));
    let params: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
    m_db::exec(&q, &params)
}

pub fn update_project(id: &str, patch: &[(&str, Value)]) -> usize {
    update_patch("projects", &PROJECT_PATCH_KEYS, id, patch)
}
pub fn update_track(id: &str, patch: &[(&str, Value)]) -> usize {
    update_patch("tracks", &TRACK_PATCH_KEYS, id, patch)
}

pub fn delete_project(id: &str) {
    m_db::with(|c| {
        let run = || -> rusqlite::Result<()> {
            let tx = c.unchecked_transaction()?;
            tx.execute("UPDATE session_meta SET projectId = NULL, trackId = NULL WHERE projectId = ?1", [id])?;
            tx.execute("DELETE FROM tracks WHERE projectId = ?1", [id])?;
            tx.execute("DELETE FROM schedules WHERE projectId = ?1", [id])?;
            tx.execute("DELETE FROM project_folders WHERE projectId = ?1", [id])?;
            tx.execute("DELETE FROM plan_links WHERE projectId = ?1", [id])?;
            tx.execute("DELETE FROM projects WHERE id = ?1", [id])?;
            tx.commit()
        };
        if let Err(e) = run() {
            log::warn!("[projects] delete {id}: {e}");
        }
    })
}

pub fn list_project_folders(project_id: &str) -> Vec<Value> {
    m_db::rows("SELECT * FROM project_folders WHERE projectId = ?1 ORDER BY sortOrder, path", &[&project_id])
}
pub fn list_all_project_folders() -> Vec<Value> {
    m_db::rows("SELECT * FROM project_folders ORDER BY projectId, sortOrder, path", &[])
}
pub fn upsert_project_folder(project_id: &str, path: &str, mode: &str, source_path: Option<&str>, branch: Option<&str>, sort_order: i64) {
    let source_path = source_path.filter(|s| !s.is_empty());
    let branch = branch.filter(|s| !s.is_empty());
    m_db::exec(
        "INSERT INTO project_folders (projectId, path, mode, sourcePath, branch, sortOrder) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(projectId, path) DO UPDATE SET mode = excluded.mode, sourcePath = excluded.sourcePath, branch = excluded.branch, sortOrder = excluded.sortOrder",
        &[&project_id, &path, &mode, &source_path, &branch, &sort_order],
    );
}
pub fn delete_project_folder(project_id: &str, path: &str) {
    m_db::exec("DELETE FROM project_folders WHERE projectId = ?1 AND path = ?2", &[&project_id, &path]);
}

pub fn list_tracks(project_id: &str) -> Vec<Value> {
    m_db::rows("SELECT * FROM tracks WHERE projectId = ?1 ORDER BY sortOrder, created", &[&project_id])
}
pub fn list_all_tracks() -> Vec<Value> {
    m_db::rows("SELECT * FROM tracks ORDER BY projectId, sortOrder, created", &[])
}
pub fn get_track(id: &str) -> Option<Value> {
    if id.is_empty() {
        return None;
    }
    one("SELECT * FROM tracks WHERE id = ?1", &[&id])
}
pub fn insert_track(id: &str, project_id: &str, name: &str, cwd: Option<&str>, cli: Option<&str>, sort_order: i64, created: &str) {
    let cwd = cwd.filter(|s| !s.is_empty());
    let cli = cli.filter(|s| !s.is_empty());
    m_db::exec(
        "INSERT INTO tracks (id, projectId, name, cwd, cli, status, sortOrder, created) VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7)",
        &[&id, &project_id, &name, &cwd, &cli, &sort_order, &created],
    );
}

/// Sessions keep their project and a snapshot of the track's name; returns their ids.
pub fn delete_track(id: &str, archive_sessions: bool) -> Vec<String> {
    m_db::with(|c| {
        let run = || -> rusqlite::Result<Vec<String>> {
            let tx = c.unchecked_transaction()?;
            let name: Option<String> = tx
                .query_row("SELECT name FROM tracks WHERE id = ?1", [id], |r| r.get(0))
                .map(Some)
                .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })?;
            let Some(name) = name else { return Ok(vec![]) };
            let ids: Vec<String> = {
                let mut st = tx.prepare("SELECT sessionId FROM session_meta WHERE trackId = ?1")?;
                st.query_map([id], |r| r.get::<_, String>(0))?.filter_map(|x| x.ok()).collect()
            };
            tx.execute(
                "UPDATE session_meta SET formerTrackName = ?1, trackId = NULL, archived = CASE WHEN ?2 THEN 1 ELSE archived END WHERE trackId = ?3",
                rusqlite::params![name, archive_sessions as i64, id],
            )?;
            tx.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
            // Rows left in the old schedules table move to the project, like its sessions.
            tx.execute("UPDATE schedules SET trackId = NULL WHERE trackId = ?1", [id])?;
            tx.commit()?;
            Ok(ids)
        };
        run().unwrap_or_else(|e| {
            log::warn!("[projects] delete track {id}: {e}");
            vec![]
        })
    })
}

pub fn set_session_assignment(session_id: &str, project_id: Option<&str>, track_id: Option<&str>) {
    let p = project_id.filter(|s| !s.is_empty());
    let t = track_id.filter(|s| !s.is_empty());
    m_db::exec(
        "INSERT INTO session_meta (sessionId, projectId, trackId) VALUES (?1, ?2, ?3)
         ON CONFLICT(sessionId) DO UPDATE SET projectId = excluded.projectId, trackId = excluded.trackId",
        &[&session_id, &p, &t],
    );
}

#[allow(dead_code)]
pub fn session_project_id(session_id: &str) -> Option<String> {
    one("SELECT projectId FROM session_meta WHERE sessionId = ?1", &[&session_id])
        .and_then(|r| r.get("projectId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from))
}

pub fn insert_plan_link(project_id: &str, file: &str, item_text: &str, session_id: &str, kind: &str, at: &str) {
    m_db::exec(
        "INSERT INTO plan_links (projectId, file, itemText, sessionId, kind, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[&project_id, &file, &item_text, &session_id, &kind, &at],
    );
}
pub fn list_plan_links(project_id: &str) -> Vec<Value> {
    m_db::rows("SELECT * FROM plan_links WHERE projectId = ?1 ORDER BY at", &[&project_id])
}

pub fn is_cache_populated() -> bool {
    m_db::rows("SELECT 1 AS x FROM session_cache LIMIT 1", &[]).len() > 0
}
pub fn is_search_index_populated() -> bool {
    m_db::rows("SELECT 1 AS x FROM search_map WHERE type = 'session' LIMIT 1", &[]).len() > 0
}

/// The session rows buildProjectsFromCache() hands the tree (session_cache + session_meta),
/// without hidden folders, disabled agents and, unless asked, archived sessions.
pub fn cached_sessions(show_archived: bool, hidden: &[String], disabled: &[String]) -> Vec<Value> {
    let rows = m_db::rows(
        "SELECT c.sessionId, c.summary, c.firstPrompt, c.created, c.modified, c.messageCount, c.projectPath, c.slug, c.aiTitle, c.runtime,
                m.name, m.starred, m.archived, m.projectId, m.trackId, m.formerTrackName, m.sessionId AS metaId
         FROM session_cache c LEFT JOIN session_meta m ON m.sessionId = c.sessionId",
        &[],
    );
    let or_null = |v: Option<&Value>| match v {
        Some(x) if crate::util::truthy(x) => x.clone(),
        _ => Value::Null,
    };
    let or_zero = |v: Option<&Value>| match v {
        Some(x) if crate::util::truthy(x) => x.clone(),
        _ => Value::from(0),
    };
    let mut out = vec![];
    for r in rows {
        let pp = r.get("projectPath").and_then(|v| v.as_str()).unwrap_or("");
        if pp.is_empty() || hidden.iter().any(|h| h == pp) {
            continue;
        }
        let runtime = r.get("runtime").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("claude").to_string();
        if disabled.iter().any(|d| *d == runtime) {
            continue;
        }
        let archived = or_zero(r.get("archived"));
        if !show_archived && crate::util::truthy(&archived) {
            continue;
        }
        out.push(serde_json::json!({
            "sessionId": r.get("sessionId"), "summary": r.get("summary"), "firstPrompt": r.get("firstPrompt"),
            "created": r.get("created"), "modified": r.get("modified"), "messageCount": r.get("messageCount"),
            "projectPath": pp, "slug": or_null(r.get("slug")), "aiTitle": or_null(r.get("aiTitle")), "runtime": runtime,
            "name": or_null(r.get("name")), "starred": or_zero(r.get("starred")), "archived": archived,
            "projectId": or_null(r.get("projectId")), "trackId": or_null(r.get("trackId")),
            "formerTrackName": or_null(r.get("formerTrackName")),
        }));
    }
    out
}
