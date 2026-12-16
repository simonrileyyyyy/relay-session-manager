// file-management.js: reveal, open, rename and trash entries of a project folder.
use crate::m_projects::node::{self, NodeErr};
use crate::m_projects::project_files::resolve_entry;
use serde_json::{json, Map, Value};
use std::fs::Metadata;

/// Resolve the parent, not the leaf: renaming/trashing a symlink must act on the link itself.
/// Parents still have to resolve inside the project. Returns (root, filePath, lstat).
pub fn resolve_managed_entry(project_path: &Value, relative_path: &Value) -> Result<(String, String, Metadata), NodeErr> {
    let rel = match relative_path {
        Value::String(s) if !s.is_empty() && !node::is_absolute(s) => s.clone(),
        _ => return Err("Invalid project-relative path".into()),
    };
    let (root, _) = crate::m_projects::project_files::resolve_project_entry(project_path, &Value::Null)?;
    let candidate = node::resolve2(&root, &rel);
    if candidate == root {
        return Err("The project folder itself cannot be changed".into());
    }
    let (_, parent) = resolve_entry(&root, &node::relative(&root, &node::dirname(&candidate)))?;
    let file_path = node::join(&parent, &node::basename(&candidate));
    let meta = std::fs::symlink_metadata(&file_path).map_err(|e| NodeErr::io(&e, "lstat", &file_path))?;
    Ok((root, file_path, meta))
}

/// What identifies an entry across a confirmation (Node compares ino and dev).
#[cfg(windows)]
fn identity(m: &Metadata) -> (u64, u64, u32, bool) {
    use std::os::windows::fs::MetadataExt;
    (m.creation_time(), m.last_write_time(), m.file_attributes(), m.file_type().is_symlink())
}
#[cfg(unix)]
fn identity(m: &Metadata) -> (u64, u64, u32, bool) {
    use std::os::unix::fs::MetadataExt;
    (m.ino(), m.dev(), 0, false)
}

fn confirm_trash(file_path: &str, is_dir: bool) -> bool {
    let dest = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
    let mut d = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(format!("Move \"{}\" to the {dest}?", node::basename(file_path)))
        .set_description(format!(
            "Move \"{}\" to the {dest}?\n\n{} can be restored from the {dest}. Open previews of this item will close; unsaved edits will be discarded.",
            node::basename(file_path),
            if is_dir { "The folder and its contents" } else { "The file" }
        ))
        .set_buttons(rfd::MessageButtons::OkCancel);
    if let Some(w) = crate::util::app().and_then(|a| tauri::Manager::get_webview_window(a, "main")) {
        d = d.set_parent(&w);
    }
    matches!(d.show(), rfd::MessageDialogResult::Ok | rfd::MessageDialogResult::Yes)
}

pub fn manage_project_entry(project_path: &Value, relative_path: &Value, action: &Value, new_name: &Value) -> Result<Map<String, Value>, NodeErr> {
    manage_with(project_path, relative_path, action, new_name, &confirm_trash)
}

pub fn manage_with(
    project_path: &Value,
    relative_path: &Value,
    action: &Value,
    new_name: &Value,
    confirm: &dyn Fn(&str, bool) -> bool,
) -> Result<Map<String, Value>, NodeErr> {
    let (_, file_path, meta) = resolve_managed_entry(project_path, relative_path)?;
    let mut result = Map::new();
    result.insert("action".into(), action.clone());
    result.insert("projectPath".into(), project_path.clone());
    result.insert("relativePath".into(), relative_path.clone());
    result.insert("filePath".into(), json!(file_path));
    match action.as_str() {
        Some("reveal") => {
            crate::m_core::reveal(std::path::Path::new(&file_path));
        }
        Some("open-folder") => {
            if !meta.is_dir() {
                return Err("Not a folder".into());
            }
            open::that_detached(&file_path).map_err(|e| NodeErr::msg(e.to_string()))?;
        }
        Some("rename") => {
            let name = new_name.as_str().unwrap_or("");
            if !new_name.is_string() || name.trim().is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
                return Err("Enter a file or folder name without path separators".into());
            }
            let new_path = node::join(&node::dirname(&file_path), name);
            if new_path == file_path {
                result.insert("cancelled".into(), json!(true));
                return Ok(result);
            }
            // lstat also catches dangling symlinks, which exists() would miss.
            match std::fs::symlink_metadata(&new_path) {
                Ok(_) => return Err("A file or folder with that name already exists".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(NodeErr::io(&e, "lstat", &new_path)),
            }
            std::fs::rename(&file_path, &new_path).map_err(|e| NodeErr::io(&e, "rename", &file_path))?;
            let rel = relative_path.as_str().unwrap_or("");
            result.insert("newFilePath".into(), json!(new_path));
            result.insert("newRelativePath".into(), json!(node::join(&node::dirname(rel), name)));
        }
        Some("trash") => {
            if !confirm(&file_path, meta.is_dir()) {
                result.insert("cancelled".into(), json!(true));
                return Ok(result);
            }
            // The confirmation takes time: recheck before acting in case the item or one of
            // its parents was replaced while the dialog was open.
            let (_, current, cmeta) = resolve_managed_entry(project_path, relative_path)?;
            if current != file_path || identity(&cmeta) != identity(&meta) {
                return Err("The item changed while confirming. Refresh the files and try again.".into());
            }
            trash::delete(&file_path).map_err(|e| NodeErr::msg(e.to_string()))?;
        }
        _ => return Err("Unknown file action".into()),
    }
    Ok(result)
}
