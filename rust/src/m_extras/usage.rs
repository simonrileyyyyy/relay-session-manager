// Account usage for the status bar and stats view (src/claude-auth.js, src/codex-auth.js).
// The OAuth tokens are read only to make the request: never logged, stored or returned.
use super::harness_enabled;
use crate::util::{ok, Args, R};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, Offset, TimeZone, Timelike};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub fn handle(ch: &str, _a: &Args) -> Option<R> {
    match ch {
        "get-usage" => ok(get_usage()),
        "get-codex-usage" => ok(if harness_enabled("codex") { codex_fetch_and_transform() } else { json!({}) }),
        _ => None,
    }
}

// ------------------------------------------------------------------ shared cache

struct Cache {
    good: Option<(Value, Instant)>,
    /// bumped each time a request finishes; `last` is its answer
    generation: u64,
    last: Value,
}
static CACHE: Mutex<Cache> = Mutex::new(Cache { good: None, generation: 0, last: Value::Null });
static FETCHING: Mutex<()> = Mutex::new(());

/// One request shared by every caller, and a good answer reused for 30 s, so the sidebar meters and
/// the status bar asking at once don't double the calls and get rate-limited.
fn get_usage() -> Value {
    if !harness_enabled("claude") {
        return json!({});
    }
    shared(claude_fetch_and_transform)
}

fn shared(fetch: impl FnOnce() -> Value) -> Value {
    let started_at = {
        let c = CACHE.lock();
        if let Some((v, at)) = &c.good {
            if at.elapsed() < Duration::from_secs(30) {
                return v.clone();
            }
        }
        c.generation
    };
    let _one = FETCHING.lock();
    {
        // a request that was already running when we asked has just finished: use its answer
        let c = CACHE.lock();
        if c.generation != started_at {
            return c.last.clone();
        }
    }
    let u = fetch();
    let mut c = CACHE.lock();
    c.generation += 1;
    c.last = u.clone();
    if u.get("limits").and_then(|l| l.as_array()).map(|l| !l.is_empty()).unwrap_or(false) {
        c.good = Some((u.clone(), Instant::now()));
    }
    u
}

// ------------------------------------------------------------------ http

fn agent() -> &'static ureq::Agent {
    static A: OnceCell<ureq::Agent> = OnceCell::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build()
            .into()
    })
}

enum Fetched {
    NoToken,
    RateLimited(Value),
    Failed,
    Body(Value),
}

/// GET a usage endpoint. 429 gives Retry-After; other failures are logged by status only.
fn get_json(url: &str, headers: &[(&str, &str)], who: &str) -> Result<Fetched, String> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut res = req.call().map_err(|e| e.to_string())?;
    let status = res.status();
    if status.as_u16() == 429 {
        let ra = res.headers().get("retry-after").and_then(|h| h.to_str().ok()).unwrap_or("0").to_string();
        return Ok(Fetched::RateLimited(json!({ "_rateLimited": true, "retryAfterSeconds": parse_int(&ra) })));
    }
    if !status.is_success() {
        log::error!("[{who}] Usage API error: {} {}", status.as_u16(), status.canonical_reason().unwrap_or(""));
        return Ok(Fetched::Failed);
    }
    res.body_mut().read_json::<Value>().map(Fetched::Body).map_err(|e| e.to_string())
}

/// parseInt(s, 10): leading digits (after spaces and a sign), or null for NaN.
fn parse_int(s: &str) -> Value {
    let t = s.trim_start();
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    match digits.parse::<i64>() {
        Ok(n) => json!(if neg { -n } else { n }),
        Err(_) => Value::Null,
    }
}

fn finish(r: Result<Fetched, String>, no_data: &str, transform: fn(&Value) -> Value) -> Value {
    match r {
        Ok(Fetched::Body(b)) => transform(&b),
        Ok(Fetched::RateLimited(v)) => v,
        Ok(Fetched::NoToken) | Ok(Fetched::Failed) => json!({ "_error": true, "message": no_data }),
        Err(e) => json!({ "_error": true, "message": e }),
    }
}

// ------------------------------------------------------------------ Claude

fn claude_config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| crate::util::home().join(".claude"))
}

/// macOS keeps the credentials in the login keychain.
#[cfg(target_os = "macos")]
fn keychain_creds() -> Option<Value> {
    use sha2::Digest;
    let service = if std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
        let h = hex::encode(sha2::Sha256::digest(claude_config_dir().to_string_lossy().as_bytes()));
        format!("Claude Code-credentials-{}", &h[..8])
    } else {
        "Claude Code-credentials".to_string()
    };
    let user = std::env::var("USER").unwrap_or_default();
    let o = std::process::Command::new("security").args(["find-generic-password", "-a", &user, "-w", "-s", &service]).stderr(std::process::Stdio::null()).output().ok()?;
    if !o.status.success() {
        return None;
    }
    serde_json::from_slice(String::from_utf8_lossy(&o.stdout).trim().as_bytes()).ok()
}
#[cfg(not(target_os = "macos"))]
fn keychain_creds() -> Option<Value> {
    None
}

fn claude_token() -> Option<String> {
    let creds = keychain_creds().or_else(|| std::fs::read(claude_config_dir().join(".credentials.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()))?;
    creds.get("claudeAiOauth")?.get("accessToken")?.as_str().filter(|t| !t.is_empty()).map(String::from)
}

fn claude_fetch_and_transform() -> Value {
    let r = match claude_token() {
        None => Ok(Fetched::NoToken),
        Some(tok) => {
            let auth = format!("Bearer {tok}");
            get_json(
                "https://api.anthropic.com/api/oauth/usage",
                &[("Authorization", &auth), ("Content-Type", "application/json"), ("User-Agent", "claude-code/2.1.74"), ("anthropic-beta", "oauth-2025-04-20")],
                "claude-auth",
            )
        }
    };
    finish(r, "Could not fetch usage (no token or API error)", claude_transform)
}

fn is_set(v: Option<&Value>) -> Option<&Value> {
    v.filter(|x| !x.is_null())
}

fn floor(v: &Value) -> Value {
    match v.as_f64() {
        Some(f) => {
            let x = f.floor();
            if x.abs() < 9e15 { json!(x as i64) } else { json!(x) }
        }
        None => Value::Null,
    }
}

fn map_bucket(api: &Value, api_key: &str, key: &str, usage: &mut Map<String, Value>) {
    let Some(u) = api.get(api_key).filter(|u| crate::util::truthy(u)) else { return };
    let Some(util) = is_set(u.get("utilization")) else { return };
    usage.insert(key.into(), floor(util));
    if let Some(r) = u.get("resets_at").filter(|r| crate::util::truthy(r)) {
        usage.insert(format!("{key}Reset"), opt(format_reset_time(r)));
    }
}

fn opt(s: Option<String>) -> Value {
    s.map(Value::String).unwrap_or(Value::Null)
}

/// claude-auth.js transformUsageResponse
pub fn claude_transform(api: &Value) -> Value {
    if !crate::util::truthy(api) {
        return json!({});
    }
    let mut usage = Map::new();
    map_bucket(api, "five_hour", "session", &mut usage);
    map_bucket(api, "seven_day", "weekAll", &mut usage);
    map_bucket(api, "seven_day_sonnet", "weekSonnet", &mut usage);
    map_bucket(api, "seven_day_opus", "weekOpus", &mut usage);

    let mut out = vec![];
    for l in api.get("limits").and_then(|l| l.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        if !crate::util::truthy(l) {
            continue;
        }
        let Some(pct) = is_set(l.get("percent")) else { continue };
        let model = l.get("scope").and_then(|s| s.get("model")).and_then(|m| m.get("display_name")).filter(|m| crate::util::truthy(m)).cloned();
        let kind = l.get("kind").filter(|k| crate::util::truthy(k)).cloned();
        let label = match kind.as_ref().and_then(|k| k.as_str()) {
            Some("session") => "Current session".to_string(),
            Some("weekly_all") => "Week (all models)".to_string(),
            _ => match &model {
                Some(m) => format!("Week ({})", m.as_str().map(String::from).unwrap_or_else(|| m.to_string())),
                None => "Week".to_string(),
            },
        };
        let reset = l.get("resets_at").filter(|r| crate::util::truthy(r)).and_then(format_reset_time);
        out.push(json!({
            "kind": kind, "label": label, "model": model, "percent": floor(pct), "reset": reset,
            "severity": l.get("severity").filter(|s| crate::util::truthy(s)).cloned().unwrap_or(json!("normal")),
        }));
    }
    for l in &out {
        match l["kind"].as_str() {
            Some("session") if !usage.contains_key("session") => {
                usage.insert("session".into(), l["percent"].clone());
                if crate::util::truthy(&l["reset"]) {
                    usage.insert("sessionReset".into(), l["reset"].clone());
                }
            }
            Some("weekly_all") if !usage.contains_key("weekAll") => {
                usage.insert("weekAll".into(), l["percent"].clone());
                if crate::util::truthy(&l["reset"]) {
                    usage.insert("weekAllReset".into(), l["reset"].clone());
                }
            }
            _ => {}
        }
    }
    if !out.is_empty() {
        usage.insert("limits".into(), Value::Array(out));
    }
    Value::Object(usage)
}

// ------------------------------------------------------------------ Codex

fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(|v| super::resolve(&v.to_string_lossy())).unwrap_or_else(|| crate::util::home().join(".codex"))
}

/// (access token, account id) the codex CLI stored after login.
fn codex_token() -> Option<(String, Option<String>)> {
    let v: Value = serde_json::from_slice(&std::fs::read(codex_home().join("auth.json")).ok()?).ok()?;
    let t = v.get("tokens")?;
    let tok = t.get("access_token")?.as_str().filter(|x| !x.is_empty())?.to_string();
    let acct = t.get("account_id").and_then(|a| a.as_str()).filter(|a| !a.is_empty()).map(String::from);
    Some((tok, acct))
}

fn codex_fetch_and_transform() -> Value {
    let r = match codex_token() {
        None => Ok(Fetched::NoToken),
        Some((tok, acct)) => {
            let auth = format!("Bearer {tok}");
            let mut h: Vec<(&str, &str)> = vec![("Authorization", &auth), ("Content-Type", "application/json"), ("originator", "codex_cli_rs")];
            if let Some(a) = &acct {
                h.push(("chatgpt-account-id", a));
            }
            get_json("https://chatgpt.com/backend-api/wham/usage", &h, "codex-auth")
        }
    };
    finish(r, "Could not fetch Codex usage (not signed in, or API error)", codex_transform)
}

/// Math.round for the positive numbers used here.
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// A window length in seconds as a short label: 18000 -> "5h", 604800 -> "1wk".
pub fn window_label(seconds: &Value) -> Option<String> {
    let s = seconds.as_f64().filter(|s| *s != 0.0 && !s.is_nan())?;
    let hours = js_round(s / 3600.0);
    Some(if hours >= 24 * 28 {
        format!("{}mo", js_round(hours as f64 / (24.0 * 30.0)))
    } else if hours >= 24 * 7 {
        format!("{}wk", js_round(hours as f64 / (24.0 * 7.0)))
    } else if hours >= 24 {
        format!("{}d", js_round(hours as f64 / 24.0))
    } else {
        format!("{hours}h")
    })
}

fn window_row(win: Option<&Value>, name: Option<&Value>) -> Option<Value> {
    let win = win.filter(|w| crate::util::truthy(w))?;
    let used = is_set(win.get("used_percent"))?;
    let short = window_label(win.get("limit_window_seconds").unwrap_or(&Value::Null));
    let nm = name.map(|n| n.as_str().map(String::from).unwrap_or_else(|| n.to_string()));
    let label = match &nm {
        Some(n) => format!("{n} ({})", short.as_deref().unwrap_or("window")),
        None => format!("Codex {}", short.as_deref().unwrap_or("usage")),
    };
    let reset = win.get("reset_at").filter(|r| crate::util::truthy(r)).and_then(format_reset_time);
    Some(json!({
        "kind": "codex", "runtime": "codex",
        "short": short.unwrap_or_else(|| "Codex".into()),
        "label": label, "model": name.cloned(),
        "percent": floor(used), "reset": reset,
        "severity": if used.as_f64().map(|u| u >= 90.0).unwrap_or(false) { "high" } else { "normal" },
    }))
}

/// codex-auth.js transformUsageResponse
pub fn codex_transform(raw: &Value) -> Value {
    if !crate::util::truthy(raw) {
        return json!({});
    }
    let mut limits = vec![];
    let rl = raw.get("rate_limit");
    limits.extend(window_row(rl.and_then(|r| r.get("primary_window")), None));
    limits.extend(window_row(rl.and_then(|r| r.get("secondary_window")), None));
    for extra in raw.get("additional_rate_limits").and_then(|a| a.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        let name = extra.get("limit_name").filter(|n| crate::util::truthy(n)).or_else(|| extra.get("metered_feature").filter(|n| crate::util::truthy(n)));
        for key in ["primary_window", "secondary_window"] {
            if let Some(row) = window_row(extra.get("rate_limit").and_then(|r| r.get(key)), name) {
                if row["percent"].as_f64().map(|p| p > 0.0).unwrap_or(false) {
                    limits.push(row);
                }
            }
        }
    }
    let mut usage = Map::new();
    usage.insert("runtime".into(), json!("codex"));
    if !limits.is_empty() {
        usage.insert("limits".into(), Value::Array(limits));
    }
    if let Some(p) = raw.get("plan_type").filter(|p| crate::util::truthy(p)) {
        usage.insert("planType".into(), p.clone());
    }
    if let Some(c) = raw.get("credits").filter(|c| crate::util::truthy(c)) {
        let b = |k: &str| c.get(k).map(crate::util::truthy).unwrap_or(false);
        usage.insert("credits".into(), json!({ "balance": c.get("balance").cloned().unwrap_or(Value::Null), "unlimited": b("unlimited"), "hasCredits": b("has_credits") }));
    }
    if let Some(r) = raw.get("rate_limit_reset_credits").filter(|r| crate::util::truthy(r)) {
        usage.insert("resetCredits".into(), is_set(r.get("available_count")).cloned().unwrap_or(json!(0)));
    }
    usage.insert("limitReached".into(), json!(rl.and_then(|r| r.get("limit_reached")).map(crate::util::truthy).unwrap_or(false)));
    Value::Object(usage)
}

// ------------------------------------------------------------------ reset times

/// When a limit resets, in local time: "7am (GMT+1)", "tomorrow at 7:05pm (PST)", "Dec 18 at 9am (UTC)".
pub fn format_reset_time(v: &Value) -> Option<String> {
    let dt: DateTime<Local> = match v {
        Value::String(s) if !s.is_empty() => parse_js_date(s)?,
        Value::Number(n) => {
            let f = n.as_f64().filter(|f| *f != 0.0 && f.is_finite())?;
            let ms = if f > 1e12 { f } else { f * 1000.0 };
            Local.timestamp_millis_opt(ms as i64).single()?
        }
        _ => return None,
    };
    let tz = tz_short(dt.offset().fix().local_minus_utc());
    Some(format_reset_at(&dt, &Local::now(), &tz))
}

/// new Date(string) for the forms the APIs send: ISO with an offset, ISO without one (local), a date.
fn parse_js_date(s: &str) -> Option<DateTime<Local>> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Local));
    }
    if let Ok(d) = DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z") {
        return Some(d.with_timezone(&Local));
    }
    if let Ok(n) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f") {
        return Local.from_local_datetime(&n).earliest();
    }
    if let Ok(n) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M") {
        return Local.from_local_datetime(&n).earliest();
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(chrono::Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0)?).with_timezone(&Local));
    }
    None
}

pub fn format_reset_at<Tz: TimeZone>(reset: &DateTime<Tz>, now: &DateTime<Tz>, tz: &str) -> String {
    let (h24, min) = (reset.hour(), reset.minute());
    let ampm = if h24 >= 12 { "pm" } else { "am" };
    let h = if h24 % 12 == 0 { 12 } else { h24 % 12 };
    let time = if min == 0 { format!("{h}{ampm}") } else { format!("{h}:{min:02}{ampm}") };
    let days = (reset.date_naive() - now.date_naive()).num_days();
    match days {
        0 => format!("{time} ({tz})"),
        1 => format!("tomorrow at {time} ({tz})"),
        _ => {
            const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            format!("{} {} at {time} ({tz})", M[reset.month0() as usize], reset.day())
        }
    }
}

/// The short zone name Intl.DateTimeFormat('en', { timeZoneName: 'short' }) gives: US zones and
/// UTC have names, every other zone is "GMT+1", "GMT-3", "GMT+5:30", or "GMT" at offset zero.
fn tz_short(offset_secs: i32) -> String {
    static ZONE: Lazy<String> = Lazy::new(|| iana_time_zone::get_timezone().unwrap_or_default());
    zone_short(&ZONE, offset_secs)
}

pub fn zone_short(zone: &str, offset_secs: i32) -> String {
    const UTC: &[&str] = &["UTC", "Etc/UTC", "Etc/UCT", "UCT", "Etc/Universal", "Universal", "Etc/Zulu", "Zulu"];
    if UTC.contains(&zone) {
        return "UTC".into();
    }
    let h = offset_secs / 3600;
    // (zones, standard offset in hours, standard name, daylight name)
    const US: &[(&[&str], i32, &str, &str)] = &[
        (&["America/New_York", "America/Detroit", "America/Toronto", "America/Nassau", "America/Iqaluit", "America/Indiana/", "America/Kentucky/", "US/Eastern", "US/Michigan", "EST5EDT", "EST", "America/Panama", "America/Jamaica", "America/Cancun"], -5, "EST", "EDT"),
        (&["America/Chicago", "America/Winnipeg", "America/Menominee", "America/North_Dakota/", "America/Indiana/Knox", "America/Indiana/Tell_City", "America/Matamoros", "America/Mexico_City", "America/Monterrey", "America/Merida", "America/Bahia_Banderas", "America/Rankin_Inlet", "America/Resolute", "US/Central", "CST6CDT", "America/Regina", "America/Swift_Current", "America/Belize", "America/Costa_Rica", "America/El_Salvador", "America/Guatemala", "America/Tegucigalpa", "America/Managua"], -6, "CST", "CDT"),
        (&["America/Denver", "America/Boise", "America/Edmonton", "America/Phoenix", "America/Cambridge_Bay", "America/Inuvik", "America/Ciudad_Juarez", "America/Ojinaga", "America/Creston", "America/Dawson_Creek", "America/Fort_Nelson", "US/Mountain", "US/Arizona", "MST7MDT", "MST"], -7, "MST", "MDT"),
        (&["America/Los_Angeles", "America/Vancouver", "America/Tijuana", "US/Pacific", "PST8PDT"], -8, "PST", "PDT"),
        (&["America/Anchorage", "America/Juneau", "America/Sitka", "America/Nome", "America/Yakutat", "America/Metlakatla", "US/Alaska"], -9, "AKST", "AKDT"),
        (&["Pacific/Honolulu", "US/Hawaii", "America/Adak", "US/Aleutian", "HST"], -10, "HST", "HDT"),
    ];
    let zone_of = |list: &[&str]| list.iter().any(|z| if z.ends_with('/') { zone.starts_with(z) } else { zone == *z });
    // Indiana/Knox and Tell_City are Central although they sit under America/Indiana/
    let central_indiana = zone == "America/Indiana/Knox" || zone == "America/Indiana/Tell_City";
    for (zones, std, sn, dn) in US {
        if *sn == "EST" && central_indiana {
            continue;
        }
        if zone_of(zones) && offset_secs % 3600 == 0 {
            if h == *std {
                return (*sn).into();
            }
            if h == std + 1 {
                return (*dn).into();
            }
        }
    }
    if offset_secs == 0 {
        return "GMT".into();
    }
    let sign = if offset_secs < 0 { '-' } else { '+' };
    let a = offset_secs.abs();
    let (hh, mm) = (a / 3600, (a % 3600) / 60);
    if mm == 0 { format!("GMT{sign}{hh}") } else { format!("GMT{sign}{hh}:{mm:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn reset_wording() {
        let tz = FixedOffset::east_opt(3600).unwrap();
        let now = tz.with_ymd_and_hms(2026, 12, 16, 23, 0, 0).unwrap();
        assert_eq!(format_reset_at(&tz.with_ymd_and_hms(2026, 12, 16, 23, 30, 0).unwrap(), &now, "GMT+1"), "11:30pm (GMT+1)");
        assert_eq!(format_reset_at(&tz.with_ymd_and_hms(2026, 12, 17, 7, 0, 0).unwrap(), &now, "GMT+1"), "tomorrow at 7am (GMT+1)");
        assert_eq!(format_reset_at(&tz.with_ymd_and_hms(2026, 12, 20, 0, 5, 0).unwrap(), &now, "X"), "Dec 20 at 12:05am (X)");
        assert_eq!(format_reset_at(&tz.with_ymd_and_hms(2027, 1, 2, 12, 0, 0).unwrap(), &now, "X"), "Jan 2 at 12pm (X)");
    }

    #[test]
    fn zone_names() {
        assert_eq!(zone_short("Europe/London", 0), "GMT");
        assert_eq!(zone_short("Europe/London", 3600), "GMT+1");
        assert_eq!(zone_short("Asia/Kolkata", 19800), "GMT+5:30");
        assert_eq!(zone_short("America/Sao_Paulo", -10800), "GMT-3");
        assert_eq!(zone_short("Etc/UTC", 0), "UTC");
        assert_eq!(zone_short("America/Los_Angeles", -8 * 3600), "PST");
        assert_eq!(zone_short("America/Los_Angeles", -7 * 3600), "PDT");
        assert_eq!(zone_short("America/Indiana/Indianapolis", -4 * 3600), "EDT");
        assert_eq!(zone_short("America/Indiana/Knox", -6 * 3600), "CST");
        assert_eq!(zone_short("America/Phoenix", -7 * 3600), "MST");
    }

    #[test]
    fn reset_inputs() {
        assert_eq!(format_reset_time(&json!(null)), None);
        assert_eq!(format_reset_time(&json!(0)), None);
        assert_eq!(format_reset_time(&json!("not a date")), None);
        assert!(format_reset_time(&json!("2030-01-02T03:04:05.123456+00:00")).unwrap().contains(" at "));
        // seconds and milliseconds give the same answer
        assert_eq!(format_reset_time(&json!(1_900_000_000)), format_reset_time(&json!(1_900_000_000_000i64)));
    }

    #[test]
    fn claude_usage_shape() {
        let api = json!({
            "five_hour": { "utilization": 42.9, "resets_at": null },
            "seven_day": null,
            "seven_day_opus": { "utilization": null },
            "limits": [
                { "kind": "session", "percent": 42.9, "resets_at": null, "severity": "normal" },
                { "kind": "weekly_all", "percent": 77.2, "resets_at": null },
                { "kind": "weekly_model", "percent": 10, "scope": { "model": { "display_name": "Opus" } }, "severity": "warning" },
                { "kind": "weekly_x", "percent": null },
                null
            ]
        });
        let u = claude_transform(&api);
        assert_eq!(u["session"], 42);
        assert!(u.get("sessionReset").is_none());
        assert_eq!(u["weekAll"], 77);
        assert!(u.get("weekOpus").is_none());
        assert_eq!(u["limits"], json!([
            { "kind": "session", "label": "Current session", "model": null, "percent": 42, "reset": null, "severity": "normal" },
            { "kind": "weekly_all", "label": "Week (all models)", "model": null, "percent": 77, "reset": null, "severity": "normal" },
            { "kind": "weekly_model", "label": "Week (Opus)", "model": "Opus", "percent": 10, "reset": null, "severity": "warning" },
        ]));
        assert_eq!(claude_transform(&Value::Null), json!({}));
        assert_eq!(claude_transform(&json!({})), json!({}));
    }

    #[test]
    fn codex_usage_shape() {
        let raw = json!({
            "plan_type": "pro",
            "rate_limit": { "limit_reached": false,
                "primary_window": { "used_percent": 91.5, "limit_window_seconds": 18000, "reset_at": null },
                "secondary_window": { "used_percent": 3, "limit_window_seconds": 604800 } },
            "additional_rate_limits": [
                { "limit_name": "GPT-X", "rate_limit": { "primary_window": { "used_percent": 0, "limit_window_seconds": 18000 }, "secondary_window": { "used_percent": 12, "limit_window_seconds": 2592000 } } }
            ],
            "credits": { "balance": "0", "unlimited": false, "has_credits": 1 },
            "rate_limit_reset_credits": { "available_count": null }
        });
        let u = codex_transform(&raw);
        assert_eq!(u["runtime"], "codex");
        assert_eq!(u["planType"], "pro");
        assert_eq!(u["limitReached"], false);
        assert_eq!(u["resetCredits"], 0);
        assert_eq!(u["credits"], json!({ "balance": "0", "unlimited": false, "hasCredits": true }));
        let l = u["limits"].as_array().unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], json!({ "kind": "codex", "runtime": "codex", "short": "5h", "label": "Codex 5h", "model": null, "percent": 91, "reset": null, "severity": "high" }));
        assert_eq!(l[1]["short"], "1wk");
        assert_eq!(l[2]["label"], "GPT-X (1mo)");
        assert_eq!(l[2]["model"], "GPT-X");
        assert_eq!(codex_transform(&json!({})), json!({ "runtime": "codex", "limitReached": false }));
        assert_eq!(window_label(&json!(86400)), Some("1d".into()));
        assert_eq!(window_label(&json!(0)), None);
        assert_eq!(window_row(Some(&json!({ "used_percent": 5 })), None).unwrap()["label"], "Codex usage");
    }

    #[test]
    fn shared_request() {
        // the cache and single request, without any network: a fake fetch
        let a = shared(|| json!({ "limits": [1] }));
        let b = shared(|| panic!("cached answer should be reused"));
        assert_eq!(a, b);
        assert_eq!(parse_int(" 12abc"), json!(12));
        assert_eq!(parse_int("x"), Value::Null);
    }
}
