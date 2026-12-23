// This Relay replaces the one with the web view. On the first start with that one closed, what
// was named, pinned, archived or grouped there meanwhile comes along, and the old app is
// uninstalled; its data goes to the Recycle Bin.
use rusqlite::Connection;
use std::path::Path;

/// Adds what is missing here; what this Relay already knows stays as it is.
fn merge(db: &Connection, old: &Path) -> rusqlite::Result<usize> {
    db.execute("ATTACH DATABASE ?1 AS old", [old.to_string_lossy()])?;
    let r = (|| {
        let tx = db.unchecked_transaction()?;
        let mut n = 0;
        for t in ["projects", "project_folders", "tracks", "schedules", "session_meta"] {
            let cols = |schema: &str| -> rusqlite::Result<Vec<String>> { tx.prepare(&format!("PRAGMA {schema}.table_info({t})"))?.query_map([], |r| r.get(1))?.collect() };
            let had = cols("old")?;
            let both = cols("main")?.into_iter().filter(|c| had.contains(c)).map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
            if both.is_empty() { continue; }
            n += tx.execute(&format!("INSERT OR IGNORE INTO main.{t} ({both}) SELECT {both} FROM old.{t}"), [])?;
        }
        n += tx.execute("UPDATE main.session_meta SET name = (SELECT o.name FROM old.session_meta o WHERE o.sessionId = main.session_meta.sessionId) WHERE name IS NULL AND sessionId IN (SELECT sessionId FROM old.session_meta WHERE name IS NOT NULL)", [])?;
        tx.commit()?;
        Ok(n)
    })();
    let _ = db.execute("DETACH DATABASE old", []);
    r
}
/// Windows does not let anyone write to a program that is running.
#[cfg(windows)]
fn running(exe: &Path) -> bool { std::fs::OpenOptions::new().write(true).open(exe).is_err() }

/// Waits until `gone` holds, at most half a minute.
#[cfg(windows)]
fn until(gone: impl Fn() -> bool) -> bool {
    for _ in 0..60 { if gone() { return true; } std::thread::sleep(std::time::Duration::from_millis(500)); }
    false
}
#[cfg(windows)]
pub fn start() {
    // RELAY_TAKEOVER_ROOT: a pretend user folder (tests)
    let test = std::env::var_os("RELAY_TAKEOVER_ROOT").map(std::path::PathBuf::from);
    if test.is_none() && (std::env::var_os("RELAY_RUST_DATA_DIR").is_some() || cfg!(debug_assertions)) { return; }
    let (home, Some(local)) = (test.clone().unwrap_or_else(crate::util::home), test.clone().or_else(dirs::data_local_dir)) else { return };
    let dir = local.join("Relay Session Manager");
    let (exe, gone) = (dir.join("Relay Session Manager.exe"), dir.join("uninstall.exe"));
    if !exe.is_file() || !gone.is_file() { return; }
    if running(&exe) { return log::info!("[takeover] the old Relay is still open; next time"); }
    let old = home.join(".relay-rust");
    if old.join("relay.db").is_file() {
        match crate::m_db::with(|db| merge(db, &old.join("relay.db"))) {
            Ok(n) => log::info!("[takeover] {n} entries came along"),
            Err(e) => return log::warn!("[takeover] could not read the old data, so the old Relay stays: {e}"),
        }
    }
    // its uninstaller closes a running copy by force: look once more
    if running(&exe) { return; }
    std::thread::spawn(move || {
        // it goes on by itself after a moment, so the end is when the program is gone
        if let Err(e) = std::process::Command::new(&gone).arg("/S").status() { return log::warn!("[takeover] could not uninstall the old Relay: {e}"); }
        if !until(|| !exe.exists()) { return log::warn!("[takeover] the old Relay is still there"); }
        for d in [old, home.join(".relay-session-manager"), local.join("io.github.relay-session-manager")] {
            if d.is_dir() && !until(|| trash::delete(&d).is_ok()) { log::warn!("[takeover] still in use: {}", d.display()); }
        }
        if test.is_none() {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("reg").args(["delete", "HKCU\\Software\\Relay Session Manager", "/f"]).creation_flags(0x0800_0000).status();
        }
        log::info!("[takeover] the old Relay is uninstalled, its data is in the Recycle Bin");
    });
}
/// On a Mac and on Linux the update has already put this Relay in the old one's place. What was named
/// and pinned there comes along once; its folder stays.
#[cfg(not(windows))]
pub fn start() {
    let Some(old) = crate::util::web_view_data_dir().map(|d| d.join("relay.db")).filter(|f| f.is_file()) else { return };
    if crate::m_db::get_setting("tookOver") == true { return; }
    match crate::m_db::with(|db| merge(db, &old)) {
        Ok(n) => { log::info!("[takeover] {n} entries came along"); crate::m_db::set_setting("tookOver", &true.into()); }
        Err(e) => log::warn!("[takeover] could not read the old data: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brings_what_is_missing() {
        let dir = std::env::temp_dir().join(format!("relay-takeover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("old.db"), dir.join("new.db"));
        let open = |p: &Path| { let _ = std::fs::remove_file(p); let c = Connection::open(p).unwrap(); c.execute_batch(include_str!("schema.sql")).unwrap(); c };
        let old = open(&a);
        old.execute_batch("INSERT INTO session_meta (sessionId,name,starred,archived) VALUES ('1','Old name',1,0),('2','Two',0,1),('3','Three',1,0)").unwrap();
        drop(old);
        let new = open(&b);
        new.execute_batch("INSERT INTO session_meta (sessionId,name,starred,archived) VALUES ('1','My name',0,0),('2',NULL,0,0)").unwrap();
        assert_eq!(merge(&new, &a).unwrap(), 2);
        assert_eq!(merge(&new, &a).unwrap(), 0, "a second time adds nothing");
        let rows: Vec<(String, String, i64)> = new.prepare("SELECT sessionId,name,starred FROM session_meta ORDER BY sessionId").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(rows, [("1".into(), "My name".into(), 0), ("2".into(), "Two".into(), 0), ("3".into(), "Three".into(), 1)]);
        drop(new);
        std::fs::remove_file(&a).unwrap();
        std::fs::remove_file(&b).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn sees_a_running_program() {
        assert!(running(&std::env::current_exe().unwrap()));
        let f = std::env::temp_dir().join(format!("relay-idle-{}.exe", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        assert!(!running(&f));
        std::fs::remove_file(&f).unwrap();
    }
}
