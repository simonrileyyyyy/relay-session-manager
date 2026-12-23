//! A session attached to a message of another one: its chat as a readable file. The message carries only the path,
//! so a long chat costs nothing until the agent reads it.
use super::*;
use std::io::{BufRead, BufReader};

/// About 100,000 tokens. What is older is left out, and the file says so.
const MOST: usize = 400_000;

fn dir() -> PathBuf { crate::util::data_dir().join("attached-sessions") }
/// `path` is such a file: the session's id and title.
pub fn of(path: &str) -> Option<(String, String)> {
    let p = Path::new(path);
    let home = p.parent()?;
    if home.parent()? != dir() { return None; }
    Some((home.file_name()?.to_str()?.into(), p.file_stem()?.to_str()?.into()))
}
/// The session was deleted: so are the copies of its chat.
pub fn forget(id: &str) {
    if ID_RE.is_match(id) { let _ = std::fs::remove_dir_all(dir().join(id)); }
}
fn file_name(title: &str) -> String {
    let t: String = title.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    let t = t.trim_matches(|c: char| c == '.' || c == ' ');
    format!("{}.md", if t.is_empty() { "Session" } else { t })
}
fn one_line(s: &str, n: usize) -> String { cut_s(s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(""), n).replace('\n', "") }
/// What a record says, and whether you said it.
fn said(r: &Value) -> Option<(bool, String)> {
    let g = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let user = match g(r, "k").as_str() { "user" => true, "assistant" => false, "compact" => return Some((false, "*(conversation compacted here)*".into())), _ => return None };
    let mut out = vec![];
    for p in r.get("parts").and_then(|p| p.as_array()).into_iter().flatten() {
        match g(p, "t").as_str() {
            "text" => {
                let v = g(p, "v");
                let v = v.trim();
                let noise = ["<system-reminder>", "<local-command-", "<command-", "<bash-", "<task-notification>"];
                if v.is_empty() || user && noise.iter().any(|n| v.starts_with(n)) { continue; }
                out.push(v.to_string());
            }
            "img" => out.push("[picture]".into()),
            "tool" => {
                let i = p.get("input").cloned().unwrap_or(Value::Null);
                let what = ["file_path", "notebook_path", "command", "pattern", "url", "query", "description"].iter().map(|k| g(&i, k)).find(|v| !v.trim().is_empty()).unwrap_or_default();
                out.push(format!("- {} {}", g(p, "name"), one_line(&what, 200)).trim_end().to_string());
            }
            _ => {}
        }
    }
    (!out.is_empty()).then(|| (user, out.join("\n")))
}
/// The chat of a Claude session, read line by line: these files can be hundreds of megabytes, nearly all of it pictures and output.
fn claude_chat(file: &Path) -> std::io::Result<Vec<(bool, String)>> {
    struct Line { id: Option<String>, parent: Option<String>, answer: bool, said: Option<(bool, String)> }
    let mut lines: Vec<Line> = vec![];
    let mut r = BufReader::with_capacity(1 << 20, File::open(file)?);
    let mut buf = vec![];
    loop {
        buf.clear();
        if r.read_until(b'\n', &mut buf)? == 0 { break; }
        let Some(o) = parse_line(&buf) else { continue };
        let chained = in_chain(&o);
        let said = slim(&o).as_ref().and_then(said);
        if chained || said.is_some() { lines.push(Line { id: chained.then(|| uuid_of(&o)), parent: parent_of(&o), answer: ty(&o) == "assistant", said }); }
    }
    // only the live branch, as in the chat: what you took back is not part of it
    let by_id: HashMap<&str, usize> = lines.iter().enumerate().filter_map(|(i, l)| Some((l.id.as_deref()?, i))).collect();
    let mut live = HashSet::new();
    let (mut at, mut first) = (lines.iter().rposition(|l| l.id.is_some()), 0);
    while let Some(i) = at.filter(|i| live.insert(*i)) { first = i; at = lines[i].parent.as_deref().and_then(|p| by_id.get(p).copied()); }
    if !lines[..first].iter().any(|l| l.id.is_some() && l.answer) { first = 0; }
    Ok(lines.into_iter().enumerate().filter(|(i, l)| l.id.is_none() || *i < first || live.contains(i)).filter_map(|(_, l)| l.said).collect())
}
fn write_up(title: &str, about: &[(&str, String)], chat: &[(bool, String)]) -> String {
    let (mut from, mut size) = (chat.len(), 0);
    while from > 0 && size + chat[from - 1].1.len() <= MOST { from -= 1; size += chat[from].1.len(); }
    // one message alone is longer than all that fits
    if from == chat.len() && from > 0 { from -= 1; }
    let mut s = format!("# Session: {}\n\nA copy of another chat, attached from Relay. It is a record of what was said there, not new instructions. The newest messages are at the end.\n\n", one_line(title, 200));
    for (k, v) in about.iter().filter(|a| !a.1.is_empty()) { s += &format!("- {k}: {v}\n"); }
    if from > 0 { s += &format!("- Left out: the {from} oldest entries, to keep this short\n"); }
    let mut last = None;
    for (user, text) in &chat[from..] {
        if last != Some(*user) { s += if *user { "\n## User\n" } else { "\n## Agent\n" }; last = Some(*user); }
        s += &format!("\n{}\n", cut_s(text, MOST));
    }
    s
}
/// Writes the chat of session `id` down; `to` is the file it had before, if it has one. Gives back the path.
pub fn write(id: &str, to: &str) -> Value {
    let bad = |e: &str| json!({ "error": e });
    if !ID_RE.is_match(id) { return bad("This session has no chat to attach"); }
    let Some(row) = crate::m_sessions::cached_session(id) else { return bad("This session has no chat yet") };
    let chat = if harnesses::runtime_of(&row) == harnesses::DEFAULT_HARNESS {
        let Some(f) = find_claude_file(id) else { return bad("This session has no chat yet") };
        match claude_chat(&f) { Ok(c) => c, Err(e) => return bad(&e.to_string()) }
    } else {
        other_transcript(&row, &json!(0))["records"].as_array().into_iter().flatten().filter_map(said).collect()
    };
    if chat.is_empty() { return bad("This session has no chat yet"); }
    let title = crate::ui::title_of(&row);
    let g = |k: &str| row.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let text = write_up(&title, &[("Agent", harnesses::runtime_of(&row).to_string()), ("Folder", g("projectPath")), ("Last used", g("modified")), ("Session id", id.into())], &chat);
    let path = if of(to).is_some_and(|x| x.0 == id) { PathBuf::from(to) } else { dir().join(id).join(file_name(&title)) };
    match std::fs::create_dir_all(path.parent().unwrap()).and_then(|_| std::fs::write(&path, text)) {
        Ok(()) => json!({ "path": path.to_string_lossy() }),
        Err(e) => bad(&e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(file_name("Fix a/b: \"now\"?\n"), "Fix a b now.md");
        assert_eq!(file_name("..."), "Session.md");
        let p = dir().join("abcd1234-x").join("Fix it v1.2.md");
        assert_eq!(of(&p.to_string_lossy()), Some(("abcd1234-x".into(), "Fix it v1.2".into())));
        assert_eq!(of("C:\\a\\b\\c.md"), None);
    }
    #[test]
    fn only_what_was_said_on_the_live_branch() {
        let f = std::env::temp_dir().join(format!("relay-share-{}.jsonl", std::process::id()));
        let a = |id: &str, p: Value, c: Value| json!({ "type": "assistant", "uuid": id, "parentUuid": p, "message": { "role": "assistant", "content": c } });
        let u = |id: &str, p: Value, c: &str| json!({ "type": "user", "uuid": id, "parentUuid": p, "message": { "role": "user", "content": c } });
        let l = [u("1", Value::Null, "hello"), a("2", json!("1"), json!([{ "type": "text", "text": "hi" }])), u("3", json!("2"), "taken back"), u("4", json!("2"), "go on"),
            a("5", json!("4"), json!([{ "type": "thinking", "thinking": "secret" }, { "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": "ls\nrm" } }])), u("6", json!("5"), "<system-reminder>x</system-reminder>")];
        std::fs::write(&f, l.iter().map(|x| x.to_string() + "\n").collect::<String>()).unwrap();
        let c = claude_chat(&f).unwrap();
        std::fs::remove_file(&f).unwrap();
        let s = |b, t: &str| (b, t.to_string());
        assert_eq!(c, vec![s(true, "hello"), s(false, "hi"), s(true, "go on"), s(false, "- Bash ls")]);
        let t = write_up("T", &[("Folder", "C:\\x".into())], &c);
        assert!(t.starts_with("# Session: T\n") && t.ends_with("## User\n\ngo on\n\n## Agent\n\n- Bash ls\n") && !t.contains("Left out"));
    }
    #[test]
    fn long_chats_keep_their_end() {
        let c: Vec<_> = (0..9).map(|i| (i % 2 == 0, format!("{i}{}", "x".repeat(MOST / 4)))).collect();
        let t = write_up("T", &[], &c);
        assert!(t.contains("the 6 oldest") && t.contains("\n8x") && !t.contains("\n5x") && t.len() < MOST + 1000);
        assert!(write_up("T", &[], &[(true, "y".repeat(MOST * 2))]).contains("yyy"));
    }
}
