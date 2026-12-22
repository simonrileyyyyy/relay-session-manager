// The database: same tables as the Electron app's relay.db (schema.sql was taken from it).
// On first start it takes a snapshot of the database of the Relay before it, so projects, names,
// stars and settings carry over; after that the two never touch each other's file.
use crate::util::{self, Args, R};
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

static DB: OnceCell<Mutex<Connection>> = OnceCell::new();
static DB_PATH: OnceCell<std::path::PathBuf> = OnceCell::new();
/// Read-only connections to the same file. In WAL mode a reader is never blocked by the writer,
/// so a page call that only reads (a session row, the sidebar, a search) does not wait behind
/// the indexer's write transactions on the main connection.
static READERS: Mutex<Vec<Connection>> = Mutex::new(Vec::new());
const MAX_READERS: usize = 4;

pub fn init() {
    let path = util::data_dir().join("relay.db");
    if !path.exists() {
        if let Some(src) = earlier(util::web_view_data_dir(), util::electron_data_dir()) {
            match snapshot(&src, &path) {
                Ok(()) => log::info!("[db] copied the database of the Relay before this one: {}", src.display()),
                Err(e) => log::warn!("[db] could not copy {}: {e}", src.display()),
            }
        }
    }
    let conn = Connection::open(&path).expect("open relay.db");
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    let _ = conn.pragma_update(None, "busy_timeout", 5000);
    if let Err(e) = conn.execute_batch(include_str!("schema.sql")) {
        log::error!("[db] schema: {e}");
    }
    let _ = DB_PATH.set(path);
    let _ = DB.set(Mutex::new(conn));
}

fn open_reader() -> Option<Connection> {
    let path = DB_PATH.get()?;
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let _ = c.pragma_update(None, "busy_timeout", 5000);
    // only ever reads (a write through it would be a bug)
    let _ = c.pragma_update(None, "query_only", true);
    Some(c)
}

/// Run a read-only query on a reader connection (falls back to the main one). It sees every
/// write committed on the main connection before it started; use `with` for anything that
/// writes, or that must read inside the main connection's open transaction.
pub fn read<T>(f: impl FnOnce(&Connection) -> T) -> T {
    let pooled = READERS.lock().pop();
    let Some(c) = pooled.or_else(open_reader) else { return with(f) };
    // one snapshot for everything `f` reads, as under the main connection's lock
    let began = c.execute_batch("BEGIN").is_ok();
    let r = f(&c);
    if began && c.execute_batch("COMMIT").is_err() {
        let _ = c.execute_batch("ROLLBACK");
    }
    let mut pool = READERS.lock();
    if pool.len() < MAX_READERS {
        pool.push(c);
    }
    r
}

/// The database to start from: the web view Relay's (0.2) before the Electron one's (0.1).
fn earlier(web_view: Option<std::path::PathBuf>, electron: std::path::PathBuf) -> Option<std::path::PathBuf> {
    web_view.into_iter().chain([electron]).map(|d| d.join("relay.db")).find(|f| f.is_file())
}
/// A consistent copy even while the Electron app has the file open (sqlite's backup API).
fn snapshot(src: &std::path::Path, dst: &std::path::Path) -> rusqlite::Result<()> {
    let from = Connection::open_with_flags(src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut to = Connection::open(dst)?;
    let b = rusqlite::backup::Backup::new(&from, &mut to)?;
    b.run_to_completion(256, std::time::Duration::from_millis(5), None)
}

/// Run something with the database connection.
pub fn with<T>(f: impl FnOnce(&Connection) -> T) -> T {
    let m = DB.get().expect("db not initialised");
    let c = m.lock();
    f(&c)
}

pub fn get_setting(key: &str) -> Value {
    with(|c| {
        c.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .map(|s| serde_json::from_str(&s).unwrap_or(Value::String(s)))
            .unwrap_or(Value::Null)
    })
}

pub fn set_setting(key: &str, value: &Value) {
    let s = value.to_string();
    with(|c| {
        let _ = c.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![key, s]);
    });
}

pub fn delete_setting(key: &str) {
    with(|c| {
        let _ = c.execute("DELETE FROM settings WHERE key = ?1", params![key]);
    });
}

/// The global settings object ({} when unset).
pub fn global() -> Value {
    match get_setting("global") {
        Value::Object(m) => Value::Object(m),
        _ => Value::Object(Default::default()),
    }
}

/// Rows of a query as JSON objects keyed by column name.
pub fn rows(sql: &str, p: &[&dyn rusqlite::ToSql]) -> Vec<Value> {
    with(|c| {
        let mut st = match c.prepare_cached(sql) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("[db] {e}: {sql}");
                return vec![];
            }
        };
        let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
        let res = st.query_map(p, |r| {
            let mut m = serde_json::Map::new();
            for (i, n) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(x) => Value::from(x),
                    rusqlite::types::ValueRef::Real(x) => Value::from(x),
                    rusqlite::types::ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
                    rusqlite::types::ValueRef::Blob(_) => Value::Null,
                };
                m.insert(n.clone(), v);
            }
            Ok(Value::Object(m))
        });
        match res {
            Ok(it) => it.filter_map(|x| x.ok()).collect(),
            Err(e) => {
                log::warn!("[db] {e}: {sql}");
                vec![]
            }
        }
    })
}

pub fn exec(sql: &str, p: &[&dyn rusqlite::ToSql]) -> usize {
    with(|c| match c.execute(sql, p) {
        Ok(n) => n,
        Err(e) => {
            log::warn!("[db] {e}: {sql}");
            0
        }
    })
}

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "get-setting" => Some(Ok(get_setting(&a.str(0)))),
        _ => None,
    }
}

#[cfg(test)]
mod start_tests {
    #[test]
    fn starts_from_the_newest_old_relay() {
        let d = std::env::temp_dir().join(format!("relay-earlier-{}", std::process::id()));
        let (a, b) = (d.join("web"), d.join("electron"));
        std::fs::create_dir_all(&a).unwrap(); std::fs::create_dir_all(&b).unwrap();
        assert_eq!(super::earlier(Some(a.clone()), b.clone()), None);
        std::fs::write(b.join("relay.db"), "").unwrap();
        assert_eq!(super::earlier(Some(a.clone()), b.clone()), Some(b.join("relay.db")));
        std::fs::write(a.join("relay.db"), "").unwrap();
        assert_eq!(super::earlier(Some(a.clone()), b.clone()), Some(a.join("relay.db")));
        assert_eq!(super::earlier(None, b.clone()), Some(b.join("relay.db")));
        for f in [&a, &b] { std::fs::remove_file(f.join("relay.db")).unwrap(); std::fs::remove_dir(f).unwrap(); }
        std::fs::remove_dir(&d).unwrap();
    }
}
