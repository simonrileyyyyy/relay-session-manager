// The menu behind "/" and "+": Claude's own commands, your commands, skills, agents, MCP servers and
// plugins. Also the choices behind the model, effort and mode buttons.
use serde_json::Value;

/// Claude Code's own commands; each one's panel shows as a card (panel.rs).
const OWN: &[(&str, &str)] = &[
    ("add-dir", "Let Claude work in another folder"),
    ("artifacts", "Browse your published artifacts"),
    ("autocompact", "Set when the chat is compacted automatically"),
    ("background", "Move this chat to the background"),
    ("branch", "Copy this chat into a new branch"),
    ("btw", "Ask a side question without interrupting"),
    ("bug", "Report a bug"),
    ("cd", "Move this chat to another folder"),
    ("changelog", "What's new in Claude Code"),
    ("chrome", "Claude in Chrome settings"),
    ("clear", "Start over with an empty chat"),
    ("color", "Color this chat's prompt bar"),
    ("compact", "Summarize the chat to free up space"),
    ("config", "Claude Code settings"),
    ("context", "What is filling the context"),
    ("copy", "Copy the last reply"),
    ("diff", "Uncommitted changes"),
    ("doctor", "Check your setup and fix problems"),
    ("effort", "How long Claude thinks"),
    ("export", "Save or copy this chat"),
    ("fast", "Turn fast mode on or off"),
    ("feedback", "Send feedback to Anthropic"),
    ("fork", "Continue a copy in the background"),
    ("goal", "A goal Claude checks before stopping"),
    ("help", "Help and shortcuts"),
    ("hooks", "View hooks"),
    ("ide", "Connect an editor"),
    ("init", "Create a CLAUDE.md for this folder"),
    ("keybindings", "Edit keyboard shortcuts"),
    ("login", "Sign in"),
    ("logout", "Sign out"),
    ("loop", "Repeat a prompt on a timer"),
    ("mcp", "MCP servers: connect, sign in, turn off"),
    ("memory", "What Claude remembers"),
    ("mobile", "QR code for the phone app"),
    ("model", "Switch model"),
    ("output-style", "How Claude writes"),
    ("passes", "Share a free week with friends"),
    ("permissions", "What Claude may do without asking"),
    ("plan", "Plan first, change nothing"),
    ("plugin", "Browse and manage plugins"),
    ("privacy-settings", "Privacy settings"),
    ("recap", "One-line summary of this chat"),
    ("remote-control", "Use this chat from your phone"),
    ("remote-env", "Default cloud environment"),
    ("rename", "Rename this chat"),
    ("resume", "Open an earlier chat"),
    ("rewind", "Go back to an earlier point"),
    ("security-review", "Security check of your changes"),
    ("skills", "Turn skills on or off"),
    ("status", "Version, account, model and servers"),
    ("tasks", "Background tasks"),
    ("teleport", "Continue a cloud session here"),
    ("theme", "Terminal colors"),
    ("usage", "Cost and plan limits"),
    ("usage-credits", "Usage credits"),
    ("voice", "Voice mode"),
    ("workflows", "Running workflows"),
];
/// One of Claude Code's own commands, not a skill.
pub fn is_own(n: &str) -> bool { OWN.iter().any(|o| o.0 == n) || ["rc", "exit", "quit", "cost", "plugins", "agents", "vim"].contains(&n) }
/// What is typed, its name, and what it is good for.
pub type Choices = &'static [(&'static str, &'static str, &'static str)];
pub const MODELS: Choices = &[
    ("fable", "Fable 5.2", "Most capable. Best for hard, long work."), ("opus", "Opus 5.6", "Strong all-rounder for everyday work."),
    ("sonnet", "Sonnet 5.6", "Fast and capable. Good for quick jobs."), ("haiku", "Haiku 5.5", "Fastest and lightest. Simple tasks."),
];
pub const EFFORTS: Choices = &[
    ("low", "Low", "Quick answers, least thinking."), ("medium", "Medium", "Balanced thinking for most work."), ("high", "High", "Thinks longer before answering."),
    ("xhigh", "X-High", "Deep thinking for tricky problems."), ("max", "Max", "Thinks as long as it needs."),
];
pub const MODES: Choices = &[
    ("Manual", "Manual", "Asks before every change."), ("Accept edits", "Accept edits", "Edits files freely, asks for commands."), ("Plan", "Plan", "Plans first, changes nothing."),
    ("Auto", "Auto", "Decides for itself what is safe."), ("Bypass", "Bypass", "Never asks. Only if the session allows it."),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Pick { Command(String), Text(String), File(String), Plugin(String) }
#[derive(Clone, Debug)]
pub struct Entry { pub cat: &'static str, pub group: &'static str, pub label: String, pub sub: String, pub pick: Pick }

pub const ITS_COMMANDS: &str = "Show its commands";
/// The buttons "+" opens: id, icon, name, what its search box says.
pub const CATS: &[(&str, &str, &str, &str)] = &[
    ("files", "file", "Files", ""), ("skills", "kit", "Skills", "Search skills"), ("commands", "cmd", "Commands", "Search commands"), ("agents", "agent", "Agents", "Search agents"),
    ("plugins", "plug", "Plugins", "Search plugins"), ("mcps", "tool", "MCPs", "Search MCP servers"), ("artifacts", "link", "Artifacts", "Search files and artifacts"),
];
/// Something a chat used or made. `kind`: skill, tool (MCP server), file, link (published artifact).
#[derive(Clone, Debug, PartialEq)]
pub struct Used { pub kind: &'static str, pub key: String, pub title: String, pub count: u32 }
pub fn bump(l: &mut Vec<Used>, kind: &'static str, key: &str, title: &str) {
    let mut u = match l.iter().position(|u| u.kind == kind && u.key == key) { Some(i) => l.remove(i), None => Used { kind, key: key.into(), title: title.into(), count: 0 } };
    u.count += 1;
    if !title.is_empty() { u.title = title.into(); }
    l.push(u); // newest last
}
/// What this chat used or made, newest first, in the menu it belongs to.
fn used_here(used: &[Used]) -> Vec<Entry> {
    used.iter().rev().map(|u| {
        let times = format!("used {}× here", u.count);
        match u.kind {
            "skill" => Entry { cat: "skills", group: "Used in this session", label: format!("/{}", u.key), sub: times, pick: Pick::Command(u.key.clone()) },
            "tool" => Entry { cat: "mcps", group: "Used in this session", label: u.key.clone(), sub: times, pick: Pick::Text(format!("Use {} to ", u.key)) },
            "link" => Entry { cat: "artifacts", group: "Made in this session", label: if u.title.is_empty() { "Published artifact".into() } else { u.title.clone() }, sub: u.key.replace("https://", ""), pick: Pick::Text(format!("{} ", u.key)) },
            _ => Entry { cat: "artifacts", group: "Made in this session", label: u.key.rsplit(['/', '\\']).next().unwrap_or(&u.key).into(), sub: format!("{} · {}", if u.title.is_empty() { "Edited" } else { &u.title }, u.key), pick: Pick::File(u.key.clone()) },
        }
    }).collect()
}

/// Everything the menu can offer. `slash`: only what a "/" can start.
pub fn entries(cmds: &Value, skills: &Value, mcps: &Value, plugins: &Value, used: &[Used], slash: bool, claude: bool) -> Vec<Entry> {
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let all = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut out = if slash { vec![] } else { used_here(used) };
    let seen = |label: &str| !slash && used_here(used).iter().any(|u| u.label == label);
    let cmds = all(cmds);
    let mine: Vec<String> = cmds.iter().filter(|c| c["kind"] == "command").map(|c| s(c, "name")).collect();
    for c in cmds.iter().filter(|c| c["kind"] == "command") { out.push(Entry { cat: "commands", group: "Commands", label: format!("/{}", s(c, "name")), sub: s(c, "description"), pick: Pick::Command(s(c, "name")) }); }
    if claude { for (n, d) in OWN.iter().filter(|o| !mine.iter().any(|m| m == o.0)) { out.push(Entry { cat: "commands", group: "Claude Code", label: format!("/{n}"), sub: d.to_string(), pick: Pick::Command(n.to_string()) }); } }
    for k in all(skills) {
        let n = match k["plugin"].as_str().filter(|p| !p.is_empty()) { Some(p) => format!("{p}:{}", s(&k, "name")), None => s(&k, "name") };
        out.push(Entry { cat: "skills", group: "Skills", label: format!("/{n}"), sub: s(&k, "description"), pick: Pick::Command(n) });
    }
    // Claude reports both as a skill; a used command belongs with the commands
    let typed: Vec<String> = out.iter().filter(|e| e.cat == "commands").map(|e| e.label.clone()).collect();
    for e in out.iter_mut().filter(|e| e.cat == "skills" && e.group == "Used in this session" && typed.contains(&e.label)) { e.cat = "commands"; }
    if !slash {
        for a in cmds.iter().filter(|c| c["kind"] == "agent") { let n = s(a, "name"); out.push(Entry { cat: "agents", group: "Agents", sub: s(a, "description"), pick: Pick::Text(format!("Use the {n} agent to ")), label: n }); }
        for m in all(mcps) { let n = s(&m, "name"); out.push(Entry { cat: "mcps", group: "MCP servers", sub: if m["scope"] == "user" { "All sessions" } else { "This folder" }.into(), pick: Pick::Text(format!("Use {n} to ")), label: n }); }
        for p in all(&plugins["installed"]) {
            let id = s(&p, "id");
            let short = id.split('@').next().unwrap_or("").to_string();
            // built-in ones have nothing to pick from
            let has = |cat: &str| out.iter().any(|e| e.cat == cat && e.label.starts_with(&format!("/{short}:")));
            let sub = if has("skills") { "Show its skills" } else if has("commands") { ITS_COMMANDS } else { continue };
            let name = s(&p, "displayName");
            out.push(Entry { cat: "plugins", group: "Plugins", label: if name.is_empty() { short.clone() } else { name }, sub: sub.into(), pick: Pick::Plugin(short) });
        }
    }
    let fresh: Vec<bool> = out.iter().map(|e| e.group.ends_with("this session") || !seen(&e.label)).collect();
    let mut keep = fresh.into_iter();
    out.retain(|_| keep.next().unwrap_or(true));
    out
}
/// What matches, best first inside each group: names that start with the words, then names, then descriptions.
pub fn filter(all: &[Entry], q: &str) -> Vec<Entry> {
    let q = q.trim().trim_start_matches('/').to_lowercase();
    if q.is_empty() { return all.to_vec(); }
    let rank = |e: &Entry| { let l = e.label.trim_start_matches('/').to_lowercase(); if l.starts_with(&q) { Some(0) } else if l.contains(&q) { Some(1) } else if e.sub.to_lowercase().contains(&q) { Some(2) } else { None } };
    let mut hit: Vec<(u8, usize, &Entry)> = all.iter().enumerate().filter_map(|(i, e)| rank(e).map(|r| (r, i, e))).collect();
    hit.sort_by_key(|h| (h.0, h.1));
    // groups in the order of their best match, so typing "comp" and Enter runs /compact
    let mut out: Vec<Entry> = vec![];
    let mut groups: Vec<&str> = vec![];
    for h in &hit { if !groups.contains(&h.2.group) { groups.push(h.2.group); } }
    for g in groups { out.extend(hit.iter().filter(|h| h.2.group == g).map(|h| h.2.clone())); }
    out
}

/// "Working": the line Claude shows while it runs, without its spinner.
pub fn status(rows: &[String]) -> Option<String> {
    // a short chat leaves the lower part of the screen empty
    let tail: Vec<&String> = rows.iter().rev().skip_while(|l| l.trim().is_empty()).take(16).collect();
    // with text in its box Claude leaves the hint out: then the line with the time says it ("✻ Sprouting… (8s · ↓ 582 tokens)")
    static TIMED: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^\s{0,2}[·✻✶✳✢✽*]\s[^…(]{2,60}…\s\((?:\d+h )?(?:\d+m )?\d+s\b").unwrap());
    let i = tail.iter().position(|l| l.to_lowercase().contains("esc to interrupt")).or_else(|| tail.iter().position(|l| TIMED.is_match(l)))?;
    let line = tail[i].trim().trim_start_matches(|c: char| !c.is_alphanumeric()).to_string();
    // newer versions put the hint in the footer and the status some rows above it
    let spin = |l: &str| l.trim_start().starts_with(['·', '✻', '✶', '✳', '✢', '✽', '*', '●']) && l.contains('…');
    let text = if line.contains('…') { line } else { tail[i..].iter().find(|l| spin(l)).map(|l| l.trim().trim_start_matches(|c: char| !c.is_alphanumeric()).to_string()).unwrap_or("Working…".into()) };
    Some(text.replace("esc to interrupt", "").replace("Esc to interrupt", "").replace("( ·", "(").replace("· )", ")").replace("()", "").split_whitespace().collect::<Vec<_>>().join(" ").replace(" · )", ")").replace(" )", ")"))
}
/// That line as what Claude is doing, and the facts in the brackets behind it (time, tokens).
pub fn status_parts(s: &str, most: usize) -> (String, Vec<String>) {
    let (what, rest) = s.split_once('…').unwrap_or((s, ""));
    let what = what.trim();
    let what = if what.chars().count() > most { what.chars().take(most - 1).collect::<String>().trim_end().to_string() + "…" } else { what.to_string() };
    (what, rest.trim().trim_start_matches('(').split(')').next().unwrap_or("").split('·').map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect())
}
pub fn mode(rows: &[String]) -> Option<&'static str> {
    let t = rows.iter().rev().filter(|r| !r.trim().is_empty()).take(6).map(|s| s.to_lowercase()).collect::<Vec<_>>().join("\n");
    [("bypass permissions on", "Bypass"), ("plan mode on", "Plan"), ("accept edits on", "Accept edits"), ("auto mode on", "Auto"), ("manual mode on", "Manual")].iter().find(|m| t.contains(m.0)).map(|m| m.1)
}
/// Model and effort as Claude's own screen says them, for a chat nothing was sent in yet:
/// "Opus 5.6 with high effort · Claude Max" at the top, or what a command changed below it.
pub fn first_choice(rows: &[String]) -> (Option<String>, Option<String>) {
    let known = |t: &str| MODELS.iter().any(|m| t.to_lowercase().starts_with(m.0));
    let name = |t: &str| t.split([',', '(', '·']).next().unwrap_or("").split(" with ").next().unwrap_or("").split(" and ").next().unwrap_or("").trim().trim_end_matches('.').to_string();
    let Some(top) = rows.iter().position(|r| r.contains("Claude Code v")) else { return (None, None) };
    let (mut model, mut effort) = (None, None);
    for r in &rows[top + 1..] {
        let t = r.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()).trim_end();
        if model.is_none() && known(t) {
            model = Some(name(t));
            effort = t.split_once(" with ").and_then(|x| x.1.split_once(" effort")).map(|x| x.0.trim().to_string());
        }
        if let Some(m) = t.strip_prefix("Set model to ").filter(|m| known(m)) { model = Some(name(m)); }
        if let Some(e) = t.strip_prefix("Set effort level to ").and_then(|e| e.split(|c: char| !c.is_ascii_alphanumeric()).next()).filter(|e| EFFORTS.iter().any(|x| x.0 == *e)) { effort = Some(e.into()); }
    }
    (model, effort)
}
/// About where Claude compacts the chat by itself.
pub fn compact_at(model: &str) -> u64 {
    let major = model.split(|c: char| !c.is_ascii_digit()).find(|p| !p.is_empty()).and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    if major >= 5 { 370_000 } else { 160_000 }
}
pub fn short(n: u64) -> String { if n >= 1_000_000 { format!("{:.1}M", n as f64 / 1e6) } else { format!("{}K", (n as f64 / 1000.).round()) } }

#[cfg(test)]
mod tests {
    #[test]
    fn a_new_chat_has_a_model() {
        let v = |t: &str| super::first_choice(&t.lines().map(String::from).collect::<Vec<_>>());
        let s = |m: &str, e: &str| (Some(m.to_string()), Some(e.to_string()).filter(|e| !e.is_empty()));
        let top = " ▐▛███▜▌   Claude Code v2.1.357\n▝▜█████▛▘  Opus 5.6 with high effort · Claude Max\n  ▘▘ ▝▝    ~\\todo-api\n";
        assert_eq!(v(top), s("Opus 5.6", "high"));
        assert_eq!(v("Claude Code v2.1.357\n  Opus 5.6 (1M context) with xhigh effort · Claude Max"), s("Opus 5.6", "xhigh"));
        assert_eq!(v("Claude Code v2.1.357\n  Haiku 5.5 · Claude Max"), s("Haiku 5.5", ""));
        assert_eq!(v(&format!("{top}❯ /model sonnet\n  ⎿  Set model to Sonnet 5.6 and saved as your default\n❯ /effort low\n  ⎿  Set effort level to low: Quick")), s("Sonnet 5.6", "low"));
        assert_eq!(v("Opus 5.6 with high effort"), (None, None));
    }
    use super::*;
    use serde_json::json;
    #[test]
    fn the_menu_finds_the_best_match_first() {
        let all = entries(&json!([{"kind":"command","name":"ship","description":"Compare and ship"}]), &json!([{"name":"compress","plugin":"img","description":""}]), &json!([]), &json!({}), &[], true, true);
        assert_eq!(filter(&all, "/comp")[0].label, "/compact");
        assert_eq!(filter(&all, "/ship")[0].label, "/ship");
        assert!(filter(&all, "/img:").iter().any(|e| e.label == "/img:compress"));
        assert!(filter(&all, "/zzzz").is_empty());
        let mut used = vec![];
        bump(&mut used, "skill", "ship", "");
        bump(&mut used, "file", "C:\\a\\b.rs", "Made");
        bump(&mut used, "skill", "ship", "");
        let all = entries(&json!([{"kind":"command","name":"ship"}]), &json!([{"name":"compress","plugin":"img"}]), &json!([]), &json!({"installed":[{"id":"img@shop"},{"id":"privacy@builtin"}]}), &used, false, true);
        assert_eq!(all.iter().filter(|e| e.label == "/ship").map(|e| e.sub.as_str()).collect::<Vec<_>>(), ["used 2× here"]);
        assert!(all.iter().all(|e| e.label != "/ship" || e.cat == "commands") && all.iter().any(|e| e.cat == "skills" && e.label == "/img:compress"));
        assert!(!all.iter().any(|e| e.cat == "skills" && e.group == "Claude Code"), "commands have their own menu");
        assert!(all.iter().any(|e| e.cat == "artifacts" && e.label == "b.rs"));
        assert_eq!(all.iter().filter(|e| e.cat == "plugins").map(|e| &e.pick).collect::<Vec<_>>(), [&Pick::Plugin("img".into())]);
    }
    #[test]
    fn status_in_parts() {
        let p = |s: &str| { let (a, b) = status_parts(s, 45); (a, b.join("|")) };
        assert_eq!(p("Architecting… (11s · ↓ 384 tokens · thought for 2s)"), ("Architecting".into(), "11s|↓ 384 tokens|thought for 2s".into()));
        assert_eq!(p("Working… (3s) ────"), ("Working".into(), "3s".into()));
        assert_eq!(p("Working…"), ("Working".into(), "".into()));
        assert_eq!(p("Fixing the menu (mobile)… (1m 2s)"), ("Fixing the menu (mobile)".into(), "1m 2s".into()));
        assert_eq!(p(&"x".repeat(80)).0.chars().count(), 45);
    }
    #[test]
    fn status_and_mode() {
        let typed = |line: &str| status(&["❯ hi", "", line, "  ⎿  Tip: x", "", "──────", "❯ Say cherry", "──────", "  ⏵⏵ auto mode on (shift+tab to cycle)"].map(String::from));
        assert_eq!(typed("✻ Sprouting… (8s · ↓ 582 tokens)").as_deref(), Some("Sprouting… (8s · ↓ 582 tokens)"));
        assert_eq!(typed("* Sprouting… (1m 9s · ↓ 740 tokens)").as_deref(), Some("Sprouting… (1m 9s · ↓ 740 tokens)"));
        for done in ["✻ Sautéed for 1s · done 2:48 AM", "● Bash(sleep 5…)", "* and so on…"] { assert_eq!(typed(done), None); }
        let v = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
        assert_eq!(status(&v("✻ Baking… (12s · ↑ 2k tokens · esc to interrupt)")).unwrap(), "Baking… (12s · ↑ 2k tokens)");
        assert_eq!(status(&v("✻ Baking… (12s)\n\n────\n❯ \n────\n auto mode on · esc to interrupt")).unwrap(), "Baking… (12s)");
        assert_eq!(status(&v("❯ \n? for shortcuts")), None);
        assert_eq!(status(&v(&format!("✻ Baking… (12s · esc to interrupt)\n❯ {}", "\n ".repeat(40)))).unwrap(), "Baking… (12s)");
        assert_eq!(mode(&v("────\n  ⏵⏵ auto mode on (shift+tab to cycle)")), Some("Auto"));
        assert_eq!((compact_at("claude-opus-5-6"), compact_at("claude-3-haiku")), (370_000, 160_000));
    }
}
