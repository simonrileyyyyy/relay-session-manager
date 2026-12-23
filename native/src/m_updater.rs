// Updates (main.js electron-updater: updater-check, updater-install, 'updater-event').
// Reads latest.yml from the newest GitHub release, compares versions, downloads the Windows
// installer it names (sha512-checked) and runs it. Events the page gets, as with electron-updater:
// checking, update-available(info), update-not-available(info), download-progress(progress),
// update-downloaded(info + downloadedFile), error({ message }).
//
// Per system: Windows runs the NSIS installer (latest.yml), Linux replaces the running AppImage
// (latest-linux.yml), macOS swaps the .app bundle for the one in the zip (latest-mac.yml).
// RELAY_UPDATE_FEED points the updater at another folder URL (tests use a local server).
use crate::util::{self, Args, R};
use base64::Engine;
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha512};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Off only for a build that must never replace itself.
pub const RUST_BUILD_UPDATES_ENABLED: bool = true;
const DEFAULT_FEED: &str = "https://github.com/simonrileyyyyy/relay-session-manager/releases/latest/download/";
fn feed() -> String {
    match std::env::var("RELAY_UPDATE_FEED") {
        Ok(f) if !f.is_empty() => if f.ends_with('/') { f } else { f + "/" },
        _ => DEFAULT_FEED.to_string(),
    }
}
/// The feed file electron-builder writes for this system.
fn feed_file() -> &'static str {
    if cfg!(target_os = "macos") { "latest-mac.yml" } else if cfg!(target_os = "linux") { "latest-linux.yml" } else { "latest.yml" }
}
/// The update file this system installs.
fn wanted_ext() -> &'static str {
    if cfg!(target_os = "macos") { ".zip" } else if cfg!(target_os = "linux") { ".appimage" } else { ".exe" }
}
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Installer arguments: --updated makes it silent (see nsis/installer.nsi), --force-run reopens
/// Relay afterwards ("Restart and update"); on quit it just installs.
const INSTALL_ARGS: &[&str] = &["--updated", "/S", "--force-run"];
const QUIT_INSTALL_ARGS: &[&str] = &["--updated", "/S"];

/// Settings > Install updates: Automatic installs a downloaded update when Relay closes.
static INSTALL_ON_QUIT: AtomicBool = AtomicBool::new(true);
static INSTALL_STARTED: AtomicBool = AtomicBool::new(false);
static CHECKING: Mutex<()> = Mutex::new(());

#[derive(Clone)]
struct Downloaded {
    version: String,
    file: PathBuf,
    info: Value,
}
#[derive(Default)]
struct State {
    downloading: Option<String>,
    downloaded: Option<Downloaded>,
}
static STATE: Mutex<State> = Mutex::new(State { downloading: None, downloaded: None });

/// Where this program was when it started (an update may have put another one there since).
pub fn program() -> &'static PathBuf {
    static P: OnceCell<PathBuf> = OnceCell::new();
    P.get_or_init(|| std::env::current_exe().unwrap_or_default())
}

pub fn start() {
    program();
    apply_pref();
    std::thread::spawn(watch_program);
    // first check 5 s after start, then every 4 hours, only when updates are automatic
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5));
        loop {
            if auto_update_on() {
                if let Err(e) = check() {
                    log::error!("[updater] check failed: {e}");
                }
            }
            std::thread::sleep(Duration::from_secs(4 * 60 * 60));
        }
    });
}

/// After Settings change: Automatic installs on quit, Manual only from Restart and update.
pub fn apply_pref() {
    INSTALL_ON_QUIT.store(auto_update_on(), Ordering::Relaxed);
}

fn auto_update_on() -> bool {
    crate::m_db::global().get("autoUpdate").and_then(|v| v.as_str()) != Some("off")
}

pub fn handle(ch: &str, _a: &Args) -> Option<R> {
    match ch {
        "updater-check" => Some(check()),
        "updater-install" => Some(install()),
        "rl-restart" => Some(restart()),
        _ => None,
    }
}

fn send(kind: &str, data: Option<Value>) {
    match &data {
        Some(d) if kind != "download-progress" => log::info!("[updater] {kind} {}", d.get("version").and_then(|v| v.as_str()).or(d.get("message").and_then(|m| m.as_str())).unwrap_or("")),
        None => log::info!("[updater] {kind}"),
        _ => {}
    }
    match data {
        Some(d) => util::emit("updater-event", json!([kind, d])),
        None => util::emit("updater-event", json!([kind])),
    }
}

fn check_result(available: bool, info: &Value) -> Value {
    json!({ "isUpdateAvailable": available, "updateInfo": info, "versionInfo": info })
}

fn check() -> R {
    if !RUST_BUILD_UPDATES_ENABLED {
        send("checking", None);
        let info = json!({ "version": CURRENT });
        send("update-not-available", Some(info.clone()));
        return Ok(check_result(false, &info));
    }
    // a development build has nothing to update (Electron: not packaged)
    if cfg!(debug_assertions) && std::env::var_os("RELAY_FORCE_UPDATER").is_none() {
        return Ok(json!({ "available": false, "dev": true }));
    }
    let _one = CHECKING.lock();
    send("checking", None);
    let info = match fetch_latest() {
        Ok(i) => i,
        Err(e) => {
            send("error", Some(json!({ "message": e })));
            return Err(e);
        }
    };
    let latest = info["version"].as_str().unwrap_or("").to_string();
    if !is_newer(&latest, CURRENT) {
        send("update-not-available", Some(info.clone()));
        return Ok(check_result(false, &info));
    }
    send("update-available", Some(info.clone()));
    begin_download(info.clone());
    Ok(check_result(true, &info))
}

fn agent(global: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(global)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

fn fetch_latest() -> Result<Value, String> {
    static A: OnceCell<ureq::Agent> = OnceCell::new();
    let a = A.get_or_init(|| agent(Some(Duration::from_secs(30))));
    let mut res = a.get(format!("{}{}", feed(), feed_file())).call().map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("Cannot find latest.yml in the latest release artifacts: HTTP {}", res.status().as_u16()));
    }
    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let info = parse_latest_yml(&text)?;
    if info["version"].as_str().map(|v| v.is_empty()).unwrap_or(true) {
        return Err("latest.yml has no version".into());
    }
    Ok(info)
}

// ------------------------------------------------------------------ latest.yml

fn yml_scalar(v: &str) -> Value {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return json!(v[1..v.len() - 1].replace("''", "'"));
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        return serde_json::from_str::<String>(v).map(Value::String).unwrap_or_else(|_| json!(v[1..v.len() - 1]));
    }
    if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(n) = v.parse::<u64>() {
            return json!(n);
        }
    }
    match v {
        "true" => json!(true),
        "false" => json!(false),
        "null" | "~" | "" => Value::Null,
        _ => json!(v),
    }
}

fn key_value(line: &str) -> Option<(String, String)> {
    let (k, v) = match line.find(": ") {
        Some(i) => (&line[..i], &line[i + 2..]),
        None => (line.strip_suffix(':')?, ""),
    };
    Some((k.trim().to_string(), v.trim().to_string()))
}

/// The subset of YAML electron-builder writes into latest.yml: top-level scalars, a `files` list of
/// maps, and block text (releaseNotes: |).
pub fn parse_latest_yml(text: &str) -> Result<Value, String> {
    let mut top = Map::new();
    let mut files: Vec<Value> = vec![];
    let mut cur: Option<Map<String, Value>> = None;
    let mut in_files = false;
    let mut block: Option<(String, Vec<String>, bool)> = None; // key, lines, folded
    let flush_block = |top: &mut Map<String, Value>, b: &mut Option<(String, Vec<String>, bool)>| {
        if let Some((k, lines, folded)) = b.take() {
            let indent = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
            let body: Vec<String> = lines.iter().map(|l| if l.len() >= indent { l[indent..].to_string() } else { String::new() }).collect();
            let joined = body.join(if folded { " " } else { "\n" });
            top.insert(k, json!(joined.trim_end().to_string() + "\n"));
        }
    };
    for raw in text.lines() {
        let line = raw.trim_end();
        let indent = line.len() - line.trim_start().len();
        if block.is_some() && (indent > 0 || line.is_empty()) {
            block.as_mut().unwrap().1.push(line.to_string());
            continue;
        }
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if indent == 0 {
            flush_block(&mut top, &mut block);
            if let Some(m) = cur.take() {
                files.push(Value::Object(m));
            }
            in_files = false;
            let Some((k, v)) = key_value(line) else { return Err(format!("latest.yml: cannot read line {line:?}")) };
            if k == "files" && v.is_empty() {
                in_files = true;
            } else if v.starts_with('|') || v.starts_with('>') {
                block = Some((k, vec![], v.starts_with('>')));
            } else {
                top.insert(k, yml_scalar(&v));
            }
            continue;
        }
        if in_files {
            let mut t = line.trim_start();
            if let Some(rest) = t.strip_prefix("- ") {
                if let Some(m) = cur.take() {
                    files.push(Value::Object(m));
                }
                cur = Some(Map::new());
                t = rest;
            }
            if let (Some(m), Some((k, v))) = (cur.as_mut(), key_value(t)) {
                m.insert(k, yml_scalar(&v));
            }
        }
    }
    flush_block(&mut top, &mut block);
    if let Some(m) = cur.take() {
        files.push(Value::Object(m));
    }
    if let Some(v) = top.get("version").cloned() {
        if !v.is_string() && !v.is_null() {
            top.insert("version".into(), json!(v.to_string()));
        }
    }
    let mut out = Map::new();
    out.insert("version".into(), top.remove("version").unwrap_or(Value::Null));
    out.insert("files".into(), Value::Array(files));
    out.extend(top);
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------ versions

struct Ver {
    nums: [u64; 3],
    pre: Vec<String>,
}

fn parse_ver(v: &str) -> Option<Ver> {
    let v = v.trim().trim_start_matches(['v', 'V', '=']);
    let v = v.split('+').next()?;
    let (main, pre) = match v.split_once('-') {
        Some((m, p)) => (m, p.split('.').map(String::from).collect()),
        None => (v, vec![]),
    };
    let mut it = main.split('.');
    let mut nums = [0u64; 3];
    for n in nums.iter_mut() {
        *n = it.next()?.parse().ok()?;
    }
    if it.next().is_some() {
        return None;
    }
    Some(Ver { nums, pre })
}

/// semver: is `latest` newer than `current`? (prereleases sort below their release)
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (parse_ver(latest), parse_ver(current)) else { return false };
    if a.nums != b.nums {
        return a.nums > b.nums;
    }
    match (a.pre.is_empty(), b.pre.is_empty()) {
        (true, true) => false,
        (true, false) => true,
        (false, true) => false,
        (false, false) => {
            for (x, y) in a.pre.iter().zip(b.pre.iter()) {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(p), Ok(q)) => p.cmp(&q),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord == std::cmp::Ordering::Greater;
                }
            }
            a.pre.len() > b.pre.len()
        }
    }
}

// ------------------------------------------------------------------ download

/// The update file the feed names for this system: (url, sha512, size).
pub fn installer_of(info: &Value) -> Option<(String, String, Option<u64>)> {
    installer_of_ext(info, wanted_ext())
}
fn installer_of_ext(info: &Value, ext: &str) -> Option<(String, String, Option<u64>)> {
    let files = info["files"].as_array().cloned().unwrap_or_default();
    // a Mac feed lists one zip per chip: take this Mac's (arm64 or x64), else any
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let ok = |f: &&Value| f["url"].as_str().map(|u| u.to_ascii_lowercase().ends_with(ext)).unwrap_or(false);
    let f = files.iter().filter(ok).find(|f| ext != ".zip" || f["url"].as_str().unwrap_or("").contains(arch)).or_else(|| files.iter().find(ok));
    match f {
        Some(f) => Some((f["url"].as_str()?.to_string(), f["sha512"].as_str()?.to_string(), f["size"].as_u64())),
        None => {
            let p = info["path"].as_str()?;
            p.to_ascii_lowercase().ends_with(ext).then(|| ())?;
            Some((p.to_string(), info["sha512"].as_str()?.to_string(), None))
        }
    }
}

/// A file name as a URL path part.
fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn download_dir() -> PathBuf {
    std::env::temp_dir().join("relay-rust-updater")
}

fn sha512_b64(p: &std::path::Path) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = Sha512::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(base64::engine::general_purpose::STANDARD.encode(h.finalize()))
}

fn begin_download(info: Value) {
    if !RUST_BUILD_UPDATES_ENABLED {
        return;
    }
    let version = info["version"].as_str().unwrap_or("").to_string();
    {
        let mut st = STATE.lock();
        if let Some(d) = &st.downloaded {
            if d.version == version {
                let d = d.clone();
                drop(st);
                send("update-downloaded", Some(downloaded_event(&d)));
                return;
            }
        }
        if st.downloading.as_deref() == Some(version.as_str()) {
            return;
        }
        st.downloading = Some(version.clone());
    }
    std::thread::spawn(move || {
        let r = download(&info, &version);
        let mut st = STATE.lock();
        st.downloading = None;
        match r {
            Ok(file) => {
                let d = Downloaded { version, file, info };
                st.downloaded = Some(d.clone());
                drop(st);
                send("update-downloaded", Some(downloaded_event(&d)));
            }
            Err(e) => {
                drop(st);
                send("error", Some(json!({ "message": e })));
            }
        }
    });
}

fn downloaded_event(d: &Downloaded) -> Value {
    let mut v = d.info.clone();
    v["downloadedFile"] = json!(d.file.to_string_lossy());
    v
}

fn download(info: &Value, _version: &str) -> Result<PathBuf, String> {
    if !RUST_BUILD_UPDATES_ENABLED {
        return Err("Updates are switched off in this build".into());
    }
    let (url, sha, size) = installer_of(info).ok_or("latest.yml names no Windows installer")?;
    let name: String = url.rsplit(['/', '\\']).next().unwrap_or("").chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    if name.is_empty() {
        return Err("latest.yml names no Windows installer".into());
    }
    let dir = download_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&name);
    // already downloaded and intact: use it
    if dest.exists() && sha512_b64(&dest).as_deref() == Some(sha.as_str()) {
        return Ok(dest);
    }
    // older downloads go
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let part = dir.join(format!("{name}.part"));
    let r = (|| -> Result<(), String> {
        let a = agent(None);
        let mut res = a.get(format!("{}{}", feed(), url_encode(&name))).call().map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("Cannot download {name}: HTTP {}", res.status().as_u16()));
        }
        let total = size.or_else(|| res.headers().get("content-length").and_then(|h| h.to_str().ok()).and_then(|s| s.parse().ok())).unwrap_or(0);
        let mut reader = res.body_mut().as_reader();
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut h = Sha512::new();
        let mut buf = vec![0u8; 256 * 1024];
        let (started, mut last) = (Instant::now(), Instant::now());
        let (mut got, mut since) = (0u64, 0u64);
        let progress = |got: u64, delta: u64| {
            let secs = started.elapsed().as_secs_f64().max(0.001);
            let percent = if total > 0 { got as f64 / total as f64 * 100.0 } else { 0.0 };
            send("download-progress", Some(json!({ "total": total, "delta": delta, "transferred": got, "percent": percent, "bytesPerSecond": (got as f64 / secs).round() as u64 })));
        };
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            h.update(&buf[..n]);
            got += n as u64;
            since += n as u64;
            if last.elapsed() >= Duration::from_millis(500) {
                progress(got, since);
                since = 0;
                last = Instant::now();
            }
        }
        out.flush().map_err(|e| e.to_string())?;
        drop(out);
        progress(got, since);
        if let Some(s) = size {
            if s != got {
                return Err(format!("Downloaded size {got} does not match {s}"));
            }
        }
        let got_sha = base64::engine::general_purpose::STANDARD.encode(h.finalize());
        if got_sha != sha {
            return Err(format!("sha512 checksum mismatch, expected {sha}, got {got_sha}"));
        }
        std::fs::rename(&part, &dest).map_err(|e| e.to_string())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r.map(|_| dest)
}

// ------------------------------------------------------------------ install

fn run_installer(d: &Downloaded, args: &[&str]) -> bool {
    if !RUST_BUILD_UPDATES_ENABLED || INSTALL_STARTED.swap(true, Ordering::SeqCst) {
        return false;
    }
    log::info!("[updater] installing {} ({})", d.version, d.file.display());
    match apply_update(&d.file, args) {
        Ok(()) => true,
        Err(e) => {
            INSTALL_STARTED.store(false, Ordering::SeqCst);
            log::warn!("[updater] install failed: {e}");
            send("error", Some(json!({ "message": format!("Could not install the update: {e}") })));
            false
        }
    }
}

#[cfg(windows)]
fn apply_update(file: &std::path::Path, args: &[&str]) -> Result<(), String> {
    util::spawn_alone(file, args).map(|_| ()).map_err(|e| e.to_string())
}

/// Linux: the app runs from an AppImage ($APPIMAGE); the new one replaces it, then it's started
/// again when Relay closes after "Restart and update".
#[cfg(all(unix, not(target_os = "macos")))]
fn apply_update(file: &std::path::Path, args: &[&str]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let target = std::env::var_os("APPIMAGE").map(PathBuf::from).ok_or("Relay is not running from an AppImage; download the new version from the releases page")?;
    let staged = target.with_extension("new");
    std::fs::copy(file, &staged).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    std::fs::rename(&staged, &target).map_err(|e| e.to_string())?;
    if args.contains(&"--force-run") {
        util::spawn_alone(&target, &["--after", &std::process::id().to_string()]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// macOS: unzip the new .app beside the running one and swap them (the old bundle goes to the
/// temp folder), then reopen it after "Restart and update".
#[cfg(target_os = "macos")]
fn apply_update(file: &std::path::Path, args: &[&str]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().find(|p| p.extension().map(|e| e == "app").unwrap_or(false)).ok_or("Relay is not running from an .app bundle")?.to_path_buf();
    let parent = bundle.parent().ok_or("no parent folder")?.to_path_buf();
    let unpack = download_dir().join(format!("unpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&unpack);
    std::fs::create_dir_all(&unpack).map_err(|e| e.to_string())?;
    let st = std::process::Command::new("ditto").arg("-x").arg("-k").arg(file).arg(&unpack).status().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err("could not unpack the update".into());
    }
    let new_app = std::fs::read_dir(&unpack).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.extension().map(|e| e == "app").unwrap_or(false)).ok_or("the update has no .app")?;
    let staged = parent.join(format!(".{}.new", bundle.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&staged);
    let st = std::process::Command::new("ditto").arg(&new_app).arg(&staged).status().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err("could not copy the update into place".into());
    }
    let old = download_dir().join(format!("old-{}.app", std::process::id()));
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(&bundle, &old).or_else(|_| std::process::Command::new("mv").arg(&bundle).arg(&old).status().map_err(|e| e.to_string()).and_then(|s| if s.success() { Ok(()) } else { Err("mv failed".into()) })).map_err(|e| format!("{e}"))?;
    if let Err(e) = std::fs::rename(&staged, &bundle) {
        let _ = std::fs::rename(&old, &bundle);
        return Err(e.to_string());
    }
    let _ = std::process::Command::new("xattr").arg("-dr").arg("com.apple.quarantine").arg(&bundle).status();
    if args.contains(&"--force-run") {
        std::process::Command::new("open").arg("-n").arg(&bundle).args(["--args", "--after", &std::process::id().to_string()]).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Restart and update: run the downloaded installer and close Relay.
fn install() -> R {
    if !RUST_BUILD_UPDATES_ENABLED {
        return Ok(Value::Null);
    }
    let Some(d) = STATE.lock().downloaded.clone() else {
        log::warn!("[updater] no update downloaded, nothing to install");
        return Ok(Value::Null);
    };
    // the sessions run on meanwhile
    crate::m_terminal::stay(true);
    if run_installer(&d, INSTALL_ARGS) {
        util::quit();
    } else { crate::m_terminal::stay(false); }
    Ok(Value::Null)
}

/// What to start for Relay to open again: the AppImage, the .app, or this program (which may be a newer one by now).
fn restart() -> R {
    let me = std::process::id().to_string();
    let exe = program();
    let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
    crate::m_terminal::stay(true);
    let r = match (std::env::var_os("APPIMAGE"), bundle) {
        (Some(a), _) if cfg!(target_os = "linux") => util::spawn_alone(std::path::Path::new(&a), &["--after", &me]),
        (_, Some(b)) if cfg!(target_os = "macos") => util::spawn_alone(std::path::Path::new("/usr/bin/open"), &["-n", &b.to_string_lossy(), "--args", "--after", &me]),
        _ => util::spawn_alone(exe, &["--after", &me]),
    };
    if let Err(e) = r { crate::m_terminal::stay(false); return Ok(json!({ "error": format!("Relay could not open again: {e}") })); }
    // an update that waits for Relay to close would get in the way of the one that opens now
    INSTALL_STARTED.store(true, Ordering::SeqCst);
    util::quit();
    Ok(Value::Null)
}
/// A new version was put in place by hand while this one runs: a restart is all that is left to do.
fn watch_program() {
    let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).unwrap_or_else(|| program().clone());
    let what = || std::fs::metadata(&exe).ok().map(|m| (m.len(), m.modified().ok()));
    let was = what();
    if was.is_none() { return; }
    loop {
        std::thread::sleep(Duration::from_secs(4));
        let now = what();
        if now.is_none() || now == was { continue; }
        // still being written?
        std::thread::sleep(Duration::from_secs(2));
        if what() == now { log::info!("[updater] another version is in place"); return util::emit("updater-event", json!(["in-place"])); }
    }
}

/// Relay is closing: with Automatic updates, a downloaded update installs silently.
pub fn install_on_quit() {
    if !RUST_BUILD_UPDATES_ENABLED || !INSTALL_ON_QUIT.load(Ordering::Relaxed) {
        return;
    }
    let d = STATE.lock().downloaded.clone();
    if let Some(d) = d {
        run_installer(&d, QUIT_INSTALL_ARGS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YML: &str = "version: 1.4.2\nfiles:\n  - url: Relay-Setup-1.4.2.exe\n    sha512: abc+/==\n    size: 123456\n  - url: Relay-1.4.2.blockmap\n    sha512: 'def'\npath: Relay-Setup-1.4.2.exe\nsha512: abc+/==\nreleaseName: \"Faster \\\"search\\\"\"\nreleaseNotes: |\n  - one\n  - two\nreleaseDate: '2026-12-01T10:00:00.000Z'\n";

    #[test]
    fn reads_latest_yml() {
        let v = parse_latest_yml(YML).unwrap();
        assert_eq!(v["version"], "1.4.2");
        assert_eq!(v["files"][0], json!({ "url": "Relay-Setup-1.4.2.exe", "sha512": "abc+/==", "size": 123456 }));
        assert_eq!(v["files"][1]["sha512"], "def");
        assert_eq!(v["path"], "Relay-Setup-1.4.2.exe");
        assert_eq!(v["releaseName"], "Faster \"search\"");
        assert_eq!(v["releaseNotes"], "- one\n- two\n");
        assert_eq!(v["releaseDate"], "2026-12-01T10:00:00.000Z");
        assert_eq!(installer_of_ext(&v, ".exe"), Some(("Relay-Setup-1.4.2.exe".into(), "abc+/==".into(), Some(123456))));
        let only_path = json!({ "version": "1", "files": [], "path": "R.exe", "sha512": "x" });
        assert_eq!(installer_of_ext(&only_path, ".exe"), Some(("R.exe".into(), "x".into(), None)));
        assert_eq!(installer_of_ext(&json!({ "files": [{ "url": "R.dmg", "sha512": "x" }] }), ".exe"), None);
    }

    #[test]
    fn versions() {
        assert!(is_newer("1.4.2", "1.4.1"));
        assert!(is_newer("v2.0.0", "1.99.99"));
        assert!(!is_newer("1.4.1", "1.4.1"));
        assert!(!is_newer("1.4.0", "1.4.1"));
        assert!(is_newer("1.4.1", "1.4.1-beta.2"));
        assert!(!is_newer("1.4.1-beta.2", "1.4.1"));
        assert!(is_newer("1.4.1-beta.10", "1.4.1-beta.9"));
        assert!(is_newer("1.4.1-beta", "1.4.1-alpha.5"));
        assert!(!is_newer("garbage", "1.0.0"));
        assert!(is_newer("1.0.0+build.5", "0.9.0"));
    }

    #[test]
    fn picks_this_systems_file() {
        let v = json!({ "files": [
            { "url": "Relay-Mac-x64-1.0.zip", "sha512": "a" }, { "url": "Relay-Mac-arm64-1.0.zip", "sha512": "b" },
            { "url": "Relay-Linux-1.0.AppImage", "sha512": "c" }, { "url": "Relay-Windows-Setup-1.0.exe", "sha512": "d" } ] });
        assert_eq!(installer_of_ext(&v, ".appimage").unwrap().1, "c");
        assert_eq!(installer_of_ext(&v, ".exe").unwrap().1, "d");
        let mac = installer_of_ext(&v, ".zip").unwrap().1;
        assert_eq!(mac, if cfg!(target_arch = "aarch64") { "b" } else { "a" });
    }

    #[test]
    fn hashing_and_names() {
        let d = std::env::temp_dir().join(format!("rl-upd-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("x.bin");
        std::fs::write(&f, b"hello").unwrap();
        // sha512("hello"), base64, as latest.yml writes it
        assert_eq!(sha512_b64(&f).unwrap(), "m3HSJL1i83hdltRq0+o9czGb+8KJDKra4t/3JRlnPKcjI8PZm6XBHXx6zG4UuMXaDEZjR1wuXDre9G9zvN7AQw==");
        assert_eq!(url_encode("Relay Setup 1.0.exe"), "Relay%20Setup%201.0.exe");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Reads the real latest.yml (public, read only). Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_latest_yml() {
        let v = fetch_latest().unwrap();
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        assert!(installer_of(&v).is_some());
    }
}
