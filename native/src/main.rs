// Relay: the interface and the backend in one Rust program. Backend modules answer
// `dispatch(channel, args)` and report through util::emit; ui/ draws everything.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;
mod only;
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
mod takeover;
mod warm;
#[cfg(test)]
mod perf_tests;

use serde_json::Value;
use util::{Args, R};

/// Each module answers the channels it knows and returns None for the rest.
fn dispatch(ch: &str, a: &Args) -> R {
    let modules: [fn(&str, &Args) -> Option<R>; 11] = [
        m_agents::handle, m_core::handle, m_terminal::handle, m_sessions::handle, m_transcript::handle, m_projects::handle,
        m_files::handle, m_extras::handle, m_harnesses::handle, m_updater::handle, m_db::handle,
    ];
    for m in modules {
        if let Some(r) = m(ch, a) {
            return r;
        }
    }
    log::warn!("[api] not implemented: {ch}");
    Ok(Value::Null)
}

fn main() {
    util::init_logging();
    let args: Vec<String> = std::env::args().collect();
    // the process that holds the terminals, not Relay itself
    if args.get(1).is_some_and(|a| a == "--keep") { return m_terminal::keep::run(args.get(2).map_or("", |b| b)); }
    // a restart: the Relay before this one closes first
    if let Some(pid) = args.iter().position(|a| a == "--after").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()) {
        for _ in 0..200 { if !ui::relay_runs(pid) { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
    }
    let Some(_only) = only::first() else { return };
    log::info!("Relay {} starting", env!("CARGO_PKG_VERSION"));
    ui::run();
}
