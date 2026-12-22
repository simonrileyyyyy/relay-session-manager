// Skills, slash commands, subagents, hooks, the MCP server list and the custom font: files under
// ~/.claude (and a folder's .claude), read and written directly.
use super::{js_trim, jstr, read_text};
use crate::util::{self, ok, Args, R};
use base64::Engine;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub fn handle(ch: &str, a: &Args) -> Option<R> {
    match ch {
        "rl-pick-font" => Some(pick_font()),
        "rl-custom-font" => Some(match font_file(&util::data_dir()) {
            Some(f) => font_info(&util::data_dir(), &f),
            None => Ok(Value::Null),
        }),
        "rl-read-skill" => ok(read_skill(a.val(0))),
        "rl-write-skill" => ok(write_skill(a.val(0), a.val(1))),
        "rl-skills" => ok(skills(&claude_home())),
        "rl-cmds" => Some(cmds(&claude_home(), a.val(0))),
        "rl-cmd-new" => Some(cmd_new(&claude_home(), a.val(0), a.val(1))),
        "rl-skill-new" => Some(skill_new(&claude_home(), a.val(0))),
        "rl-hooks" => Some(hooks(&hook_paths())),
        "rl-hooks-save" => ok(hooks_save(&hook_paths(), a.val(0))),
        "rl-mcps" => ok(mcps(&util::home(), a.val(0))),
        _ => None,
    }
}

fn claude_home() -> PathBuf {
    util::claude_home()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ------------------------------------------------------------------ font

/// /\.(ttf|otf|woff2?)$/i
fn font_ext(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".ttf", ".otf", ".woff", ".woff2"].iter().any(|e| l.ends_with(e))
}

/// The copy of the user's font in Relay's data folder (custom-font.<ext>).
fn font_file(d: &Path) -> Option<PathBuf> {
    fs::read_dir(d).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.starts_with("custom-font.") && font_ext(n)).map(|n| d.join(n))
}

fn font_info(d: &Path, f: &Path) -> R {
    let data = fs::read(f).map_err(|e| e.to_string())?;
    let data = base64::engine::general_purpose::STANDARD.encode(data);
    let name = read_text(&d.join("custom-font.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|m| if m.is_object() || m.is_array() { Some(m.get("name").cloned().unwrap_or(Value::Null)) } else { None });
    Ok(match name {
        Some(n) => json!({ "name": n, "data": data }),
        None => json!({ "name": "Your font", "data": data }),
    })
}

static FONT_SUFFIX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[-_](regular|variable|vf|wght|roman)$").unwrap());
static FONT_EXT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\.(ttf|otf|woff2?)$").unwrap());
static DASHES: Lazy<Regex> = Lazy::new(|| Regex::new(r"[-_]+").unwrap());

/// The name shown for a font file: "Inter_Regular.ttf" -> "Inter".
fn font_name(file_name: &str) -> String {
    let n = FONT_EXT_RE.replace(file_name, "");
    let n = FONT_SUFFIX.replace(&n, "");
    DASHES.replace_all(&n, " ").into_owned()
}

fn pick_font() -> R {
    let picked = rfd::FileDialog::new().set_title("Choose a font file").add_filter("Fonts", &["ttf", "otf", "woff", "woff2"]).pick_file();
    let Some(src) = picked else { return Ok(Value::Null) };
    install_font(&util::data_dir(), &src)
}

fn install_font(d: &Path, src: &Path) -> R {
    let base = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !font_ext(&base) {
        return Ok(json!({ "error": "Pick a .ttf, .otf, .woff or .woff2 file" }));
    }
    if fs::metadata(src).map_err(|e| e.to_string())?.len() > 20 * 1024 * 1024 {
        return Ok(json!({ "error": "That font file is too large" }));
    }
    if let Some(old) = font_file(d) {
        let _ = fs::remove_file(old);
    }
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dest = d.join(format!("custom-font.{ext}"));
    fs::copy(src, &dest).map_err(|e| e.to_string())?;
    fs::write(d.join("custom-font.json"), json!({ "name": font_name(&base) }).to_string()).map_err(|e| e.to_string())?;
    font_info(d, &dest)
}

// ------------------------------------------------------------------ skills

fn is_skill_md(t: &str) -> bool {
    Path::new(t).is_absolute() && Path::new(t).file_name().map(|n| n.to_string_lossy().to_lowercase() == "skill.md").unwrap_or(false)
}

fn not_found_or(e: &std::io::Error, missing: &str) -> String {
    if e.kind() == std::io::ErrorKind::NotFound { missing.into() } else { e.to_string() }
}

fn read_skill(file: &Value) -> Value {
    let t = jstr(file);
    if !is_skill_md(&t) {
        return json!({ "error": "Not a skill file" });
    }
    let st = match fs::metadata(&t) {
        Ok(m) => m,
        Err(e) => return json!({ "error": not_found_or(&e, "Skill file not found") }),
    };
    if !st.is_file() || st.len() > 1024 * 1024 {
        return json!({ "error": "Skill file is too large to show" });
    }
    match read_text(Path::new(&t)) {
        Ok(text) => json!({ "text": text }),
        Err(e) => json!({ "error": not_found_or(&e, "Skill file not found") }),
    }
}

fn write_skill(file: &Value, text: &Value) -> Value {
    let t = jstr(file);
    if !is_skill_md(&t) {
        return json!({ "error": "Not a skill file" });
    }
    match fs::metadata(&t) {
        Ok(m) if m.is_file() => {}
        Ok(_) => return json!({ "error": "Not a skill file" }),
        Err(e) => return json!({ "error": not_found_or(&e, "Skill file not found") }),
    }
    let Value::String(text) = text else { return json!({ "error": "Skill is too large" }) };
    if text.encode_utf16().count() > 1024 * 1024 {
        return json!({ "error": "Skill is too large" });
    }
    match fs::write(&t, text) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "error": not_found_or(&e, "Skill file not found") }),
    }
}

static FRONT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^---\r?\n([\s\S]*?)\r?\n---").unwrap());
static FRONT_NAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?m)^name:\s*(.*)$").unwrap());
static FRONT_DESC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?m)^description:\s*(.*)$").unwrap());

/// A front-matter field: trimmed, one surrounding quote dropped at each end.
fn field(fm: Option<&str>, re: &Regex) -> String {
    let Some(fm) = fm else { return String::new() };
    let Some(c) = re.captures(fm) else { return String::new() };
    let v = js_trim(&c[1]);
    let v = v.strip_prefix(['"', '\'']).unwrap_or(v);
    v.strip_suffix(['"', '\'']).unwrap_or(v).to_string()
}

struct Front {
    name: String,
    description: String,
    /// the text after the front matter
    body_at: usize,
}

fn front(t: &str) -> Front {
    let m = FRONT.captures(t);
    let fm = m.as_ref().map(|c| c.get(1).unwrap().as_str());
    Front { name: field(fm, &FRONT_NAME), description: field(fm, &FRONT_DESC), body_at: m.map(|c| c.get(0).unwrap().end()).unwrap_or(0) }
}

/// Folders inside `dir` (not links to folders), in the order the disk lists them.
fn sub_dirs(dir: &Path) -> Option<Vec<String>> {
    let rd = fs::read_dir(dir).ok()?;
    Some(rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
}

fn scan_skills(out: &mut Vec<Value>, dir: &Path, source: &str, plugin: Option<&str>) {
    let Some(names) = sub_dirs(dir) else { return };
    for n in names {
        let file = dir.join(&n).join("SKILL.md");
        if !file.exists() {
            continue;
        }
        let (name, description) = match read_text(&file) {
            Ok(t) => {
                let f = front(&t);
                (f.name, f.description)
            }
            Err(_) => (String::new(), String::new()),
        };
        out.push(json!({
            "name": if name.is_empty() { n.clone() } else { name },
            "description": description,
            "file": s(&file), "dir": s(&dir.join(&n)), "source": source, "plugin": plugin,
        }));
    }
}

/// installed_plugins.json: (plugin name without @marketplace, install folder) for every install.
/// Stops at the first entry the JS would have thrown on (an installPath that is not text).
fn plugin_installs(home: &Path) -> Vec<(String, PathBuf)> {
    let mut v = vec![];
    let Ok(t) = read_text(&home.join("plugins").join("installed_plugins.json")) else { return v };
    let Ok(inst) = serde_json::from_str::<Value>(&t) else { return v };
    let Some(Value::Object(plugins)) = inst.get("plugins").filter(|p| util::truthy(p)) else { return v };
    for (id, list) in plugins {
        let entries: Vec<&Value> = match list {
            Value::Array(a) => a.iter().collect(),
            x if util::truthy(x) => vec![x],
            _ => vec![],
        };
        for e in entries {
            let p = e.get("installPath").unwrap_or(&Value::Null);
            if !util::truthy(e) || !util::truthy(p) {
                continue;
            }
            let Some(p) = p.as_str() else { return v };
            v.push((id.split('@').next().unwrap_or("").to_string(), PathBuf::from(p)));
        }
    }
    v
}

fn skills(home: &Path) -> Vec<Value> {
    let mut out = vec![];
    scan_skills(&mut out, &home.join("skills"), "yours", None);
    for (name, p) in plugin_installs(home) {
        scan_skills(&mut out, &p.join("skills"), "plugin", Some(&name));
    }
    out
}

fn walk_cmds(out: &mut Vec<Value>, dir: &Path, kind: &str, source: &str, plugin: Option<&str>, prefix: &str) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for d in rd.flatten() {
        let n = d.file_name().to_string_lossy().into_owned();
        let f = dir.join(&n);
        if d.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            if kind == "command" {
                let p = if prefix.is_empty() { n.clone() } else { format!("{prefix}:{n}") };
                walk_cmds(out, &f, kind, source, plugin, &p);
            }
            continue;
        }
        if !n.to_ascii_lowercase().ends_with(".md") {
            continue;
        }
        let Ok(t) = read_text(&f) else { continue };
        let fm = front(&t);
        let base = &n[..n.len() - 3];
        let mut name = if kind == "agent" {
            if fm.name.is_empty() { base.to_string() } else { fm.name.clone() }
        } else if prefix.is_empty() {
            base.to_string()
        } else {
            format!("{prefix}:{base}")
        };
        if let Some(p) = plugin {
            name = format!("{p}:{name}");
        }
        let description = if fm.description.is_empty() {
            let body = &t[fm.body_at..];
            let first = body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).find(|l| {
                let x = js_trim(l);
                !x.is_empty() && !x.starts_with('#')
            });
            let first = js_trim(first.unwrap_or(""));
            String::from_utf16_lossy(&first.encode_utf16().take(160).collect::<Vec<u16>>())
        } else {
            fm.description
        };
        out.push(json!({ "kind": kind, "name": name, "description": description, "file": s(&f), "source": source, "plugin": plugin }));
    }
}

fn cmds(home: &Path, project: &Value) -> R {
    let mut out = vec![];
    walk_cmds(&mut out, &home.join("commands"), "command", "yours", None, "");
    walk_cmds(&mut out, &home.join("agents"), "agent", "yours", None, "");
    if util::truthy(project) {
        let Some(p) = project.as_str() else { return Err("The \"path\" argument must be of type string".into()) };
        let dc = Path::new(p).join(".claude");
        walk_cmds(&mut out, &dc.join("commands"), "command", "folder", None, "");
        walk_cmds(&mut out, &dc.join("agents"), "agent", "folder", None, "");
    }
    for (pn, p) in plugin_installs(home) {
        walk_cmds(&mut out, &p.join("commands"), "command", "plugin", Some(&pn), "");
        walk_cmds(&mut out, &p.join("agents"), "agent", "plugin", Some(&pn), "");
    }
    Ok(Value::Array(out))
}

static WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static NEW_NAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{1,60}$").unwrap());

/// String(name || '').trim().toLowerCase().replace(/\s+/g, '-'), and whether it is allowed.
fn new_name(v: &Value) -> Option<String> {
    let n = WS.replace_all(&js_trim(&jstr(v)).to_lowercase(), "-").into_owned();
    NEW_NAME.is_match(&n).then_some(n)
}

fn cmd_new(home: &Path, kind: &Value, name: &Value) -> R {
    let Some(n) = new_name(name) else { return Ok(json!({ "error": "Use letters, numbers and dashes." })) };
    let kind = match kind.as_str() {
        Some(k @ ("command" | "agent")) => k,
        _ => return Ok(json!({ "error": "Unknown kind" })),
    };
    let dir = home.join(if kind == "agent" { "agents" } else { "commands" });
    let file = dir.join(format!("{n}.md"));
    if file.exists() {
        return Ok(json!({ "error": "One with that name already exists." }));
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let body = if kind == "agent" {
        format!("---\nname: {n}\ndescription: Say what this agent is for and when Claude should hand work to it.\n---\n\nYou are a specialist. Describe how this agent should work and what it should return.\n")
    } else {
        format!("---\ndescription: Say what this command does.\n---\n\nWrite the prompt this command sends. Use $ARGUMENTS for anything typed after /{n}.\n")
    };
    fs::write(&file, body).map_err(|e| e.to_string())?;
    Ok(json!({ "file": s(&file) }))
}

fn skill_new(home: &Path, name: &Value) -> R {
    let Some(n) = new_name(name) else { return Ok(json!({ "error": "Use letters, numbers and dashes." })) };
    let dir = home.join("skills").join(&n);
    let file = dir.join("SKILL.md");
    if file.exists() {
        return Ok(json!({ "error": "A skill with that name already exists." }));
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(&file, format!("---\nname: {n}\ndescription: Say what this skill does and when Claude should use it.\n---\n\n# {n}\n\nWrite the steps and rules Claude should follow here.\n")).map_err(|e| e.to_string())?;
    Ok(json!({ "file": s(&file), "dir": s(&dir) }))
}

// ------------------------------------------------------------------ hooks

struct HookPaths {
    settings: PathBuf,
    /// where switched-off hooks wait (this app's own data folder)
    off: PathBuf,
    /// the Electron app's list, read when this app has none of its own yet
    off_fallback: Option<PathBuf>,
}

fn hook_paths() -> HookPaths {
    HookPaths {
        settings: claude_home().join("settings.json"),
        off: util::data_dir().join("hooks-off.json"),
        off_fallback: Some(util::electron_data_dir().join("hooks-off.json")),
    }
}

fn read_off(p: &HookPaths) -> Value {
    let f = if p.off.exists() { Some(p.off.clone()) } else { p.off_fallback.clone() };
    f.and_then(|f| read_text(&f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!([]))
}

/// [].concat(x || []): an array as is, anything else truthy as a one-item list.
fn concat(v: Option<&Value>) -> Vec<&Value> {
    match v {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(x) if util::truthy(x) => vec![x],
        _ => vec![],
    }
}

fn or_empty(v: Option<&Value>) -> Value {
    match v {
        Some(x) if util::truthy(x) => x.clone(),
        _ => json!(""),
    }
}

fn hooks(p: &HookPaths) -> R {
    let st = match read_text(&p.settings) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(v) => v,
            Err(e) => return Ok(json!({ "error": format!("Your settings.json could not be read: {e}") })),
        },
        Err(e) if p.settings.exists() => return Ok(json!({ "error": format!("Your settings.json could not be read: {e}") })),
        Err(_) => json!({}),
    };
    if st.is_null() {
        return Err("Cannot read properties of null (reading 'hooks')".into());
    }
    let off = read_off(p);
    let mut list = vec![];
    if let Some(Value::Object(h)) = st.get("hooks").filter(|h| util::truthy(h)) {
        for (event, groups) in h {
            for g in concat(Some(groups)) {
                let hs = if util::truthy(g) { g.get("hooks") } else { None };
                for hk in concat(hs) {
                    list.push(json!({ "event": event, "matcher": or_empty(g.get("matcher")), "hook": hk, "on": true }));
                }
            }
        }
    }
    for x in concat(Some(&off)) {
        let (Some(ev), Some(hk)) = (x.get("event"), x.get("hook")) else { continue };
        if util::truthy(x) && util::truthy(ev) && util::truthy(hk) {
            list.push(json!({ "event": ev, "matcher": or_empty(x.get("matcher")), "hook": hk, "on": false }));
        }
    }
    Ok(json!({ "list": list, "allOff": st.get("disableAllHooks").map(util::truthy).unwrap_or(false) }))
}

fn event_ok(e: &str) -> bool {
    !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Switched-on hooks back into settings.json "hooks" (grouped by event, then matcher); the rest
/// into the off list.
pub fn split_hooks(list: &[Value]) -> (Map<String, Value>, Vec<Value>) {
    let mut hooks: Map<String, Value> = Map::new();
    let mut off = vec![];
    for x in list {
        let Some(ev) = x.get("event").and_then(|e| e.as_str()) else { continue };
        let hook = x.get("hook").unwrap_or(&Value::Null);
        if !event_ok(ev) || !(hook.is_object() || hook.is_array()) {
            continue;
        }
        let m = x.get("matcher").and_then(|m| m.as_str()).unwrap_or("").to_string();
        if !x.get("on").map(util::truthy).unwrap_or(false) {
            off.push(json!({ "event": ev, "matcher": m, "hook": hook }));
            continue;
        }
        let arr = hooks.entry(ev.to_string()).or_insert_with(|| json!([])).as_array_mut().unwrap();
        let pos = arr.iter().position(|y| {
            let ym = y.get("matcher").filter(|v| util::truthy(v));
            match ym {
                Some(Value::String(s)) => *s == m,
                Some(_) => false,
                None => m.is_empty(),
            }
        });
        let i = match pos {
            Some(i) => i,
            None => {
                arr.push(if m.is_empty() { json!({ "hooks": [] }) } else { json!({ "matcher": m, "hooks": [] }) });
                arr.len() - 1
            }
        };
        arr[i]["hooks"].as_array_mut().unwrap().push(hook.clone());
    }
    (hooks, off)
}

fn hooks_save(p: &HookPaths, list: &Value) -> Value {
    let Value::Array(list) = list else { return json!({ "error": "Bad list" }) };
    let raw = match read_text(&p.settings) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".into(),
        Err(e) => return json!({ "error": format!("Your settings.json could not be read, so nothing was changed: {e}") }),
    };
    let mut st: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => return json!({ "error": format!("Your settings.json could not be read, so nothing was changed: {e}") }),
    };
    let (hooks, off) = split_hooks(list);
    if let Value::Object(o) = &mut st {
        if hooks.is_empty() {
            o.shift_remove("hooks");
        } else {
            o.insert("hooks".into(), Value::Object(hooks));
        }
    } else if st.is_null() {
        return json!({ "error": "Could not save: settings.json holds no settings" });
    }
    let res = (|| -> std::io::Result<()> {
        if p.settings.exists() {
            let mut b = p.settings.clone().into_os_string();
            b.push(".relay-backup");
            fs::copy(&p.settings, PathBuf::from(b))?;
        }
        // write next to the real file (settings.json may be a link into a dotfiles folder; keep the link)
        let real = fs::canonicalize(&p.settings).map(crate::m_core::strip_verbatim).unwrap_or_else(|_| p.settings.clone());
        let mut tmp = real.clone().into_os_string();
        tmp.push(".relay-tmp");
        let tmp = PathBuf::from(tmp);
        let text = serde_json::to_string_pretty(&st).map_err(std::io::Error::other)? + "\n";
        fs::write(&tmp, &text)?;
        serde_json::from_str::<Value>(&read_text(&tmp)?).map_err(std::io::Error::other)?;
        fs::rename(&tmp, &real)?;
        if let Some(d) = p.off.parent() {
            fs::create_dir_all(d)?;
        }
        fs::write(&p.off, serde_json::to_string_pretty(&off).map_err(std::io::Error::other)?)?;
        Ok(())
    })();
    match res {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "error": format!("Could not save: {e}") }),
    }
}

// ------------------------------------------------------------------ MCP servers (configured)

fn mcps(home: &Path, project: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let mut add = |obj: Option<&Value>, scope: &str| {
        let Some(Value::Object(m)) = obj else { return };
        for (name, v) in m {
            if out.iter().any(|x| x["name"] == *name) {
                continue;
            }
            let t = if util::truthy(v) {
                match v.get("type").filter(|t| util::truthy(t)) {
                    Some(t) => t.clone(),
                    None => json!(if v.get("url").map(util::truthy).unwrap_or(false) { "http" } else { "stdio" }),
                }
            } else {
                Value::Null
            };
            let t = if util::truthy(&t) { t } else { json!("stdio") };
            out.push(json!({ "name": name, "scope": scope, "type": t }));
        }
    };
    let pp = if util::truthy(project) { Some(jstr(project)) } else { None };
    if let Ok(t) = read_text(&home.join(".claude.json")) {
        if let Ok(j) = serde_json::from_str::<Value>(&t) {
            if let (Some(pp), Some(Value::Object(projects))) = (&pp, j.get("projects")) {
                let want = pp.replace('\\', "/").to_lowercase();
                if let Some((_, v)) = projects.iter().find(|(k, _)| k.replace('\\', "/").to_lowercase() == want) {
                    add(v.get("mcpServers"), "local");
                }
            }
            add(j.get("mcpServers"), "user");
        }
    }
    if let Some(pp) = &pp {
        if let Ok(t) = read_text(&Path::new(pp).join(".mcp.json")) {
            if let Ok(j) = serde_json::from_str::<Value>(&t) {
                add(j.get("mcpServers"), "project");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-extras-test-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn front_matter() {
        let f = front("---\r\nname: \"my-skill\"\r\ndescription: Does 'things'\r\n---\r\n# T\nbody line\n");
        assert_eq!(f.name, "my-skill");
        assert_eq!(f.description, "Does 'things");
        let f = front("no front\n");
        assert_eq!((f.name.as_str(), f.body_at), ("", 0));
    }

    #[test]
    fn names() {
        assert_eq!(new_name(&json!("  My  Skill ")), Some("my-skill".into()));
        assert_eq!(new_name(&json!("a")), None);
        assert_eq!(new_name(&json!("bad/name")), None);
        assert_eq!(font_name("Inter_Variable.woff2"), "Inter");
        assert_eq!(font_name("Fira-Code--Regular.TTF"), "Fira Code ");
        assert!(font_ext("x.WOFF2") && !font_ext("x.woff3"));
    }

    #[test]
    fn library_on_a_fake_home() {
        let home = tmp("home");
        let c = home.join(".claude");
        // skill + plugin skill
        fs::create_dir_all(c.join("skills/alpha")).unwrap();
        fs::write(c.join("skills/alpha/SKILL.md"), "---\nname: Alpha\ndescription: first\n---\n").unwrap();
        fs::create_dir_all(c.join("skills/nofile")).unwrap();
        let pl = home.join("plug");
        fs::create_dir_all(pl.join("skills/beta")).unwrap();
        fs::write(pl.join("skills/beta/SKILL.md"), "plain").unwrap();
        fs::create_dir_all(pl.join("commands")).unwrap();
        fs::write(pl.join("commands/go.md"), "# heading\n\n  Run the thing  \n").unwrap();
        fs::create_dir_all(c.join("plugins")).unwrap();
        fs::write(c.join("plugins/installed_plugins.json"), json!({ "plugins": { "tool@market": [{ "installPath": pl.to_string_lossy() }] } }).to_string()).unwrap();
        let sk = skills(&c);
        assert_eq!(sk.len(), 2);
        assert_eq!(sk[0]["name"], "Alpha");
        assert_eq!(sk[0]["plugin"], Value::Null);
        assert_eq!(sk[1], json!({ "name": "beta", "description": "", "file": s(&pl.join("skills").join("beta").join("SKILL.md")), "dir": s(&pl.join("skills").join("beta")), "source": "plugin", "plugin": "tool" }));
        // commands: nested prefix, agent name from front matter, plugin prefix
        fs::create_dir_all(c.join("commands/git")).unwrap();
        fs::write(c.join("commands/git/push.MD"), "---\ndescription: Push it\n---\n").unwrap();
        fs::create_dir_all(c.join("agents/sub")).unwrap();
        fs::write(c.join("agents/sub/ignored.md"), "x").unwrap();
        fs::write(c.join("agents/rev.md"), "---\nname: reviewer\n---\nReviews code.\n").unwrap();
        let cm = cmds(&c, &Value::Null).unwrap();
        let names: Vec<&str> = cm.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["git:push", "reviewer", "tool:go"]);
        assert_eq!(cm[1]["description"], "Reviews code.");
        assert_eq!(cm[2]["description"], "Run the thing");
        // new ones
        let r = cmd_new(&c, &json!("agent"), &json!("Helper Bot")).unwrap();
        assert!(fs::read_to_string(r["file"].as_str().unwrap()).unwrap().starts_with("---\nname: helper-bot\n"));
        assert_eq!(cmd_new(&c, &json!("agent"), &json!("helper bot")).unwrap(), json!({ "error": "One with that name already exists." }));
        assert_eq!(cmd_new(&c, &json!("x"), &json!("okname")).unwrap(), json!({ "error": "Unknown kind" }));
        let r = skill_new(&c, &json!("new-one")).unwrap();
        let f = r["file"].as_str().unwrap().to_string();
        assert_eq!(skill_new(&c, &json!("new-one")).unwrap()["error"], "A skill with that name already exists.");
        // read / write skill
        assert_eq!(read_skill(&json!(f))["text"].as_str().unwrap().lines().nth(1), Some("name: new-one"));
        assert_eq!(write_skill(&json!(f), &json!("changed")), json!({ "ok": true }));
        assert_eq!(read_skill(&json!(f)), json!({ "text": "changed" }));
        assert_eq!(read_skill(&json!("relative/SKILL.md")), json!({ "error": "Not a skill file" }));
        assert_eq!(read_skill(&json!(s(&c.join("README.md")))), json!({ "error": "Not a skill file" }));
        assert_eq!(read_skill(&json!(s(&c.join("gone").join("SKILL.md")))), json!({ "error": "Skill file not found" }));
        assert_eq!(write_skill(&json!(s(&c.join("gone").join("SKILL.md"))), &json!("x")), json!({ "error": "Skill file not found" }));
        assert_eq!(write_skill(&json!(f), &json!(5)), json!({ "error": "Skill is too large" }));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn hooks_round_trip_keeps_settings_order() {
        let d = tmp("hooks");
        let p = HookPaths { settings: d.join("settings.json"), off: d.join("relay").join("hooks-off.json"), off_fallback: None };
        // no settings file yet
        assert_eq!(hooks(&p).unwrap(), json!({ "list": [], "allOff": false }));
        fs::write(&p.settings, r#"{"zeta":1,"hooks":{"Stop":[{"hooks":[{"type":"command","command":"a"}]}],"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"b"}]}]},"alpha":true,"disableAllHooks":1}"#).unwrap();
        let h = hooks(&p).unwrap();
        assert_eq!(h["allOff"], true);
        let mut list = h["list"].as_array().unwrap().clone();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["event"], "Stop");
        assert_eq!(list[0]["matcher"], "");
        assert_eq!(list[1]["matcher"], "Bash");
        // switch Stop off, add a second Bash hook, add a junk row
        list[0]["on"] = json!(false);
        list.push(json!({ "event": "PreToolUse", "matcher": "Bash", "hook": { "type": "command", "command": "c" }, "on": true }));
        list.push(json!({ "event": "Bad Event", "hook": {}, "on": true }));
        assert_eq!(hooks_save(&p, &json!(list)), json!({ "ok": true }));
        let text = fs::read_to_string(&p.settings).unwrap();
        assert!(text.ends_with("}\n"));
        let keys: Vec<String> = serde_json::from_str::<Value>(&text).unwrap().as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, vec!["zeta", "hooks", "alpha", "disableAllHooks"]);
        let st: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(st["hooks"], json!({ "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "b" }, { "type": "command", "command": "c" }] }] }));
        assert!(d.join("settings.json.relay-backup").exists());
        let h = hooks(&p).unwrap();
        assert_eq!(h["list"].as_array().unwrap().len(), 3);
        assert_eq!(h["list"][2], json!({ "event": "Stop", "matcher": "", "hook": { "type": "command", "command": "a" }, "on": false }));
        // everything off: "hooks" goes away
        let all_off: Vec<Value> = h["list"].as_array().unwrap().iter().map(|x| { let mut x = x.clone(); x["on"] = json!(false); x }).collect();
        assert_eq!(hooks_save(&p, &json!(all_off)), json!({ "ok": true }));
        let st: Value = serde_json::from_str(&fs::read_to_string(&p.settings).unwrap()).unwrap();
        assert!(st.get("hooks").is_none());
        assert_eq!(st.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), vec!["zeta", "alpha", "disableAllHooks"]);
        assert_eq!(hooks_save(&p, &json!({})), json!({ "error": "Bad list" }));
        // unreadable settings: nothing changes
        fs::write(&p.settings, "{ broken").unwrap();
        assert!(hooks_save(&p, &json!([])) ["error"].as_str().unwrap().starts_with("Your settings.json could not be read, so nothing was changed: "));
        assert!(hooks(&p).unwrap()["error"].as_str().unwrap().starts_with("Your settings.json could not be read: "));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn configured_mcps() {
        let home = tmp("mcps");
        let proj = home.join("Proj");
        fs::create_dir_all(&proj).unwrap();
        let key = proj.to_string_lossy().replace('\\', "/").to_uppercase();
        fs::write(home.join(".claude.json"), json!({ "mcpServers": { "a": { "url": "https://x" }, "b": { "command": "x" }, "loc": {} }, "projects": { key: { "mcpServers": { "loc": { "type": "sse" } } } } }).to_string()).unwrap();
        fs::write(proj.join(".mcp.json"), json!({ "mcpServers": { "p": { "type": "http" }, "a": {} } }).to_string()).unwrap();
        let l = mcps(&home, &json!(proj.to_string_lossy()));
        assert_eq!(l, vec![
            json!({ "name": "loc", "scope": "local", "type": "sse" }),
            json!({ "name": "a", "scope": "user", "type": "http" }),
            json!({ "name": "b", "scope": "user", "type": "stdio" }),
            json!({ "name": "p", "scope": "project", "type": "http" }),
        ]);
        assert_eq!(mcps(&home, &Value::Null).len(), 3);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn font_install() {
        let d = tmp("font");
        let src = d.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("My_Font-Regular.otf"), b"OTTO").unwrap();
        fs::write(d.join("custom-font.ttf"), b"old").unwrap();
        let r = install_font(&d, &src.join("My_Font-Regular.otf")).unwrap();
        assert_eq!(r, json!({ "name": "My Font", "data": "T1RUTw==" }));
        assert!(!d.join("custom-font.ttf").exists());
        assert_eq!(font_file(&d), Some(d.join("custom-font.otf")));
        fs::write(src.join("x.txt"), b"").unwrap();
        assert_eq!(install_font(&d, &src.join("x.txt")).unwrap(), json!({ "error": "Pick a .ttf, .otf, .woff or .woff2 file" }));
        let _ = fs::remove_dir_all(&d);
    }
}
