// Shared helpers every module uses: arguments, results, events, paths, logging.
use once_cell::sync::OnceCell;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub type R = Result<Value, String>;

/// What the backend tells the interface: a channel name and its arguments.
pub type Event = (String, Vec<Value>);
static EVENTS: OnceCell<async_channel::Sender<Event>> = OnceCell::new();

/// Called once by the interface; returns the stream of events it has to handle.
pub fn connect() -> async_channel::Receiver<Event> {
    let (tx, rx) = async_channel::unbounded();
    let _ = EVENTS.set(tx);
    rx
}
/// Is there an interface to show things in? (false in unit tests)
pub fn app() -> Option<()> {
    EVENTS.get().map(|_| ())
}
static QUITTING: AtomicBool = AtomicBool::new(false);
/// Close the app the normal way (the updater, before it runs the installer).
pub fn quit() {
    if !QUITTING.swap(true, Ordering::SeqCst) {
        emit("app-quit", Value::Array(vec![]));
    }
}

/// Send an event to the interface: a channel and its arguments.
pub fn emit<S: Serialize + Clone>(channel: &str, args: S) {
    let Some(tx) = EVENTS.get() else { return };
    match serde_json::to_value(args) {
        Ok(Value::Array(v)) => { let _ = tx.try_send((channel.to_string(), v)); }
        Ok(v) => { let _ = tx.try_send((channel.to_string(), vec![v])); }
        Err(e) => log::warn!("[emit] {channel}: {e}"),
    }
}

/// The arguments of an ipc call, by position, as the page sent them.
pub struct Args(pub Vec<Value>);
impl Args {
    pub fn val(&self, i: usize) -> &Value {
        self.0.get(i).unwrap_or(&Value::Null)
    }
    pub fn str(&self, i: usize) -> String {
        match self.val(i) {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            v => v.to_string(),
        }
    }
    pub fn opt_str(&self, i: usize) -> Option<String> {
        match self.val(i) {
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
    }
    pub fn i64(&self, i: usize) -> i64 {
        match self.val(i) {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
            Value::String(s) => s.parse().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn f64(&self, i: usize) -> f64 {
        match self.val(i) {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::String(s) => s.parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }
    /// JavaScript truthiness
    pub fn bool(&self, i: usize) -> bool {
        truthy(self.val(i))
    }
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0 && !f.is_nan()).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub fn ok<T: Serialize>(v: T) -> Option<R> {
    Some(serde_json::to_value(v).map_err(|e| e.to_string()))
}

pub fn home() -> PathBuf {
    // tests point the home folder at synthetic data (dirs::home_dir ignores USERPROFILE on Windows)
    #[cfg(test)]
    if let Some(h) = std::env::var_os("RELAY_TEST_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}
/// Where Claude Code keeps its sessions: ~/.claude/projects
pub fn claude_projects_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("RELAY_CLAUDE_PROJECTS_DIR") {
        return PathBuf::from(p);
    }
    claude_home().join("projects")
}
/// ~/.claude (RELAY_CLAUDE_HOME points tests at demo data instead).
pub fn claude_home() -> PathBuf {
    std::env::var_os("RELAY_CLAUDE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".claude"))
}
/// This app's own data folder. Kept apart from the Electron app's (~/.relay-session-manager)
/// so the two never write to each other's files.
pub fn data_dir() -> PathBuf {
    // RELAY_RUST_DATA_DIR: a separate profile (tests run on demo data, never the user's own)
    let d = std::env::var_os("RELAY_RUST_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".relay-native"));
    let _ = std::fs::create_dir_all(&d);
    d
}
/// The data folder of Relay 0.2, the one with the web view. A separate profile has none, unless a
/// test gives it a pretend user folder.
pub fn web_view_data_dir() -> Option<PathBuf> {
    let root = std::env::var_os("RELAY_TAKEOVER_ROOT").map(PathBuf::from).or_else(|| std::env::var_os("RELAY_RUST_DATA_DIR").is_none().then(home))?;
    Some(root.join(".relay-rust"))
}
pub fn electron_data_dir() -> PathBuf {
    std::env::var_os("RELAY_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".relay-session-manager"))
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn init_logging() {
    use simplelog::*;
    let dir = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("main.log"));
    let cfg = ConfigBuilder::new().add_filter_ignore_str("zbus").add_filter_ignore_str("tracing").set_time_offset_to_local().unwrap_or_else(|c| c).build();
    let mut loggers: Vec<Box<dyn SharedLogger>> = vec![TermLogger::new(LevelFilter::Info, cfg.clone(), TerminalMode::Mixed, ColorChoice::Auto)];
    if let Ok(f) = file {
        loggers.push(WriteLogger::new(LevelFilter::Info, cfg, f));
    }
    let _ = CombinedLogger::init(loggers);
}

/// Starts a program that goes on when Relay closes. Gives its process number.
/// `Command` hands every connection Relay has open to what it starts, which keeps them open after Relay is gone.
#[cfg(windows)]
pub fn spawn_alone(exe: &std::path::Path, args: &[&str]) -> std::io::Result<u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let line = std::iter::once(exe.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a }).collect::<Vec<_>>().join(" ");
    let (app, mut line, dir) = (wide(exe.as_os_str()), wide(line.as_ref()), wide(home().as_os_str()));
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(app.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP, std::ptr::null(), dir.as_ptr(), &si, &mut pi) == 0 { return Err(std::io::Error::last_os_error()); }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(pi.dwProcessId)
    }
}
#[cfg(not(windows))]
pub fn spawn_alone(exe: &std::path::Path, args: &[&str]) -> std::io::Result<u32> {
    use std::process::Stdio;
    let mut c = std::process::Command::new(exe).args(args).current_dir(home()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let id = c.id();
    std::thread::spawn(move || c.wait());
    Ok(id)
}

/// Run a program without flashing a console window, return (exit ok, stdout, stderr).
pub fn run(cmd: &str, args: &[&str], cwd: Option<&std::path::Path>) -> (bool, String, String) {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match c.output() {
        Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(e) => (false, String::new(), e.to_string()),
    }
}
