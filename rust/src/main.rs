// Relay, Rust edition. The interface is the same HTML/JS as the Electron app
// (../session-manager/public); this process replaces Electron's main process.
// The page talks to it through window.api (see shim.js), which sends every call
// as one `rl_api` command: a channel name plus its arguments, as in Electron's ipc.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod util;
mod m_agents;
mod m_core;
mod m_db;
mod m_terminal;
mod m_sessions;
mod m_transcript;
mod m_projects;
mod m_files;
mod m_extras;
mod m_harnesses;
mod m_updater;
#[cfg(test)]
mod perf_tests;

use serde_json::Value;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use util::{Args, R};

/// Each module answers the channels it knows and returns None for the rest.
fn dispatch(ch: &str, a: &Args) -> R {
    let modules: [fn(&str, &Args) -> Option<R>; 11] = [
        m_agents::handle,
        m_core::handle,
        m_terminal::handle,
        m_sessions::handle,
        m_transcript::handle,
        m_projects::handle,
        m_files::handle,
        m_extras::handle,
        m_harnesses::handle,
        m_updater::handle,
        m_db::handle,
    ];
    for m in modules {
        if let Some(r) = m(ch, a) {
            return r;
        }
    }
    log::warn!("[api] not implemented: {ch}");
    Ok(Value::Null)
}

/// Keystrokes, resizes and closes: a synchronous command, so Tauri runs them one after another on
/// the main thread in the order the page sent them (rl_api runs each call on its own thread,
/// where two quick keystrokes could swap places). They only hand data to the terminal, so they're quick.
#[tauri::command]
fn rl_send(ch: String, args: Vec<Value>) {
    let a = Args(args);
    if let Err(e) = dispatch(&ch, &a) {
        log::warn!("[send] {ch}: {e}");
    }
}

#[tauri::command]
async fn rl_api(ch: String, args: Vec<Value>) -> Result<Value, String> {
    let a = Args(args);
    let started = std::time::Instant::now();
    let name = ch.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dispatch(&ch, &a)))
            .unwrap_or_else(|_| Err(format!("{ch}: internal error")))
    })
    .await
    .map_err(|e| e.to_string())?;
    let ms = started.elapsed().as_millis();
    if ms > 500 {
        log::info!("[api] slow {name}: {ms} ms");
    }
    if let Err(e) = &res {
        log::warn!("[api] {name}: {e}");
    }
    res
}

fn main() {
    util::init_logging();
    log::info!("Relay Rust {} starting", env!("CARGO_PKG_VERSION"));
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![rl_api, rl_send])
        // HTML previews in the file panel: http://relay-preview.localhost/<token>/<path>
        .register_uri_scheme_protocol("relay-preview", |_ctx, req| m_files::preview_assets::handle_request(&req))
        .setup(|app| {
            util::set_app(app.handle().clone());
            m_db::init();
            let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()));
            // RELAY_CDP_PORT (tests only): lets a test driver attach to the page
            if let Ok(port) = std::env::var("RELAY_CDP_PORT") {
                builder = builder.additional_browser_args(&format!(
                    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}"
                ));
            }
            let win = builder
                .title("Relay")
                .inner_size(1400.0, 900.0)
                .min_inner_size(720.0, 480.0)
                .decorations(false)
                .maximized(true)
                .background_color(tauri::window::Color(11, 12, 14, 255))
                .disable_drag_drop_handler()
                .initialization_script(concat!(include_str!("shim-api.js"), "\n", include_str!("shim.js")))
                .build()?;
            let _ = win.set_focus();
            m_core::hook_file_drops(&win);
            m_core::after_window(app.handle());
            m_terminal::start(app.handle());
            m_sessions::start(app.handle());
            m_projects::set_tree_sessions_provider(m_sessions::build_projects_from_cache);
            m_updater::start(app.handle());
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::Destroyed = e {
                if w.label() == "main" {
                    m_terminal::shutdown();
                    w.app_handle().exit(0);
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Relay");
}
