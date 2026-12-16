// Project templates (projects.js). A template is a folder under <data dir>/templates/<kind>/
// with a template.json ({ name, description, tracks }) and the files a new project starts
// with. They are seeded the first time the folder is missing (from the Electron app's own
// templates folder when the user has one, else from the copies built into this app); after
// that they are the user's to edit, and a new folder there is a new template.
use super::node;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};

const TEMPLATE_META: &str = "template.json";

/// The app's own templates (session-manager/templates), built in.
const BUNDLED: [(&str, &str); 9] = [
    ("customer/CLAUDE.md", include_str!("templates/customer/CLAUDE.md")),
    ("customer/contacts.md", include_str!("templates/customer/contacts.md")),
    ("customer/proposals/README.md", include_str!("templates/customer/proposals/README.md")),
    ("customer/template.json", include_str!("templates/customer/template.json")),
    ("feature/CLAUDE.md", include_str!("templates/feature/CLAUDE.md")),
    ("feature/template.json", include_str!("templates/feature/template.json")),
    ("research/CLAUDE.md", include_str!("templates/research/CLAUDE.md")),
    ("research/notes/README.md", include_str!("templates/research/notes/README.md")),
    ("research/template.json", include_str!("templates/research/template.json")),
];

/// Tests point this elsewhere.
pub static TEMPLATES_DIR: Lazy<Mutex<Option<String>>> = Lazy::new(|| Mutex::new(None));

pub fn templates_root() -> String {
    if let Some(d) = TEMPLATES_DIR.lock().clone() {
        return d;
    }
    crate::util::data_dir().join("templates").to_string_lossy().into_owned()
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let ft = e.file_type()?;
        let dest = to.join(e.file_name());
        if ft.is_dir() {
            copy_dir(&e.path(), &dest)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

/// Seed the templates when the folder does not exist yet. Never overwrites.
fn seed_templates() -> bool {
    let dir = templates_root();
    if node::exists(&dir) {
        return false;
    }
    let electron = crate::util::electron_data_dir().join("templates");
    let r = if TEMPLATES_DIR.lock().is_none() && electron.is_dir() {
        copy_dir(&electron, std::path::Path::new(&dir))
    } else {
        (|| {
            for (rel, text) in BUNDLED {
                let p = std::path::Path::new(&dir).join(rel);
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(p, text)?;
            }
            Ok(())
        })()
    };
    if let Err(e) = r {
        log::error!("[projects] could not seed templates into {dir}: {e}");
        return false;
    }
    true
}

pub struct TemplateTrack {
    pub name: String,
    pub cli: Option<String>,
}
pub struct Template {
    pub kind: String,
    pub dir: String,
    pub name: String,
    pub description: String,
    pub tracks: Vec<TemplateTrack>,
}

fn kind_ok(k: &str) -> bool {
    let b = k.as_bytes();
    !b.is_empty() && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn read_template(kind: &Value) -> Option<Template> {
    let kind = kind.as_str().filter(|k| kind_ok(k))?;
    let dir = node::join(&templates_root(), kind);
    let meta_path = node::join(&dir, TEMPLATE_META);
    let text = std::fs::read(&meta_path).ok()?;
    let meta: Value = serde_json::from_slice(strip_bom(&text)).ok()?;
    let tracks = meta
        .get("tracks")
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .map(|t| if t.is_string() { json!({ "name": t }) } else { t.clone() })
                .filter(|t| t.get("name").and_then(|n| n.as_str()).map(|n| !n.trim().is_empty()).unwrap_or(false))
                .map(|t| TemplateTrack {
                    name: t["name"].as_str().unwrap_or("").trim().to_string(),
                    cli: t.get("cli").and_then(|c| c.as_str()).filter(|c| !c.is_empty()).map(String::from),
                })
                .collect()
        })
        .unwrap_or_default();
    let name = meta.get("name").and_then(|n| n.as_str()).map(|n| n.trim()).filter(|n| !n.is_empty()).unwrap_or(kind).to_string();
    let description = meta.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string();
    Some(Template { kind: kind.to_string(), dir, name, description, tracks })
}

fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)
}

fn tracks_json(t: &Template) -> Value {
    Value::Array(t.tracks.iter().map(|x| json!({ "name": x.name, "cli": x.cli })).collect())
}

pub fn list_templates() -> Value {
    seed_templates();
    let dir = templates_root();
    let mut list: Vec<Template> = vec![];
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            if let Some(t) = read_template(&json!(e.file_name().to_string_lossy())) {
                list.push(t);
            }
        }
    }
    list.sort_by(|a, b| node::locale_cmp(&a.name, &b.name));
    json!({
        "dir": dir,
        "templates": list.iter().map(|t| json!({ "kind": t.kind, "name": t.name, "description": t.description, "tracks": tracks_json(t) })).collect::<Vec<_>>(),
    })
}

static VAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\{\{\s*(name|slug|root)\s*\}\}").unwrap());

pub fn render_template_text(text: &str, name: &str, slug: &str, root: &str) -> String {
    VAR_RE
        .replace_all(text, |c: &regex::Captures| match &c[1] {
            "name" => name.to_string(),
            "slug" => slug.to_string(),
            _ => root.to_string(),
        })
        .into_owned()
}

/// Copy a template's files into a new project folder (markdown gets {{name}}, {{slug}} and
/// {{root}} filled in). Returns the brief header from the template's CLAUDE.md, or None.
pub fn apply_template(t: &Template, root: &str, name: &str, slug: &str) -> std::io::Result<Option<String>> {
    let mut header: Option<String> = None;
    fn walk(from: &str, rel: &str, root: &str, vars: (&str, &str, &str), header: &mut Option<String>) -> std::io::Result<()> {
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let fname = e.file_name().to_string_lossy().into_owned();
            let child = if rel.is_empty() { fname.clone() } else { node::join(rel, &fname) };
            let source = node::join(from, &fname);
            let ft = e.file_type()?;
            if ft.is_dir() {
                std::fs::create_dir_all(node::join(root, &child))?;
                walk(&source, &child, root, vars, header)?;
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            if rel.is_empty() && fname == TEMPLATE_META {
                continue;
            }
            if rel.is_empty() && super::projects::BRIEF_FILES.contains(&fname.as_str()) {
                if fname == "CLAUDE.md" || (fname == "AGENTS.md" && header.is_none()) {
                    let text = String::from_utf8_lossy(&std::fs::read(&source)?).into_owned();
                    *header = Some(render_template_text(&text, vars.0, vars.1, vars.2).trim_end().to_string() + "\n");
                }
                continue;
            }
            let dest = node::join(root, &child);
            if node::exists(&dest) {
                continue;
            }
            if fname.to_lowercase().ends_with(".md") {
                let text = String::from_utf8_lossy(&std::fs::read(&source)?).into_owned();
                std::fs::write(&dest, render_template_text(&text, vars.0, vars.1, vars.2))?;
            } else {
                std::fs::copy(&source, &dest)?;
            }
        }
        Ok(())
    }
    walk(&t.dir, "", root, (name, slug, root), &mut header)?;
    Ok(header)
}
