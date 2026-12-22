// project-files.js: listing and previewing the files of a project folder, never outside it.
use super::node::{self, NodeErr};
use base64::Engine;
use serde_json::{json, Map, Value};
use std::io::Read;

pub const MAX_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_MEDIA_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;
const MEDIA_TYPES: [&str; 7] = ["image", "pdf", "pptx", "docx", "sheet", "video", "audio"];
const SHEET_EXT: [&str; 4] = [".xlsx", ".xlsm", ".xls", ".ods"];
const BINARY_EXTENSIONS: [&str; 46] = [
    ".7z", ".a", ".avi", ".bin", ".bmp", ".class", ".db", ".dmg", ".dll", ".doc", ".docx", ".dylib", ".eot", ".exe", ".gif", ".gz", ".ico",
    ".jar", ".jpeg", ".jpg", ".mov", ".mp3", ".mp4", ".o", ".otf", ".pdf", ".png", ".ppt", ".pptx", ".pyc", ".rar", ".so", ".sqlite",
    ".sqlite3", ".tar", ".tiff", ".ttf", ".wav", ".webm", ".webp", ".woff", ".woff2", ".xls", ".xlsx", ".xz", ".zip",
];

fn av_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        ".mp4" | ".m4v" => "video/mp4",
        ".webm" => "video/webm",
        ".mov" => "video/quicktime",
        ".mkv" => "video/x-matroska",
        ".ogv" => "video/ogg",
        ".mp3" => "audio/mpeg",
        ".wav" => "audio/wav",
        ".ogg" | ".opus" => "audio/ogg",
        ".m4a" => "audio/mp4",
        ".flac" => "audio/flac",
        ".aac" => "audio/aac",
        _ => return None,
    })
}

fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".svg" => "image/svg+xml",
        ".bmp" => "image/bmp",
        ".ico" => "image/x-icon",
        ".avif" => "image/avif",
        _ => return None,
    })
}

fn ext_lower(p: &str) -> String {
    node::extname(p).to_lowercase()
}

pub fn preview_type(file_path: &str) -> &'static str {
    let ext = ext_lower(file_path);
    if image_mime(&ext).is_some() {
        return "image";
    }
    match ext.as_str() {
        ".pdf" => return "pdf",
        ".pptx" => return "pptx",
        ".docx" => return "docx",
        ".html" | ".htm" => return "html",
        _ => {}
    }
    if SHEET_EXT.contains(&ext.as_str()) {
        return "sheet";
    }
    if let Some(m) = av_mime(&ext) {
        return if m.starts_with("video") { "video" } else { "audio" };
    }
    "text"
}

/// None = no limit (audio and video stream from disk)
fn preview_limit(file_path: &str) -> Option<u64> {
    if av_mime(&ext_lower(file_path)).is_some() {
        return None;
    }
    Some(if MEDIA_TYPES.contains(&preview_type(file_path)) { MAX_MEDIA_PREVIEW_BYTES } else { MAX_PREVIEW_BYTES })
}

fn too_large(file_path: &str, size: u64) -> bool {
    preview_limit(file_path).map(|l| size > l).unwrap_or(false)
}

/// Ok((root, resolved)): both real paths, the entry inside the root.
pub fn resolve_project_entry(project_path: &Value, relative_path: &Value) -> Result<(String, String), NodeErr> {
    let project = match project_path {
        Value::String(s) if node::is_absolute(s) => s.clone(),
        _ => return Err("Project path must be absolute".into()),
    };
    let rel = match relative_path {
        Value::Null => String::new(),
        Value::String(s) if !node::is_absolute(s) => s.clone(),
        _ => return Err("Invalid project-relative path".into()),
    };
    resolve_entry(&project, &rel)
}

pub fn resolve_entry(project_path: &str, rel: &str) -> Result<(String, String), NodeErr> {
    if !node::is_absolute(project_path) {
        return Err("Project path must be absolute".into());
    }
    if node::is_absolute(rel) {
        return Err("Invalid project-relative path".into());
    }
    let root = node::realpath(project_path)?;
    let candidate = node::resolve2(&root, rel);
    if !node::is_within_root(&root, &candidate) {
        return Err("Path is outside the project folder".into());
    }
    let resolved = node::realpath(&candidate)?;
    if !node::is_within_root(&root, &resolved) {
        return Err("Path is outside the project folder".into());
    }
    Ok((root, resolved))
}

pub fn is_viewable_file(file_path: &str, meta: &std::fs::Metadata) -> std::io::Result<bool> {
    if !meta.is_file() || too_large(file_path, meta.len()) {
        return Ok(false);
    }
    if MEDIA_TYPES.contains(&preview_type(file_path)) {
        return Ok(true);
    }
    if BINARY_EXTENSIONS.contains(&ext_lower(file_path).as_str()) {
        return Ok(false);
    }
    if meta.len() == 0 {
        return Ok(true);
    }
    let mut f = std::fs::File::open(file_path)?;
    let mut buf = vec![0u8; meta.len().min(8192) as usize];
    let mut got = 0;
    while got < buf.len() {
        let n = f.read(&mut buf[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    Ok(!buf[..got].contains(&0))
}

pub fn list_project_directory(project_path: &Value, relative_path: &Value) -> Result<Vec<Value>, NodeErr> {
    let (root, resolved) = resolve_project_entry(project_path, relative_path)?;
    let dmeta = std::fs::symlink_metadata(&resolved).map_err(|e| NodeErr::io(&e, "lstat", &resolved))?;
    if !dmeta.is_dir() {
        return Err("Path is not a directory".into());
    }
    let rd = std::fs::read_dir(&resolved).map_err(|e| NodeErr::io(&e, "scandir", &resolved))?;
    let mut out: Vec<(String, String, Value)> = vec![];
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        let abs = node::join(&resolved, &name);
        // locked system files (pagefile.sys, ...) can't be inspected: skip them instead of failing the whole folder
        let Ok(meta) = std::fs::symlink_metadata(&abs) else { continue };
        let rel = node::relative(&root, &abs);
        let kind = if meta.is_dir() { "directory" } else if meta.is_file() { "file" } else { "other" };
        let viewable = kind == "file" && is_viewable_file(&abs, &meta).unwrap_or(false);
        let size = if meta.is_dir() && cfg!(windows) { 0 } else { meta.len() };
        let v = json!({
            "name": name, "relativePath": rel, "type": kind, "size": size,
            "viewable": viewable, "previewType": if viewable { Value::from(preview_type(&abs)) } else { Value::Null },
        });
        out.push((kind.to_string(), name, v));
    }
    out.sort_by(|a, b| {
        let ad = a.0 == "directory";
        let bd = b.0 == "directory";
        bd.cmp(&ad).then_with(|| node::natural_cmp(&a.1, &b.1))
    });
    Ok(out.into_iter().map(|x| x.2).collect())
}

pub fn read_project_file(project_path: &Value, relative_path: &Value) -> Result<Map<String, Value>, NodeErr> {
    let (root, resolved) = resolve_project_entry(project_path, relative_path)?;
    read_preview_file(&resolved, Some(&root))
}

/// A local file as a URL the webview can load (Tauri's asset protocol, as shim.js rlFileUrl).
pub fn file_url(p: &str) -> String {
    let s = p.replace('\\', "/");
    let base = if cfg!(windows) { "http://asset.localhost/" } else { "asset://localhost/" };
    format!("{base}{}", encode_uri_component(&s))
}

pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn read_preview_file(file_path: &str, project_root: Option<&str>) -> Result<Map<String, Value>, NodeErr> {
    let meta = std::fs::metadata(file_path).map_err(|e| NodeErr::io(&e, "stat", file_path))?;
    if !is_viewable_file(file_path, &meta).map_err(|e| NodeErr::io(&e, "open", file_path))? {
        let msg = if too_large(file_path, meta.len()) { "File is too large to preview" } else { "File type cannot be previewed" };
        return Err(if meta.is_file() { NodeErr::with_code(msg, "PREVIEW_UNAVAILABLE") } else { NodeErr::msg(msg) });
    }
    let kind = preview_type(file_path);
    let ext = ext_lower(file_path);
    let mut r = Map::new();
    r.insert("filePath".into(), json!(file_path));
    r.insert("previewType".into(), json!(kind));
    r.insert("fileUrl".into(), json!(file_url(file_path)));
    if kind == "html" {
        let root = project_root.map(String::from).unwrap_or_else(|| node::dirname(file_path));
        r.insert("previewUrl".into(), json!(crate::m_files::preview_assets::create_preview_asset_url(file_path, &root)?));
    }
    // The page's own preview pages are served with the app, next to index.html.
    if kind == "pptx" {
        r.insert("previewUrl".into(), json!("pptx-preview.html"));
    }
    if kind == "video" || kind == "audio" {
        r.insert("mimeType".into(), json!(av_mime(&ext)));
        return Ok(r);
    }
    if kind == "docx" || kind == "sheet" {
        r.insert("previewUrl".into(), json!("cl-doc-preview.html"));
    }
    let bytes = std::fs::read(file_path).map_err(|e| NodeErr::io(&e, "open", file_path))?;
    if ["image", "pdf", "pptx", "docx", "sheet"].contains(&kind) {
        let mime: Value = match kind {
            "pdf" => json!("application/pdf"),
            "pptx" => json!("application/vnd.openxmlformats-officedocument.presentationml.presentation"),
            _ => image_mime(&ext).map(Value::from).unwrap_or(Value::Null),
        };
        if !mime.is_null() {
            r.insert("mimeType".into(), mime);
        }
        r.insert("base64".into(), json!(base64::engine::general_purpose::STANDARD.encode(&bytes)));
        return Ok(r);
    }
    r.insert("content".into(), json!(String::from_utf8_lossy(&bytes)));
    Ok(r)
}
