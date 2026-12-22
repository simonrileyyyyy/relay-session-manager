// The few session_meta / plan_links reads and writes open-terminal and the
// session re-keying need (db.js getMeta, setSessionAssignment,
// copySessionAssignment, moveSessionAssignment, rekeyPlanLinks, and
// projects.js recordLaunchAssignment / recordPlanLink), on the shared database.
use crate::m_db;
use serde_json::Value;

pub fn get_meta(session_id: &str) -> Option<Value> {
    m_db::rows("SELECT * FROM session_meta WHERE sessionId = ?1", &[&session_id]).into_iter().next()
}

fn s(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(x)) if !x.is_empty() => Some(x.clone()),
        _ => None,
    }
}

pub fn meta_field(meta: &Option<Value>, key: &str) -> Option<String> {
    s(meta.as_ref().and_then(|m| m.get(key)))
}

pub fn set_assignment(session_id: &str, project_id: Option<&str>, track_id: Option<&str>) {
    m_db::exec(
        "INSERT INTO session_meta (sessionId, projectId, trackId) VALUES (?1, ?2, ?3)
         ON CONFLICT(sessionId) DO UPDATE SET projectId = excluded.projectId, trackId = excluded.trackId",
        &[&session_id, &project_id, &track_id],
    );
}

/// A fork inherits its parent's project and track.
pub fn copy_assignment(from: &str, to: &str) -> bool {
    let meta = get_meta(from);
    let p = meta_field(&meta, "projectId");
    let t = meta_field(&meta, "trackId");
    if meta.is_none() || (p.is_none() && t.is_none()) {
        return false;
    }
    set_assignment(to, p.as_deref(), t.as_deref());
    true
}

/// A session that ran under a temporary id moves its filing to the real one.
pub fn move_assignment(from: &str, to: &str) -> bool {
    let copied = copy_assignment(from, to);
    if copied {
        set_assignment(from, None, None);
    }
    copied
}

pub fn rekey_plan_links(from: &str, to: &str) {
    m_db::exec("UPDATE plan_links SET sessionId = ?1 WHERE sessionId = ?2", &[&to, &from]);
}

fn project_exists(id: &str) -> bool {
    !m_db::rows("SELECT id FROM projects WHERE id = ?1", &[&id]).is_empty()
}

/// projects.recordLaunchAssignment: a brand-new session launched with a projectId is filed there.
pub fn record_launch_assignment(session_id: &str, options: &Value) -> Option<(String, Option<String>)> {
    let project_id = s(options.get("projectId"))?;
    if !project_exists(&project_id) {
        return None;
    }
    let mut track_id = s(options.get("trackId"));
    if let Some(t) = &track_id {
        let ok = m_db::rows("SELECT projectId FROM tracks WHERE id = ?1", &[t])
            .first()
            .and_then(|r| r.get("projectId").and_then(|v| v.as_str()).map(|p| p == project_id))
            .unwrap_or(false);
        if !ok {
            track_id = None;
        }
    }
    set_assignment(session_id, Some(&project_id), track_id.as_deref());
    Some((project_id, track_id))
}

/// projects.recordPlanLink: remember which session started an item of the plan.
pub fn record_plan_link(project_id: &str, kind: &str, item_text: &str, session_id: &str, link_kind: &str) -> bool {
    if !project_exists(project_id) || item_text.is_empty() || session_id.is_empty() {
        return false;
    }
    let file = if kind == "todos" { "todos" } else { "plan" };
    let at = crate::util::now_iso();
    m_db::exec(
        "INSERT INTO plan_links (projectId, file, itemText, sessionId, kind, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[&project_id, &file, &item_text, &session_id, &link_kind, &at],
    );
    true
}
