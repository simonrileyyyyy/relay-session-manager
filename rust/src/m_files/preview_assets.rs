// preview-assets.js: an HTML preview gets an unguessable URL for its asset folder, never a
// file:// URL or the app's API. The handler only serves read-only web assets inside it.
//
// The scheme is `relay-preview`. Tauri serves a custom scheme at http://relay-preview.localhost/
// on Windows and relay-preview://localhost/ elsewhere, so the token is the first path segment
// (Electron had it as the host). main.rs registers it:
//   .register_uri_scheme_protocol("relay-preview", |_ctx, req| m_files::preview_assets::handle_request(&req))
use crate::m_projects::node::{self, NodeErr};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use tauri::http::{Request, Response};

#[allow(dead_code)]
pub const PREVIEW_SCHEME: &str = "relay-preview";
pub const MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Default)]
struct Tokens {
    roots_by_token: HashMap<String, String>,
    tokens_by_root: HashMap<String, String>,
}
static TOKENS: Lazy<Mutex<Tokens>> = Lazy::new(|| Mutex::new(Tokens::default()));

fn mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        ".html" | ".htm" => "text/html",
        ".js" | ".mjs" => "text/javascript",
        ".css" => "text/css",
        ".json" => "application/json",
        ".csv" => "text/csv",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".avif" => "image/avif",
        ".svg" => "image/svg+xml",
        ".bmp" => "image/bmp",
        ".ico" => "image/x-icon",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",
        ".ttf" => "font/ttf",
        ".otf" => "font/otf",
        _ => return None,
    })
}

/// preview-assets.js within(): inside the root (the root itself counts).
fn within(root: &str, target: &str) -> bool {
    let rel = node::relative(root, target);
    rel != ".." && !rel.starts_with(&format!("..{}", node::SEP)) && !node::is_absolute(&rel)
}

fn origin() -> &'static str {
    if cfg!(windows) { "http://relay-preview.localhost/" } else { "relay-preview://localhost/" }
}

pub fn create_preview_asset_url(file_path: &str, project_root: &str) -> Result<String, NodeErr> {
    let root = node::realpath(project_root)?;
    let file = node::realpath(file_path)?;
    if !within(&root, &file) {
        return Err("Preview file is outside its asset folder".into());
    }
    let token = {
        let mut t = TOKENS.lock();
        match t.tokens_by_root.get(&root) {
            Some(x) => x.clone(),
            None => {
                let mut bytes = [0u8; 24];
                for chunk in bytes.chunks_mut(16) {
                    let u = uuid::Uuid::new_v4();
                    let n = chunk.len();
                    chunk.copy_from_slice(&u.as_bytes()[..n]);
                }
                let tok = hex::encode(bytes);
                t.tokens_by_root.insert(root.clone(), tok.clone());
                t.roots_by_token.insert(tok.clone(), root.clone());
                tok
            }
        }
    };
    let rel = node::relative(&root, &file).split(node::SEP).map(crate::m_projects::project_files::encode_uri_component).collect::<Vec<_>>().join("/");
    Ok(format!("{}{token}/{rel}", origin()))
}

/// decodeURIComponent: Err on a malformed escape or invalid UTF-8.
pub fn decode_uri_component(s: &str) -> Result<String, ()> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3).ok_or(())?;
            if !h.iter().all(|c| c.is_ascii_hexdigit()) {
                return Err(());
            }
            out.push(u8::from_str_radix(std::str::from_utf8(h).map_err(|_| ())?, 16).map_err(|_| ())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn has_dot_part(p: &str) -> bool {
    p.split(['/', '\\']).any(|part| part.starts_with('.'))
}

/// (status, content type, body)
pub fn serve(method: &str, path_and_query: &str) -> (u16, Option<&'static str>, Vec<u8>) {
    if method != "GET" && method != "HEAD" {
        return (405, None, vec![]);
    }
    let path = path_and_query.split(['?', '#']).next().unwrap_or("");
    let path = path.strip_prefix('/').unwrap_or(path);
    let (token, rest) = path.split_once('/').unwrap_or((path, ""));
    let Some(root) = TOKENS.lock().roots_by_token.get(token).cloned() else { return (404, None, vec![]) };
    let Ok(relative) = decode_uri_component(rest) else { return (404, None, vec![]) };
    // Do not expose dotfiles, repository metadata or hidden configuration.
    if has_dot_part(&relative) {
        return (403, None, vec![]);
    }
    let candidate = node::resolve2(&root, &relative);
    if !within(&root, &candidate) {
        return (403, None, vec![]);
    }
    let Ok(resolved) = node::realpath(&candidate) else { return (404, None, vec![]) };
    if !within(&root, &resolved) || node::relative(&root, &resolved).split(node::SEP).any(|p| p.starts_with('.')) {
        return (403, None, vec![]);
    }
    let Some(m) = mime(&node::extname(&resolved).to_lowercase()) else { return (403, None, vec![]) };
    let Ok(meta) = std::fs::metadata(&resolved) else { return (404, None, vec![]) };
    if !meta.is_file() {
        return (404, None, vec![]);
    }
    if meta.len() > MAX_ASSET_BYTES {
        return (413, None, vec![]);
    }
    if method == "HEAD" {
        return (200, Some(m), vec![]);
    }
    match std::fs::read(&resolved) {
        Ok(b) => (200, Some(m), b),
        Err(_) => (404, None, vec![]),
    }
}

/// The protocol handler for main.rs (see the top of this file).
#[allow(dead_code)]
pub fn handle_request(req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let pq = req.uri().path_and_query().map(|x| x.as_str().to_string()).unwrap_or_else(|| req.uri().path().to_string());
    let (status, ctype, body) = serve(req.method().as_str(), &pq);
    let mut b = Response::builder()
        .status(status)
        .header("Access-Control-Allow-Origin", "*")
        .header("Access-Control-Allow-Methods", "GET, HEAD")
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff");
    if let Some(c) = ctype {
        b = b.header("Content-Type", c);
    }
    b.body(body).unwrap_or_else(|_| Response::new(vec![]))
}
