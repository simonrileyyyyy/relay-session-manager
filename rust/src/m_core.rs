// Settings, dialogs, clipboard, opening links/files/folders, zoom, version.
use crate::m_db;
use crate::util::{self, ok, Args, R};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::Manager;

pub fn after_window(_app: &tauri::AppHandle) {}

/// Defaults under global and project settings (SETTING_DEFAULTS in the Electron main.js).
pub fn setting_defaults() -> Value {
    json!({
        "permissionMode": null, "dangerouslySkipPermissions": false, "worktree": false, "worktreeName": "",
        "chrome": false, "preLaunchCmd": "", "addDirs": "", "model": "", "effort": "", "remoteControl": "",
        "visibleSessionCount": 5, "sidebarWidth": 340, "terminalTheme": "relay", "mcpEmulation": false,
        "shellProfile": "auto", "codexSandbox": "workspace-write", "codexApproval": "", "codexModel": "", "codexEffort": ""
    })
}

/// Defaults, then global, then project; a key saved as null still wins (only "never saved" falls through).
pub fn effective_settings(project_path: Option<&str>) -> Value {
    let mut eff = setting_defaults();
    let global = m_db::global();
    let project = match project_path {
        Some(p) if !p.is_empty() => m_db::get_setting(&format!("project:{p}")),
        _ => Value::Null,
    };
    if let Value::Object(e) = &mut eff {
        let keys: Vec<String> = e.keys().cloned().collect();
        for k in keys {
            if let Some(v) = global.get(&k) {
                e.insert(k.clone(), v.clone());
            }
            if let Some(v) = project.get(&k) {
                e.insert(k.clone(), v.clone());
            }
        }
    }
    eff
}

fn disabled_harnesses(global: &Value) -> Vec<String> {
    let mut v: Vec<String> = global
        .get("disabledHarnesses")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn set_setting(key: &str, mut value: Value) -> R {
    let before = if key == "global" { Some(disabled_harnesses(&m_db::global())) } else { None };
    if key == "global" {
        // at least one agent stays on, or there is nothing to start
        if let Some(list) = value.get("disabledHarnesses").and_then(|x| x.as_array()).cloned() {
            let launchable = crate::m_harnesses::launchable_ids();
            let disabled: Vec<String> = list.iter().filter_map(|s| s.as_str().map(String::from)).collect();
            if !launchable.is_empty() && launchable.iter().all(|id| disabled.contains(id)) {
                let b = before.clone().unwrap_or_default();
                let keep = launchable.iter().find(|id| !b.contains(id)).cloned().unwrap_or_else(|| launchable[0].clone());
                log::warn!("[harness-toggle] refusing to disable every CLI; keeping {keep} on");
                let kept: Vec<Value> = disabled.into_iter().filter(|id| *id != keep).map(Value::String).collect();
                value["disabledHarnesses"] = Value::Array(kept);
            }
        }
    }
    m_db::set_setting(key, &value);
    if key == "global" {
        crate::m_updater::apply_pref();
        let after = disabled_harnesses(&value);
        if before.as_ref() != Some(&after) {
            crate::m_harnesses::on_enabled_changed();
            util::emit("harnesses-changed", json!([]));
        }
    }
    Ok(json!({ "ok": true }))
}

/// Programs and scripts are never launched from the app: they are shown in their folder instead.
fn runnable(p: &Path) -> bool {
    const EXT: &[&str] = &[
        "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi", "msp", "scr", "lnk", "url", "hta",
        "cpl", "jar", "reg", "pif", "app", "command", "sh", "bash", "zsh", "py", "pyw", "rb", "pl", "appref-ms", "application", "gadget",
        "inf", "scf", "ws",
    ];
    p.extension().and_then(|e| e.to_str()).map(|e| EXT.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

/// Show a file selected in Explorer / Finder.
pub fn reveal(p: &Path) -> bool {
    if !p.exists() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let arg = format!("/select,\"{}\"", p.display());
        // A replacement file manager set as the folder opener (e.g. Rusty Files) gets the
        // request directly: same Explorer-style /select argument, no hop through Explorer.
        let exe = folder_opener().unwrap_or_else(|| "explorer.exe".into());
        if std::process::Command::new(&exe).raw_arg(&arg).spawn().is_ok() {
            return true;
        }
        return std::process::Command::new("explorer.exe").raw_arg(arg).spawn().is_ok();
    }
    #[cfg(target_os = "macos")]
    {
        return std::process::Command::new("open").arg("-R").arg(p).spawn().is_ok();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return open::that_detached(p.parent().unwrap_or(p)).is_ok();
    }
}

/// The program registered to open folders, when it isn't Explorer: read from
/// HKCU (then HKLM) Classes\Folder\shell\open\command, e.g. `"C:\...\rustyfiles.exe" "%1"`.
#[cfg(windows)]
pub fn folder_opener() -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_RT_REG_EXPAND_SZ};
    let sub: Vec<u16> = "Software\\Classes\\Folder\\shell\\open\\command\0".encode_utf16().collect();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let rc = unsafe { RegGetValueW(root, sub.as_ptr(), std::ptr::null(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut len) };
        if rc != 0 {
            continue;
        }
        let cmd = String::from_utf16_lossy(&buf[..(len as usize / 2)]).trim_end_matches('\0').trim().to_string();
        let exe = match cmd.strip_prefix('"') {
            Some(r) => r.split('"').next().unwrap_or("").to_string(),
            None => cmd.split_whitespace().next().unwrap_or("").to_string(),
        };
        if exe.is_empty() || exe.to_ascii_lowercase().ends_with("explorer.exe") || !Path::new(&exe).is_file() {
            return None;
        }
        return Some(exe);
    }
    None
}

/// Open a file in its default app; programs are revealed instead.
pub fn open_file(target: &str) -> Value {
    let p = PathBuf::from(target);
    if !p.is_absolute() || !p.exists() {
        return json!({ "error": "File not found" });
    }
    let real = std::fs::canonicalize(&p).map(strip_verbatim).unwrap_or(p);
    if real.is_dir() {
        return match open::that_detached(&real) { Ok(()) => json!({ "ok": true }), Err(e) => json!({ "error": e.to_string() }) };
    }
    if runnable(&real) {
        reveal(&real);
        return json!({ "ok": true, "revealed": true });
    }
    match open::that_detached(&real) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

/// canonicalize() on Windows returns \\?\C:\... ; most programs want C:\...
pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest.to_string());
    }
    p
}

fn local_pick_dir(d: &str) -> bool {
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let b = d.as_bytes();
    d.len() > 1 && b[1] == b':' && d[..1].eq_ignore_ascii_case(&sys[..1]) && !regex::Regex::new("(?i)My Drive|Google Drive|OneDrive").unwrap().is_match(d)
}
static LAST_PICK: parking_lot::Mutex<String> = parking_lot::Mutex::new(String::new());

fn pick_files() -> Value {
    let last = LAST_PICK.lock().clone();
    let start = if local_pick_dir(&last) {
        PathBuf::from(last)
    } else {
        let shots = dirs::picture_dir().map(|d| d.join("Screenshots"));
        match shots {
            Some(s) if s.exists() => s,
            _ => dirs::download_dir().unwrap_or_else(util::home),
        }
    };
    let picked = rfd::FileDialog::new().set_directory(start).pick_files();
    match picked {
        Some(v) if !v.is_empty() => {
            if let Some(d) = v[0].parent() {
                *LAST_PICK.lock() = d.to_string_lossy().into_owned();
            }
            json!(v.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>())
        }
        _ => json!([]),
    }
}

fn save_image(bytes: &Value, ext: &str) -> Value {
    let safe = if regex::Regex::new("(?i)^(png|jpg|jpeg|gif|webp|bmp)$").unwrap().is_match(ext) { ext.to_ascii_lowercase() } else { "png".into() };
    // the page sends a Uint8Array, which arrives as {"0":..,"1":..} or as an array
    let data: Vec<u8> = match bytes {
        Value::Array(a) => a.iter().map(|v| v.as_u64().unwrap_or(0) as u8).collect(),
        Value::Object(m) => {
            let mut v: Vec<(usize, u8)> = m.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.as_u64()? as u8))).collect();
            v.sort_by_key(|x| x.0);
            v.into_iter().map(|x| x.1).collect()
        }
        _ => vec![],
    };
    save_bytes(&data, &safe)
}

fn save_bytes(data: &[u8], safe: &str) -> Value {
    if data.is_empty() || data.len() > 40 * 1024 * 1024 {
        return Value::Null;
    }
    let dir = std::env::temp_dir().join("relay-attachments");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                if m.elapsed().map(|d| d.as_secs() > 7 * 86400).unwrap_or(false) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    let name = format!("pasted-{}-{}.{}", chrono::Utc::now().timestamp_millis(), &uuid::Uuid::new_v4().simple().to_string()[..4], safe);
    let f = dir.join(name);
    match std::fs::write(&f, data) {
        Ok(()) => Value::String(f.to_string_lossy().into_owned()),
        Err(_) => Value::Null,
    }
}

/// The picture on the clipboard, saved as a PNG beside other pasted pictures, so the terminal
/// can show what was attached. None when there is no picture.
fn clipboard_image() -> Value {
    let Ok(img) = arboard::Clipboard::new().and_then(|mut c| c.get_image()) else { return Value::Null };
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width as u32, img.height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let Ok(mut w) = enc.write_header() else { return Value::Null };
        if w.write_image_data(&img.bytes).is_err() {
            return Value::Null;
        }
    }
    save_bytes(&out, "png")
}

fn clipboard_read() -> Value {
    match arboard::Clipboard::new() {
        Ok(mut c) => {
            let text = c.get_text().unwrap_or_default();
            let has_image = c.get_image().is_ok();
            let has_files = c.get().file_list().map(|l| !l.is_empty()).unwrap_or(false);
            json!({ "text": text, "hasImage": has_image, "hasFiles": has_files })
        }
        Err(e) => json!({ "text": "", "error": e.to_string() }),
    }
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "set-setting" => Some(set_setting(&a.str(0), a.val(1).clone())),
        "get-effective-settings" => ok(effective_settings(a.opt_str(0).as_deref())),
        "get-app-version" => ok(env!("CARGO_PKG_VERSION")),
        "open-external" => {
            let url = a.str(0);
            if regex::Regex::new("(?i)^https?://").unwrap().is_match(&url) {
                let _ = open::that_detached(&url);
            }
            ok(Value::Null)
        }
        "open-path" => {
            let p = PathBuf::from(a.str(0));
            if !p.is_dir() {
                return ok(json!({ "error": "Not a folder" }));
            }
            ok(match open::that_detached(&p) { Ok(()) => json!({ "ok": true }), Err(e) => json!({ "error": e.to_string() }) })
        }
        "rl-open-file" => ok(open_file(&a.str(0))),
        "cl-reveal" => ok(reveal(Path::new(&a.str(0)))),
        "rl-path-kind" => ok(match std::fs::metadata(a.str(0)) {
            Ok(m) => json!({ "kind": if m.is_dir() { "dir" } else { "file" } }),
            Err(_) => json!({ "kind": null }),
        }),
        "clipboard-write-text" => {
            if let Value::String(s) = a.val(0) {
                if let Ok(mut c) = arboard::Clipboard::new() {
                    let _ = c.set_text(s.clone());
                }
            }
            ok(Value::Null)
        }
        "rl-clipboard-read" => ok(clipboard_read()),
        "rl-clipboard-image" => ok(clipboard_image()),
        "browse-folder" => ok(rfd::FileDialog::new().set_title("Choose a folder").pick_folder().map(|p| p.to_string_lossy().into_owned())),
        "cl-pick-files" => ok(pick_files()),
        "cl-save-image" => ok(save_image(a.val(0), &a.str(1))),
        "rl-set-zoom" => {
            let f = a.f64(0).clamp(0.5, 3.0);
            if let Some(w) = util::app().and_then(|h| h.get_webview_window("main")) {
                let _ = w.set_zoom(if f > 0.0 { f } else { 1.0 });
            }
            ok(Value::Null)
        }
        "set-titlebar-colors" => ok(Value::Null), // the page paints its own window buttons
        _ => None,
    }
}

/// Paths of files dropped from Explorer, Rusty Files or any other app. WebView2 gives the
/// page File objects without paths; the page passes them back with
/// chrome.webview.postMessageWithAdditionalObjects('rl-drop:<id>', files), and WebView2
/// hands the host each one as an ICoreWebView2File that knows its path.
#[cfg(windows)]
pub fn hook_file_drops(win: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2File, ICoreWebView2WebMessageReceivedEventArgs2};
    use webview2_com::{take_pwstr, WebMessageReceivedEventHandler};
    use windows_core::{Interface, PWSTR};
    let _ = win.with_webview(|wv| unsafe {
        let Ok(core) = wv.controller().CoreWebView2() else { return };
        let handler = WebMessageReceivedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut m = PWSTR::null();
            if args.TryGetWebMessageAsString(&mut m).is_err() {
                return Ok(());
            }
            let msg = take_pwstr(m);
            let Some(id) = msg.strip_prefix("rl-drop:") else { return Ok(()) };
            let mut paths: Vec<String> = Vec::new();
            if let Ok(a2) = args.cast::<ICoreWebView2WebMessageReceivedEventArgs2>() {
                if let Ok(objs) = a2.AdditionalObjects() {
                    let mut n = 0u32;
                    let _ = objs.Count(&mut n);
                    for i in 0..n {
                        let path = objs.GetValueAtIndex(i).ok().and_then(|o| o.cast::<ICoreWebView2File>().ok()).and_then(|f| {
                            let mut p = PWSTR::null();
                            f.Path(&mut p).ok().map(|_| take_pwstr(p))
                        });
                        paths.push(path.unwrap_or_default());
                    }
                }
            }
            crate::util::emit("rl-drop-paths", json!([id, paths]));
            Ok(())
        }));
        let mut token = 0i64;
        if let Err(e) = core.add_WebMessageReceived(&handler, &mut token) {
            log::warn!("[drop] could not watch dropped files: {e}");
        }
    });
}
#[cfg(not(windows))]
pub fn hook_file_drops(_win: &tauri::WebviewWindow) {}
