// One session's conversation, read from its transcript: messages, tool steps, agents, results.
use super::player::Player;
use super::theme::{self, Heading};
use super::backend;
use gpui::prelude::FluentBuilder as _;
use super::kit::{bump, Used};
use super::files::{path_menu, PathDo};
use gpui::*;
use super::menu::{ContextMenuExt as _, PopupMenu};
use gpui_component::text::TextView;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, PartialEq, Debug)]
pub enum StepState { Running, Done, Failed }
#[derive(Clone, Debug)]
pub struct Shell { pub id: String, pub what: String, pub file: String, pub since: i64 }
#[derive(Clone, Debug)]
pub struct Step { pub tool: String, pub cat: &'static str, pub what: String, pub diff: Vec<(bool, String)>, pub out: String, pub state: StepState }
#[derive(Clone, Debug)]
pub enum Item {
    /// `files`: what was attached, by path; pictures only until the saved message, which has them itself, is there
    You { text: SharedString, images: Vec<Arc<Image>>, pastes: Vec<SharedString>, files: Vec<String>, sending: bool },
    Command(SharedString),
    Prose(SharedString),
    Steps { ids: Vec<String>, open: bool },
    Agent { id: String, kind: SharedString, desc: SharedString, prompt: SharedString, open: bool },
    Files { caption: SharedString, files: Vec<String> },
    Out(SharedString),
    Note(SharedString),
    Took(SharedString),
    Divider(SharedString),
}

/// What the transcript says, without any drawing: kept apart so it can be tested.
#[derive(Default)]
pub struct Thread {
    pub items: Vec<Item>,
    pub steps: HashMap<String, Step>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub ctx: u64,
    /// skills, MCP servers, files and artifacts this chat used or made
    pub used: Vec<Used>,
    /// Claude's to-do list: id, text, state (completed, in_progress, pending)
    pub todos: Vec<(String, String, String)>,
    /// pictures by the number Claude gave them; it counts from 1 again after a restart, so the newest wins
    pub pics: HashMap<usize, Arc<Image>>,
    /// commands Claude left running in the background, oldest first
    pub shells: Vec<Shell>,
    /// the call that stops one, and which it stops
    stops: HashMap<String, String>,
    /// the last item whose look changed, besides the ones added
    changed: Option<usize>,
}

fn s(v: &Value, k: &str) -> String { v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string() }
fn or_else(a: String, b: String) -> String { if a.is_empty() { b } else { a } }
fn between<'a>(t: &'a str, tag: &str) -> Option<&'a str> {
    let (a, b) = (format!("<{tag}>"), format!("</{tag}>"));
    let i = t.find(&a)? + a.len();
    Some(&t[i..i + t[i..].find(&b)?])
}
fn strip_ansi(t: &str) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\x1b\[[0-9;]*m").unwrap());
    RE.replace_all(t, "").into_owned()
}
fn category(name: &str) -> &'static str {
    match name {
        "Read" => "read", "Glob" | "Grep" | "LS" => "search", "Edit" | "MultiEdit" | "NotebookEdit" => "edit", "Write" => "write",
        "Bash" | "PowerShell" | "BashOutput" | "KillShell" => "run", "WebFetch" | "WebSearch" => "web", _ => "other",
    }
}
fn words(cat: &str, n: usize) -> String {
    let (one, many) = match cat {
        "read" => ("Read 1 file", "Read # files"), "search" => ("1 search", "# searches"), "edit" => ("Edited 1 file", "Edited # files"),
        "write" => ("Wrote 1 file", "Wrote # files"), "run" => ("Ran 1 command", "Ran # commands"), "web" => ("1 web lookup", "# web lookups"),
        _ => ("Used 1 tool", "Used # tools"),
    };
    if n == 1 { one.into() } else { many.replace('#', &n.to_string()) }
}
pub fn tool_label(n: &str) -> String {
    if n.starts_with("mcp__") { let t = n.split("__").skip(2).collect::<Vec<_>>().join(" ").replace('_', " "); if t.is_empty() { "Tool".into() } else { t } } else { n.into() }
}
fn tool_what(name: &str, i: &Value) -> String {
    for k in ["command", "file_path", "notebook_path"] { let v = s(i, k); if !v.is_empty() { return v; } }
    let p = s(i, "pattern");
    if !p.is_empty() { let at = s(i, "path"); return if at.is_empty() { p } else { format!("{p}   in {at}") }; }
    for k in ["url", "query", "description", "skill"] { let v = s(i, k); if !v.is_empty() { return v; } }
    if name == "TodoWrite" { return "Updated the to-do list".into(); }
    i.as_object().and_then(|o| o.values().filter_map(|v| v.as_str()).find(|v| !v.trim().is_empty())).map(|v| v.lines().next().unwrap_or("").to_string()).unwrap_or_default()
}
fn data_image(src: &str) -> Option<Arc<Image>> {
    use base64::Engine;
    let (head, body) = src.strip_prefix("data:")?.split_once(";base64,")?;
    let f = match head { "image/png" => ImageFormat::Png, "image/jpeg" | "image/jpg" => ImageFormat::Jpeg, "image/webp" => ImageFormat::Webp, "image/gif" => ImageFormat::Gif, _ => return None };
    Some(Arc::new(Image::from_bytes(f, base64::engine::general_purpose::STANDARD.decode(body).ok()?)))
}

impl Thread {
    fn push(&mut self, i: Item) { self.items.push(i); }
    fn user_text(&mut self, raw: &str, images: Vec<Arc<Image>>) {
        let (raw, pastes) = super::pasted::split(raw);
        let raw = raw.as_str();
        let t = raw.trim();
        if let Some(c) = between(raw, "command-name") {
            let c = c.trim();
            if ["/model", "/effort", "/remote-control", "/compact"].contains(&c) { return; }
            let a = between(raw, "command-args").unwrap_or("").trim();
            let bare = c.trim_start_matches('/');
            if !super::kit::is_own(bare) { bump(&mut self.used, "skill", bare, ""); }
            let line: SharedString = format!("{c} {a}").trim().to_string().into();
            // already shown the moment it was sent
            if matches!(self.items.last(), Some(Item::Command(l)) if *l == line) { return; }
            return self.push(Item::Command(line));
        }
        if let Some(o) = between(raw, "local-command-stdout") {
            let clean = strip_ansi(o).trim().to_string();
            let low = clean.to_lowercase();
            if let Some(m) = clean.strip_prefix("Set model to ") {
                let name = m.trim_start_matches('`').split(['`', '\n']).next().unwrap_or(m).trim().to_string();
                self.model = Some(name.clone());
                return self.push(Item::Note(format!("Model switched to {name}").into()));
            }
            if let Some(e) = clean.strip_prefix("Set effort level to ") {
                let e = e.split_whitespace().next().unwrap_or("").to_string();
                self.effort = Some(e.clone());
                return self.push(Item::Note(format!("Effort set to {e}").into()));
            }
            let closed = clean.len() < 80 && ["dismissed", "panel closed", "cancelled"].iter().any(|x| low.trim_end_matches('.').ends_with(x));
            if clean.is_empty() || closed || clean.starts_with("Kept model as") { return; }
            return self.push(Item::Out(clean.into()));
        }
        if let Some(b) = between(raw, "bash-input") { self.push(Item::Command(format!("! {}", b.trim()).into())); }
        if let Some(o) = between(raw, "bash-stdout") { if !o.trim().is_empty() { self.push(Item::Out(strip_ansi(o.trim()).into())); } }
        if ["<local-command-caveat>", "<system-reminder>", "<bash-", "<task-notification>"].iter().any(|p| t.starts_with(p)) { return; }
        if t.starts_with("[Request interrupted by user") { return self.push(Item::Note("Stopped".into())); }
        static NO: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\[Image #(\d+)\]").unwrap());
        static PIC: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\s*\[Image #\d+\]").unwrap());
        for (n, i) in NO.captures_iter(raw).filter_map(|c| c[1].parse().ok()).zip(&images) { self.pics.insert(n, i.clone()); }
        let shown = PIC.replace_all(raw, "").trim().to_string();
        let (files, shown) = files_first(&shown);
        if !shown.is_empty() || !images.is_empty() || !pastes.is_empty() || !files.is_empty() { self.push(Item::You { text: shown.into(), images, pastes, files, sending: false }); }
    }
    fn tool(&mut self, p: &Value) {
        let (id, name) = (s(p, "id"), s(p, "name"));
        let input = p.get("input").cloned().unwrap_or(Value::Null);
        if name == "SendUserFile" || name == "SendUserFiles" {
            if let Some(f) = input.get("files").and_then(|f| f.as_array()) {
                return self.push(Item::Files { caption: s(&input, "caption").into(), files: f.iter().filter_map(|x| x.as_str().map(String::from)).collect() });
            }
        }
        if name == "TaskStop" || name == "KillShell" { self.stops.insert(id.clone(), or_else(s(&input, "task_id"), s(&input, "shell_id"))); }
        if name == "Skill" { let k = s(&input, "skill"); if !k.is_empty() { bump(&mut self.used, "skill", k.trim_start_matches('/'), ""); } }
        if let Some(m) = name.strip_prefix("mcp__") {
            let srv = m.split("__").next().unwrap_or(m);
            let srv = srv.strip_prefix("claude_ai_").or_else(|| srv.strip_prefix("plugin_").and_then(|p| p.split_once('_')).map(|p| p.1)).unwrap_or(srv);
            bump(&mut self.used, "tool", srv, "");
        }
        if ["Write", "Edit", "MultiEdit", "NotebookEdit"].contains(&name.as_str()) { let f = or_else(s(&input, "file_path"), s(&input, "notebook_path")); if !f.is_empty() { bump(&mut self.used, "file", &f, if name == "Write" { "Made" } else { "" }); } }
        let or = or_else;
        match name.as_str() {
            "TodoWrite" => if let Some(l) = input["todos"].as_array() {
                self.todos = l.iter().map(|t| { let st = s(t, "status"); (String::new(), if st == "in_progress" { or(s(t, "activeForm"), s(t, "content")) } else { s(t, "content") }, st) }).collect();
            },
            // newer Claude: one call per task; its number comes with the answer
            "TaskCreate" => {
                if !self.todos.iter().any(|t| t.2 != "completed") { self.todos.clear(); }
                self.todos.push((id.clone(), s(&input, "subject"), "pending".into()));
            }
            "TaskUpdate" => {
                let (n, st) = (s(&input, "taskId"), s(&input, "status"));
                if st == "deleted" { self.todos.retain(|t| t.0 != n); }
                else if let Some(t) = self.todos.iter_mut().find(|t| t.0 == n) { if !st.is_empty() { t.2 = st; } let name = s(&input, "subject"); if !name.is_empty() { t.1 = name; } }
            }
            _ => {}
        }
        let mut diff = vec![];
        if name == "Edit" {
            diff.extend(s(&input, "old_string").lines().take(30).map(|l| (false, l.to_string())));
            diff.extend(s(&input, "new_string").lines().take(30).map(|l| (true, l.to_string())));
        }
        let agent = name == "Agent" || name == "Task";
        let what: String = tool_what(&name, &input).chars().take(400).collect();
        self.steps.insert(id.clone(), Step { cat: category(&name), what, diff, out: String::new(), state: StepState::Running, tool: name });
        if agent {
            let k = s(&input, "subagent_type");
            let kind = if k.is_empty() { "Agent".to_string() } else { k[..1].to_uppercase() + &k[1..] };
            let d = s(&input, "description");
            return self.push(Item::Agent { id, kind: kind.into(), desc: if d.is_empty() { "Agent".into() } else { d.into() }, prompt: s(&input, "prompt").into(), open: false });
        }
        let n = self.items.len();
        if let Some(Item::Steps { ids, .. }) = self.items.last_mut() { ids.push(id); self.changed = Some(n - 1); }
        else { self.push(Item::Steps { ids: vec![id], open: false }); }
    }
    pub fn apply(&mut self, r: &Value) {
        let text = |k: &str| r.get(k).and_then(|x| x.as_str()).map(String::from);
        if let Some(m) = text("model") { self.model = Some(m); }
        if let Some(e) = text("effort") { self.effort = Some(e); }
        if let Some(m) = text("mode") { self.mode = Some(m); }
        if let Some(c) = r.get("ctx").and_then(|c| c.as_u64()).filter(|c| *c > 0) { self.ctx = c; }
        let empty = vec![];
        let parts = r.get("parts").and_then(|p| p.as_array()).unwrap_or(&empty);
        match s(r, "k").as_str() {
            "user" => {
                let mut texts = vec![];
                let mut images = vec![];
                for p in parts {
                    match s(p, "t").as_str() {
                        "text" => texts.push(s(p, "v")),
                        "img" => images.extend(data_image(&s(p, "src"))),
                        "result" => {
                            let id = s(p, "id");
                            if let Some(t) = self.todos.iter_mut().find(|t| t.0 == id) {
                                let v = s(p, "v");
                                if let Some(n) = v.split_once('#').map(|x| x.1.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).filter(|n| !n.is_empty()) { t.0 = n; }
                            }
                            if let Some(st) = self.steps.get_mut(&id) {
                                let v = s(p, "v").trim_end().to_string();
                                if st.tool.contains("claude-artifacts__publish") || st.tool.contains("claude-artifacts__edit_version") {
                                    static URL: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#"https://claude\.ai/[^\s"')\]]+"#).unwrap());
                                    static NAME: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#""title"\s*:\s*"([^"]+)""#).unwrap());
                                    if let Some(u) = URL.find(&v) { bump(&mut self.used, "link", u.as_str(), NAME.captures(&v).map(|c| c.get(1).unwrap().as_str()).unwrap_or("")); }
                                }
                                if let Some((n, file)) = super::shell_started(&v).filter(|_| ["Bash", "PowerShell", "Monitor"].contains(&st.tool.as_str())) {
                                    let since = chrono::DateTime::parse_from_rfc3339(&s(p, "at")).map(|t| t.timestamp_millis()).unwrap_or(0);
                                    self.shells.retain(|x| x.id != n);
                                    self.shells.push(Shell { id: n.into(), what: st.what.clone(), file: file.into(), since });
                                }
                                if let Some(n) = self.stops.remove(&id).filter(|_| !p.get("err").is_some_and(crate::util::truthy)) { self.shells.retain(|x| x.id != n); }
                                let agent = st.tool == "Agent" || st.tool == "Task";
                                // a background agent answers at once with "launched": it is still working
                                if !(agent && v.to_lowercase().starts_with("async agent launched")) {
                                    st.state = if p.get("err").is_some_and(crate::util::truthy) { StepState::Failed } else { StepState::Done };
                                    if st.out.is_empty() { st.out = v; }
                                }
                                self.changed = self.items.iter().rposition(|i| match i { Item::Steps { ids, .. } => ids.contains(&id), Item::Agent { id: a, .. } => *a == id, _ => false });
                            }
                        }
                        _ => {}
                    }
                }
                if !texts.is_empty() || !images.is_empty() {
                    // the saved message takes the place of the copy shown the moment you sent it
                    self.items.retain(|i| !matches!(i, Item::You { sending: true, .. }));
                    self.user_text(&texts.join("\n"), images);
                }
            }
            "assistant" => for p in parts {
                match s(p, "t").as_str() {
                    "text" => { let v = s(p, "v"); if !v.trim().is_empty() && !["(no content)", "No response requested."].contains(&v.trim()) { self.push(Item::Prose(v.into())); } }
                    "tool" => self.tool(p),
                    _ => {}
                }
            },
            "dur" => {
                let sec = (r.get("ms").and_then(|m| m.as_f64()).unwrap_or(0.) / 1000.).round() as u64;
                let took = if sec >= 60 { format!("Worked {}m {}s", sec / 60, sec % 60) } else { format!("Worked {sec}s") };
                let at = chrono::DateTime::parse_from_rfc3339(&s(r, "at")).ok().map(|t| clock(t.with_timezone(&chrono::Local).naive_local(), chrono::Local::now().date_naive()));
                self.push(Item::Took(match at { Some(at) => format!("{took} | {at}"), None => took }.into()));
            }
            // in an agent's own conversation: what it was asked to do, and what others told it
            "told" => {
                let (from, text) = (s(r, "from"), s(r, "v"));
                self.push(Item::Agent { id: String::new(), kind: if from.is_empty() { "Instructions".into() } else { format!("From {from}").into() }, desc: text.split_whitespace().take(40).collect::<Vec<_>>().join(" ").into(), prompt: text.into(), open: false });
            }
            "over" => { let id = s(r, "id"); self.shells.retain(|x| x.id != id); }
            "unqueue" => self.items.retain(|i| !matches!(i, Item::You { sending: true, .. })),
            "compact" => { self.ctx = r.get("post").and_then(|p| p.as_u64()).unwrap_or(0); self.push(Item::Divider("Conversation compacted".into())); }
            _ => {}
        }
    }
    fn summary(&self, ids: &[String]) -> (String, bool, bool) {
        let mut n: Vec<(&str, usize)> = vec![];
        let (mut run, mut bad) = (false, false);
        for st in ids.iter().filter_map(|i| self.steps.get(i)) {
            match n.iter_mut().find(|x| x.0 == st.cat) { Some(x) => x.1 += 1, None => n.push((st.cat, 1)) }
            run |= st.state == StepState::Running;
            bad |= st.state == StepState::Failed;
        }
        (n.iter().map(|(c, k)| words(c, *k)).collect::<Vec<_>>().join(" · "), run, bad)
    }
}

pub struct ChatView {
    pub id: String,
    /// this is an agent's own conversation, not the session's
    agent: bool,
    dir: String,
    /// the link under the pointer, and the message it is in
    over: Option<(usize, SharedString)>,
    /// answers with their paths made into links
    linked: HashMap<SharedString, SharedString>,
    /// videos and sounds Claude sent, by path
    players: HashMap<String, Entity<Player>>,
    pub thread: Thread,
    offset: Value,
    head: u64,
    pub loaded: bool,
    busy: bool,
    older: bool,
    list: ListState,
    pub working: bool,
    /// Your messages have a button to go back to before them.
    pub can_rewind: bool,
    pub sent_at: Option<std::time::Instant>, agents: HashMap<String, Value>, asked: bool, returned: bool,
}
pub enum ChatEvent { Grow(Entity<Player>), Read(SharedString), Open(String), Act(PathDo, String), Zoom(Arc<Image>), Agent(String), /// back to before this message: what it says, with its files or without, and how many like it come later
    Rewind(Vec<String>, usize) }
impl EventEmitter<ChatEvent> for ChatView {}

impl ChatView {
    pub fn new(id: String, dir: String, cx: &mut Context<Self>) -> Self {
        let list = ListState::new(0, ListAlignment::Bottom, px(800.));
        list.set_follow_mode(FollowMode::Tail);
        let mut v = Self { agent: id.contains(':'), id, dir, over: None, linked: HashMap::new(), players: HashMap::new(), thread: Thread::default(), offset: json!(0), head: 0, loaded: false, busy: false, older: false, list, working: false, can_rewind: false, agents: HashMap::new(), asked: false, returned: false, sent_at: None };
        v.poll(cx);
        v
    }
    /// How far the end is below what you see.
    fn below(&self) -> Pixels { self.list.max_offset_for_scrollbar().y + self.list.scroll_px_offset_for_scrollbar().y }
    fn to_end(&self) { self.list.set_follow_mode(FollowMode::Tail); }
    /// You came back to this chat: it shows the newest, unless you had scrolled well up and nothing was added since.
    pub fn back(&mut self) {
        self.returned = true;
        if self.below() < self.list.viewport_bounds().size.height { self.to_end(); }
    }
    fn synced(&mut self, before: usize) {
        // a nudge up is not reading further up
        if !self.list.is_following_tail() && self.below() < px(40.) { self.to_end(); }
        let n = self.thread.items.len();
        if n < before { self.list.reset(n); return; }
        if n > before { self.list.splice(before..before, n - before); }
        if let Some(i) = self.thread.changed.take() { if i < before { self.list.remeasure_items(i..i + 1); } }
    }
    /// Reads what was added to the transcript since last time.
    pub fn poll(&mut self, cx: &mut Context<Self>) {
        if self.busy { return; }
        self.busy = true;
        let job = backend::ask(cx, "cl-transcript", vec![json!(self.id), self.offset.clone()]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                if r.get("reset").is_some() {
                    v.thread = Thread::default(); v.offset = json!(0); v.list.reset(0); v.poll(cx);
                    return;
                }
                if r.get("error").is_some() || r.is_null() { return; }
                let first = !v.loaded;
                v.loaded = true;
                let before = v.thread.items.len();
                let sending = sending_at(&v.thread.items);
                let returned = std::mem::take(&mut v.returned);
                if let Some(rs) = r["records"].as_array() {
                    if rs.is_empty() && !first { v.offset = r["offset"].clone(); return; }
                    if v.offset == json!(0) && r["truncated"].as_bool() == Some(true) { v.head = r["start"].as_u64().unwrap_or(0); }
                    for x in rs { v.thread.apply(x); }
                }
                v.offset = r["offset"].clone();
                let kept = settle(&v.list, &sending, &v.thread.items, before);
                v.synced(kept);
                if returned { v.to_end(); }
                cx.notify();
            });
        }).detach();
    }
    pub fn poll_agents(&mut self, cx: &mut Context<Self>) {
        if self.asked && self.agents.is_empty() && !self.thread.items.iter().any(|i| matches!(i, Item::Agent { .. })) { return; }
        self.asked = true;
        let job = backend::ask(cx, "cl-agents", vec![json!(self.id)]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                for a in r.as_array().into_iter().flatten() {
                    let id = s(a, "toolUseId");
                    if a["finished"].as_bool() == Some(true) { if let Some(st) = v.thread.steps.get_mut(&id) { if st.state == StepState::Running { st.state = StepState::Done; } } }
                    v.agents.insert(id, a.clone());
                }
                cx.notify();
            });
        }).detach();
    }
    fn load_older(&mut self, cx: &mut Context<Self>) {
        if self.older || self.head == 0 { return; }
        self.older = true;
        let job = backend::ask(cx, "cl-transcript-before", vec![json!(self.id), json!(self.head)]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |v, cx| {
                v.older = false;
                v.head = r["start"].as_u64().unwrap_or(0);
                let mut old = Thread::default();
                for x in r["records"].as_array().into_iter().flatten() { old.apply(x); }
                let n = old.items.len();
                old.items.append(&mut v.thread.items);
                v.thread.items = old.items;
                for (k, st) in old.steps { v.thread.steps.entry(k).or_insert(st); }
                v.list.splice(0..0, n);
                cx.notify();
            });
        }).detach();
    }
    /// Shows a message the moment it is sent; the saved one replaces it.
    /// A message has been waiting for its turn, longer than a normal send takes.
    pub fn waiting(&self) -> bool {
        self.sent_at.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(1500)) && self.thread.items.iter().any(|i| matches!(i, Item::You { sending: true, .. }))
    }
    pub fn sent(&mut self, text: String, pastes: Vec<SharedString>, files: Vec<String>, cx: &mut Context<Self>) {
        self.sent_at = Some(std::time::Instant::now());
        let n = self.thread.items.len();
        let slash = pastes.is_empty() && files.is_empty() && text.starts_with('/') && !text.contains('\n');
        // only opens a list, nothing of the conversation
        if slash && ["/rewind", "/checkpoint"].contains(&text.trim()) { self.list.scroll_to_end(); return cx.notify(); }
        self.thread.items.push(if slash { Item::Command(text.trim().to_string().into()) } else { Item::You { text: text.into(), images: vec![], pastes, files, sending: true } });
        self.list.splice(n..n, 1);
        self.list.scroll_to_end();
        cx.notify();
    }
    /// One of the agents this chat started, by the call that did: its file, name and state.
    pub fn agent(&self, tool: &str) -> Option<(String, String, &'static str)> {
        let a = self.agents.get(tool)?;
        let state = if a["stopped"] == true { "Stopped" } else if a["finished"] == true { "Done" } else { "" };
        Some((s(a, "agentId"), s(a, "description"), state))
    }
    /// The agents that are running now, oldest first. `up` is how long this session has been running.
    pub fn crew(&self, up: std::time::Duration) -> Vec<super::crew::Live> {
        let mut v: Vec<_> = self.agents.values().filter(|a| a["finished"].as_bool() != Some(true) && a["idle"].as_u64().is_some_and(|n| n <= up.as_secs())).map(|a| {
            let kind = s(a, "type");
            super::crew::Live {
                tool: s(a, "toolUseId"), kind: if kind.is_empty() || kind == "general-purpose" { "Agent".into() } else { kind }, desc: s(a, "description"),
                now: a.get("last").filter(|l| l.is_object()).map(|l| format!("{}  {}", tool_label(&s(l, "name")), s(l, "what"))).unwrap_or_default(),
                since: s(a, "startedAt"), secs: a["secs"].as_u64().unwrap_or(0), tokens: a["tokens"].as_u64().unwrap_or(0),
            }
        }).collect();
        v.sort_by(|a, b| a.since.cmp(&b.since).then_with(|| a.tool.cmp(&b.tool)));
        v
    }
    /// Commands Claude left running, as long as the Claude that started them is.
    pub fn shells(&self, up: std::time::Duration) -> Vec<Shell> {
        let from = chrono::Utc::now().timestamp_millis() - up.as_millis() as i64;
        self.thread.shells.iter().filter(|x| x.since >= from).cloned().collect()
    }
    /// What you told an agent. Claude keeps that with the agent, not in this chat.
    pub fn told(&mut self, who: &str, text: &str, cx: &mut Context<Self>) {
        let n = self.thread.items.len();
        self.thread.items.push(Item::Note(format!("You to {who}: {text}").into()));
        self.list.splice(n..n, 1);
        self.list.scroll_to_end();
        cx.notify();
    }
    /// Claude is idle and `text` is back in its box: when that is the last thing here, it was cancelled. Claude's
    /// file still has it, until the next message.
    pub fn cancelled(&mut self, text: &str, cx: &mut Context<Self>) {
        if !self.thread.items.last().is_some_and(|i| is_yours(i, text)) { return; }
        self.thread.items.pop();
        let n = self.thread.items.len();
        self.list.splice(n..n + 1, 0);
        cx.notify();
    }
    /// Claude went back to before the message `text` (`later`: how many like it come after it). Its file says so only
    /// with your next message; until then what was undone is just not shown.
    pub fn rewound(&mut self, text: &str, later: usize, cx: &mut Context<Self>) {
        let Some(at) = undone(&self.thread.items, text, later) else { return };
        let n = self.thread.items.len();
        self.thread.items.truncate(at);
        self.list.splice(at..n, 0);
        self.to_end();
        cx.notify();
    }
    pub fn unsent(&mut self, cx: &mut Context<Self>) {
        let (at, n) = (sending_at(&self.thread.items), self.thread.items.len());
        self.thread.items.retain(|i| !matches!(i, Item::You { sending: true, .. }));
        settle(&self.list, &at, &self.thread.items, n);
        cx.notify();
    }
    fn ask_rewind(&mut self, ix: usize, cx: &mut Context<Self>) {
        let words = |i: &Item| match i { Item::You { text, files, sending: false, .. } => { let mut v = vec![text.to_string()]; if !files.is_empty() { v.push(format!("{} {text}", files.join(" "))); } Some(v) } _ => None };
        let Some(texts) = self.thread.items.get(ix).and_then(words) else { return };
        let same = super::rewind::bare(&texts[0]);
        let later = self.thread.items[ix + 1..].iter().filter_map(words).filter(|t| super::rewind::bare(&t[0]) == same).count();
        cx.emit(ChatEvent::Rewind(texts, later));
    }
    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.thread.items.get_mut(ix) { Some(Item::Steps { open, .. }) | Some(Item::Agent { open, .. }) => *open = !*open, _ => return }
        self.list.remeasure_items(ix..ix + 1);
        cx.notify();
    }

    fn code(t: impl Into<SharedString>) -> Div {
        div().font_family(theme::MONO).text_size(px(13.)).line_height(px(19.)).text_color(theme::t2()).child(t.into())
    }
    fn output(id: ElementId, t: &str) -> impl IntoElement {
        let short: String = t.lines().take(400).collect::<Vec<_>>().join("\n");
        div().id(id).mt(px(6.)).max_h(px(320.)).overflow_y_scroll().p(px(10.)).rounded(px(5.)).bg(theme::inset()).child(Self::code(short).text_color(theme::t3()))
    }
    fn menu(me: Entity<Self>, p: String) -> impl Fn(PopupMenu, &mut Window, &mut App) -> PopupMenu + 'static {
        move |m, _, _| { let me = me.clone(); path_menu(m, p.clone(), move |d, p, cx| me.update(cx, |_, cx| cx.emit(ChatEvent::Act(d, p)))) }
    }
    fn who(name: &'static str, you: bool) -> impl IntoElement {
        div().flex().items_center().gap(px(8.)).pt(px(18.)).pb(px(6.))
            .child(svg().path(if you { "ui/diao.svg" } else { "ui/dia.svg" }).size(px(11.)).text_color(if you { theme::t3() } else { theme::accent() }))
            .child(div().label(px(15.)).text_color(if you { theme::t2() } else { theme::t1() }).child(theme::up(name)))
    }
    fn sum_row(&self, ix: usize, open: bool, body: impl IntoElement, cx: &mut Context<Self>) -> impl IntoElement {
        div().id(("sum", ix)).flex().items_center().gap(px(8.)).h(px(32.)).px(px(10.)).rounded(px(5.)).bg(theme::plate()).cursor_pointer().text_size(px(15.)).text_color(theme::t2())
            .hover(|s| s.bg(theme::plate2()))
            .child(svg().path("ui/chev.svg").size(px(11.)).text_color(theme::t4()).with_transformation(Transformation::rotate(percentage(if open { 0. } else { 0.75 }))))
            .child(body)
            .on_click(cx.listener(move |v, _, _, cx| v.toggle(ix, cx)))
    }

    fn item(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(it) = self.thread.items.get(ix).cloned() else { return div().into_any_element() };
        let claude = |i: &Item| !matches!(i, Item::You { .. } | Item::Command(_) | Item::Divider(_));
        let first = claude(&it) && (ix == 0 || !claude(&self.thread.items[ix - 1]));
        let body: AnyElement = match it {
            Item::You { text, images, pastes, files, sending } => div().flex().flex_col().items_end().pt(px(20.)).opacity(if sending { 0.6 } else { 1. })
                .children((!images.is_empty()).then(|| div().flex().flex_wrap().justify_end().gap(px(8.)).pb(px(8.)).children(images.into_iter().enumerate().map(|(k, im)| {
                    let big = im.clone();
                    div().id(("pic", k)).cursor_pointer().map(|d| { let s = imagesize::blob_size(im.bytes()).ok(); d.child(picture(img(im), s, 320., 180.)) })
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::Zoom(big.clone()))))
                }))))
                .children((!files.is_empty()).then(|| div().flex().flex_wrap().justify_end().gap(px(8.)).pb(px(if text.is_empty() && pastes.is_empty() { 0. } else { 8. })).children(files.into_iter().enumerate().map(|(k, f)| {
                    let (icon, name) = file_look(&f);
                    div().id(("sent", k)).cursor_pointer().context_menu(Self::menu(cx.entity(), f.clone())).map(|d| if is_image(&f) { d.child(picture(img(std::path::PathBuf::from(&f)), file_size(&f), 320., 180.)) }
                        else { d.h(px(44.)).max_w(px(320.)).flex().items_center().gap(px(10.)).px(px(14.)).rounded(px(6.)).bg(theme::plate2()).hover(|s| s.bg(theme::plate3())).text_color(theme::t1()).child(svg().path(format!("ui/{icon}.svg")).flex_none().size(px(15.)).text_color(theme::t3())).child(div().min_w_0().truncate().child(name)) })
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::Open(f.clone()))))
                }))))
                .children((!pastes.is_empty()).then(|| div().flex().flex_wrap().justify_end().gap(px(8.)).pb(px(if text.is_empty() { 0. } else { 8. })).children(pastes.into_iter().enumerate().map(|(k, p)| {
                    super::pasted::card(("paste", k), &p).on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::Read(p.clone()))))
                }))))
                .children((!text.is_empty()).then(|| div().w_full().group("you").flex().justify_end().items_center().gap(px(8.))
                    .children((self.can_rewind && !sending).then(|| div().id(("rewind", ix)).flex_none().size(px(28.)).flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().invisible().group_hover("you", |s| s.visible()).hover(|s| s.bg(theme::plate2()))
                        .child(svg().path("ui/rewind.svg").size(px(15.)).text_color(theme::t2())).tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Rewind to before this message").build(window, cx))
                        .on_click(cx.listener(move |v, _, _, cx| v.ask_rewind(ix, cx)))))
                    .child(div().min_w_0().max_w(relative(0.85)).px(px(14.)).py(px(10.)).rounded(px(6.)).bg(theme::plate2()).text_color(theme::t1())
                        .child(TextView::markdown(("you", ix), escape_md(&text)).selectable(true))))).into_any_element(),
            Item::Command(c) => div().flex().justify_end().pt(px(20.)).child(div().px(px(12.)).py(px(8.)).rounded(px(5.)).bg(theme::plate2()).child(Self::code(c).text_color(theme::t1()))).into_any_element(),
            Item::Prose(t) => { let (me, hover, menu) = (cx.entity().downgrade(), cx.entity().downgrade(), cx.entity()); let t = match self.linked.get(&t) { Some(l) => l.clone(), None => { let l: SharedString = super::links::linked(&t, &self.dir).into(); self.linked.insert(t, l.clone()); l } };
                div().py(px(4.)).context_menu(move |m, window, cx| {
                    let url = menu.read(cx).over.clone().filter(|o| o.0 == ix).map(|o| o.1);
                    match url.and_then(|u| super::links::path_of(&u).or_else(|| u.starts_with("http").then(|| u.to_string()))) { Some(p) => Self::menu(menu.clone(), p)(m, window, cx), None => m }
                }).child(TextView::markdown(("md", ix), t).style(theme::markdown()).selectable(true)
                .on_link_hover(move |url, _, cx| { let _ = hover.update(cx, |v, _| match url { Some(u) => v.over = Some((ix, u.clone())), None => if v.over.as_ref().is_some_and(|o| o.0 == ix) { v.over = None } }); })
                .on_link_click(move |url, e, _, cx| match super::links::path_of(url) {
                    // the right button only opens the menu
                    _ if e.is_right_click() => {}
                    Some(p) => { let _ = me.update(cx, |_, cx| cx.emit(ChatEvent::Open(p))); }
                    None => cx.open_url(url),
                })
                .code_block_actions(|code, _, _| {
                    let c = code.code().to_string();
                    div().id("copy").cursor_pointer().p(px(4.)).child(svg().path("ui/copy.svg").size(px(14.)).text_color(theme::t3())).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(c.clone())))
                })).into_any_element() }
            Item::Steps { ids, open } => {
                let (txt, run, bad) = self.thread.summary(&ids);
                let head = self.sum_row(ix, open, div().flex().gap(px(8.)).child(div().when(bad, |d| d.text_color(theme::danger())).child(txt)).children(run.then(|| div().text_color(theme::accent()).child("running"))), cx);
                div().py(px(4.)).child(head).children(open.then(|| div().pl(px(14.)).pt(px(6.)).flex().flex_col().gap(px(10.)).children(ids.iter().filter_map(|i| self.thread.steps.get(i)).enumerate().map(|(k, st)| {
                    let path = (st.cat == "read" || st.cat == "edit" || st.cat == "write").then(|| st.what.clone());
                    div().child(div().flex().items_start().gap(px(10.))
                        .child(div().flex_none().label(px(14.)).line_height(px(19.)).text_color(if st.state == StepState::Failed { theme::danger() } else { theme::t3() }).child(theme::up(&tool_label(&st.tool))))
                        .child(match path {
                            Some(p) => { let (q, p2) = (p.clone(), p.clone()); div().id(("path", k)).min_w_0().cursor_pointer().hover(|s| s.opacity(0.8)).child(Self::code(p).text_color(theme::accent())).on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::Open(q.clone())))).context_menu(Self::menu(cx.entity(), p2)).into_any_element() }
                            None => div().min_w_0().child(Self::code(st.what.clone())).into_any_element(),
                        }))
                        .children((!st.diff.is_empty()).then(|| div().mt(px(6.)).p(px(10.)).rounded(px(5.)).bg(theme::inset()).children(st.diff.iter().map(|(add, l)| Self::code(format!("{} {l}", if *add { '+' } else { '-' })).text_color(if *add { theme::accent() } else { theme::danger() })))))
                        .children((!st.out.is_empty()).then(|| Self::output(("out", k).into(), &st.out)))
                })))).into_any_element()
            }
            Item::Agent { id, kind, desc, prompt, open } => {
                let st = self.thread.steps.get(&id).cloned();
                let state = st.as_ref().map(|s| s.state.clone()).unwrap_or(StepState::Done);
                let a = self.agents.get(&id);
                let now = a.filter(|_| state == StepState::Running).and_then(|a| a.get("last")).filter(|l| l.is_object()).map(|l| format!("{}  {}", tool_label(&s(l, "name")), s(l, "what")));
                let steps = a.and_then(|a| a["steps"].as_u64()).map(|n| format!("{n} step{}", if n == 1 { "" } else { "s" }));
                let (word, col) = match state { StepState::Running => ("running", theme::accent()), StepState::Done => ("done", theme::t3()), StepState::Failed => ("failed", theme::danger()) }; let word = if state == StepState::Done && a.is_some_and(|a| a["stopped"] == true) { "stopped" } else { word };
                let seen = a.is_some().then(|| { let id = id.clone(); div().id("see").flex_none().px(px(7.)).h(px(22.)).flex().items_center().rounded(px(4.)).label(px(13.)).text_color(theme::t2()).hover(|s| s.bg(theme::plate3())).child(theme::up("Open"))
                    .on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); cx.emit(ChatEvent::Agent(id.clone())) })) });
                let head = self.sum_row(ix, open, div().flex().flex_1().min_w_0().gap(px(10.)).items_center()
                    .child(div().label(px(14.)).text_color(theme::t3()).child(theme::up(&kind))).child(div().flex_1().min_w_0().truncate().child(desc)).children(steps.map(|n| div().text_color(theme::t4()).child(n))).children((!id.is_empty()).then(|| div().text_color(col).child(word))).children(seen), cx);
                div().py(px(4.)).child(head)
                    .children(now.map(|n| div().pl(px(30.)).pt(px(4.)).truncate().child(Self::code(n).text_color(theme::t4()))))
                    .children(open.then(|| div().pl(px(14.)).pt(px(8.)).children((!id.is_empty()).then(|| div().label(px(13.)).text_color(theme::t3()).child(theme::up("Instructions")))).child(Self::output("ask".into(), &prompt))
                        .children(st.filter(|s| !s.out.is_empty()).map(|s| div().pt(px(10.)).child(div().label(px(13.)).text_color(theme::t3()).child(theme::up("Answer"))).child(Self::output("ans".into(), &s.out)))))).into_any_element()
            }
            Item::Files { caption, files } => div().py(px(6.)).flex().flex_col().gap(px(8.)).children((!caption.is_empty()).then(|| div().text_color(theme::t2()).child(caption)))
                .children(files.into_iter().enumerate().map(|(k, f)| {
                    // as Claude wrote it, that can be from its own folder
                    let f = if std::path::Path::new(&f).is_relative() { std::path::Path::new(&self.dir).join(&f).to_string_lossy().into_owned() } else { f };
                    let there = std::path::Path::new(&f).is_file();
                    if there && super::player::plays(&f) {
                        let p = self.players.entry(f.clone()).or_insert_with(|| {
                            let p = cx.new(|cx| Player::new(f.clone(), cx));
                            cx.subscribe(&p, |_, p, _: &super::player::Grow, cx| cx.emit(ChatEvent::Grow(p))).detach();
                            p
                        }).clone();
                        // while it is shown large, its place stays
                        let gap = p.read(cx).big.then(|| p.read(cx).gap());
                        return div().id(("file", k)).flex().child(match gap { Some(g) => g.into_any_element(), None => p.into_any_element() }).context_menu(Self::menu(cx.entity(), f)).into_any_element();
                    }
                    let pic = there && is_image(&f);
                    let note = if there { super::player::about(&f) } else { "not there any more".into() };
                    let (p, p2, name) = (f.clone(), f.clone(), f.rsplit(['/', '\\']).next().unwrap_or(&f).to_string());
                    div().id(("file", k)).cursor_pointer().map(|d| if pic { { let s = file_size(&f); d.child(picture(img(std::path::PathBuf::from(f)), s, 900., 420.)) } }
                        else { d.w(px(440.)).max_w_full().flex().items_center().gap(px(12.)).px(px(14.)).h(px(54.)).rounded(px(6.)).bg(theme::plate()).hover(|s| s.bg(theme::plate2())).child(svg().path("ui/file.svg").flex_none().size(px(20.)).text_color(theme::t3()))
                            .child(div().flex_1().min_w_0().child(div().truncate().line_height(px(20.)).text_color(if there { theme::t1() } else { theme::t3() }).child(name)).child(div().text_size(px(13.)).line_height(px(17.)).text_color(theme::t4()).child(note))) })
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::Open(p.clone())))).context_menu(Self::menu(cx.entity(), p2)).into_any_element()
                }).collect::<Vec<_>>()).into_any_element(),
            Item::Out(t) => Self::output(("local", ix).into(), &t).into_any_element(),
            Item::Note(t) => div().py(px(6.)).text_size(px(14.)).text_color(theme::t3()).child(t).into_any_element(),
            Item::Took(t) => div().pt(px(4.)).pb(px(6.)).text_size(px(13.)).text_color(theme::t4()).child(t).into_any_element(),
            Item::Divider(t) => div().flex().items_center().gap(px(14.)).py(px(22.)).child(div().h(px(1.)).flex_1().bg(theme::line2())).child(div().label(px(14.)).text_color(theme::t3()).child(theme::up(&t))).child(div().h(px(1.)).flex_1().bg(theme::line2())).into_any_element(),
        };
        let more = (ix == 0 && self.head > 0).then(|| div().id("older").mt(px(14.)).h(px(34.)).flex().items_center().justify_center().rounded(px(5.)).bg(theme::plate()).cursor_pointer().hover(|s| s.bg(theme::plate2())).text_color(theme::t3())
            .child(if self.older { "Loading earlier messages…" } else { "Show earlier messages" }).on_click(cx.listener(|v, _, _, cx| { v.load_older(cx); cx.notify(); })));
        div().w_full().px(px(24.)).children(more).children(first.then(|| Self::who(if self.agent { "Agent" } else { "Claude" }, false))).child(body).into_any_element()
    }
}
/// The icon and the name on the card of an attached file; an attached session has its title.
pub fn file_look(f: &str) -> (&'static str, String) {
    if let Some((_, title)) = crate::m_transcript::share::of(f) { return ("chat", title); }
    (if super::player::is_video(f) || super::player::is_sound(f) { "play" } else { "file" }, f.rsplit(['/', '\\']).next().unwrap_or(f).to_string())
}
/// Which of your messages says `text`, when `later` others like it come after it.
fn undone(items: &[Item], text: &str, later: usize) -> Option<usize> {
    let want = super::rewind::bare(text);
    items.iter().enumerate().rev().filter(|(_, i)| is_yours(i, text) || matches!(i, Item::You { text: t, sending: false, .. } if !want.is_empty() && super::rewind::bare(t) == want)).map(|(k, _)| k).nth(later)
}
fn is_yours(i: &Item, text: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    matches!(i, Item::You { text: t, files, .. } if { let all = bare(&files.concat()) + &bare(t); !all.is_empty() && all == bare(text) })
}
/// Attached files are saved as their paths in front of your words: takes those off that are really there.
fn files_first(t: &str) -> (Vec<String>, String) {
    let (mut files, mut rest) = (vec![], t.trim());
    loop {
        let b = rest.as_bytes();
        let full = if cfg!(windows) { b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') } else { b.first() == Some(&b'/') };
        if !full { break; }
        // a path can have spaces in it
        let ends = rest.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(i, _)| i).chain([rest.len()]).take_while(|i| *i <= 400).take(30);
        let Some(end) = ends.into_iter().find(|i| std::path::Path::new(&rest[..*i]).is_file()) else { break };
        files.push(rest[..end].to_string());
        rest = rest[end..].trim_start();
    }
    (files, rest.to_string())
}
fn sending_at(items: &[Item]) -> Vec<usize> { items.iter().enumerate().filter(|(_, i)| matches!(i, Item::You { sending: true, .. })).map(|(i, _)| i).collect() }
/// The saved copy of a message came in and the ones shown while sending are gone: takes out only those, so what
/// you are looking at stays put. Returns how many of the `before` items are left.
fn settle(list: &ListState, sending: &[usize], now: &[Item], before: usize) -> usize {
    if sending.is_empty() || !sending_at(now).is_empty() { return before; }
    for i in sending.iter().rev() { list.splice(*i..*i + 1, 0); }
    let left = before - sending.len();
    // steps near the end may have changed in the same go
    list.remeasure_items(left.saturating_sub(40)..left);
    left
}
/// When an answer was finished; with the day if that was not today.
pub fn clock(t: chrono::NaiveDateTime, today: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    let day = if t.date() == today { "" } else if t.year() == today.year() { "%b %-d, " } else { "%b %-d %Y, " };
    t.format(&format!("{day}%-I:%M %p")).to_string()
}
/// How large a picture is shown: never larger than it is, whole, and in its own proportions.
fn fit(s: Option<imagesize::ImageSize>, w: f32, h: f32) -> (f32, f32) {
    let Some((iw, ih)) = s.map(|s| (s.width as f32, s.height as f32)).filter(|s| s.0 >= 1. && s.1 >= 1.) else { return (w.min(h * 1.5), w.min(h * 1.5) / 1.5) };
    let k = (w / iw).min(h / ih).min(1.);
    ((iw * k).min(w).max(1.), (ih * k).min(h).max(1.))
}
/// The space is known before the picture is loaded, and the picture can't grow out of it: what follows never ends up on top of it.
fn picture(i: Img, s: Option<imagesize::ImageSize>, w: f32, h: f32) -> impl IntoElement {
    let (w, h) = fit(s, w, h);
    let mut d = div().w(px(w)).max_w_full().overflow_hidden();
    d.style().aspect_ratio = Some(w / h);
    d.child(i.size_full().object_fit(ObjectFit::Contain).rounded(px(5.)))
}
/// Reads only the start of the file, once.
fn file_size(p: &str) -> Option<imagesize::ImageSize> {
    thread_local!(static SEEN: std::cell::RefCell<HashMap<String, imagesize::ImageSize>> = Default::default());
    if let Some(s) = SEEN.with_borrow(|m| m.get(p).copied()) { return Some(s); }
    let s = imagesize::size(p).ok()?;
    SEEN.with_borrow_mut(|m| m.insert(p.to_string(), s));
    Some(s)
}
pub fn is_image(p: &str) -> bool { matches!(p.rsplit('.').next().unwrap_or("").to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg") }

/// Your own messages are shown as typed: Markdown's special characters are escaped and line breaks kept.
fn escape_md(t: &str) -> String {
    let mut o = String::with_capacity(t.len() + 16);
    for c in t.chars() {
        if c == '\n' { o.push_str("  \n"); continue; }
        if "\\`*_{}[]()#+-!|<>~&".contains(c) { o.push('\\'); }
        o.push(c);
    }
    o
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let empty = self.loaded && self.thread.items.is_empty() && !self.agent;
        let away = !empty && !self.list.is_following_tail() && self.list.is_scrolled_to_end() == Some(false);
        div().relative().size_full().text_size(theme::chat_size()).line_height(theme::chat_size() * 1.56).text_color(theme::t2())
            .children(empty.then(|| div().px(px(24.)).pt(px(40.)).child(div().heading(px(44.)).text_color(theme::t1()).child("WHAT’S THE JOB?"))
                .child(div().pt(px(10.)).max_w(px(460.)).text_color(theme::t3()).child("Type below to start. Menus and questions show up here as buttons; the Terminal tab shows the raw session any time."))))
            .child(list(self.list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.item(ix, cx))).size_full())
            .children(away.then(|| div().id("jump").absolute().bottom(px(14.)).right(px(24.)).size(px(36.)).flex().items_center().justify_center().rounded(px(6.)).bg(theme::plate3()).cursor_pointer().hover(|s| s.opacity(0.85))
                .child(svg().path("ui/down.svg").size(px(16.)).text_color(theme::t1())).on_click(cx.listener(|v, _, _, cx| { v.list.set_follow_mode(FollowMode::Tail); v.list.scroll_to_end(); cx.notify(); }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn a_rewind_takes_back_the_right_message() {
        use super::{undone, Item};
        let you = |t: &str| Item::You { text: t.to_string().into(), images: vec![], pastes: vec![], files: vec![], sending: false };
        let l = [you("start"), Item::Prose("ok".into()), you("continue"), Item::Prose("ok".into()), you("make it\n blue"), you("continue")];
        assert_eq!(["start", "continue", "[Image #2] make it blue", "other"].map(|t| undone(&l, t, 0)), [Some(0), Some(5), Some(4), None]);
        assert_eq!((undone(&l, "continue", 1), undone(&l, "continue", 2)), (Some(2), None));
    }
    #[test]
    fn messages_taken_back() {
        use super::{is_yours, Item, Thread};
        let you = |t: &str, sending| Item::You { text: t.to_string().into(), images: vec![], pastes: vec![], files: vec![], sending };
        let mut t = Thread::default();
        t.items = vec![you("first", false), Item::Prose("answer".into()), you("wait", true), you("wait too", true)];
        t.apply(&serde_json::json!({ "k": "unqueue" }));
        assert_eq!(t.items.len(), 2);
        assert!(is_yours(&you("one  two\nthree", false), "one two three"));
        assert!(!is_yours(&you("one", false), "one more") && !is_yours(&you("", false), "") && !is_yours(&Item::Prose("a".into()), "a"));
    }
    #[test]
    fn attached_files_are_not_text() {
        let dir = std::env::temp_dir().join(format!("relay files {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("my clip.mp4"), dir.join("notes.md"));
        for f in [&a, &b] { std::fs::write(f, "x").unwrap(); }
        let (a, b, gone) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned(), dir.join("gone.md").to_string_lossy().into_owned());
        assert_eq!(super::files_first(&format!("{a} {b} use these\nnow")), (vec![a.clone(), b.clone()], "use these\nnow".into()));
        assert_eq!(super::files_first(&b), (vec![b.clone()], String::new()));
        for t in [format!("look at {b}"), format!("{gone} hi"), "/help me".into(), "C: is full".into(), String::new()] { assert_eq!(super::files_first(&t), (vec![], t.clone())); }
        let sent = super::Item::You { text: "use these".into(), images: vec![], pastes: vec![], files: vec![b.clone()], sending: false };
        assert!(super::is_yours(&sent, &format!("{b} use these")) && !super::is_yours(&sent, "use these"));
        for f in [&a, &b] { std::fs::remove_file(f).unwrap(); }
        std::fs::remove_dir(&dir).unwrap();
    }
    #[test]
    fn sending_does_not_move_the_chat() {
        use super::{settle, sending_at, Item};
        let you = |sending| Item::You { text: "hi".into(), images: vec![], pastes: vec![], files: vec![], sending };
        let mut items: Vec<Item> = (0..100).map(|i| Item::Note(i.to_string().into())).collect();
        items.push(you(true));
        let list = gpui::ListState::new(101, gpui::ListAlignment::Bottom, gpui::px(800.));
        list.scroll_to(gpui::ListOffset { item_ix: 60, offset_in_item: gpui::px(12.) });
        let at = sending_at(&items);
        // still waiting: nothing to take out
        assert_eq!(settle(&list, &at, &items, 101), 101);
        items.retain(|i| !matches!(i, Item::You { sending: true, .. }));
        items.push(you(false));
        assert_eq!(settle(&list, &at, &items, 101), 100);
        list.splice(100..100, 1);
        let top = list.logical_scroll_top();
        assert_eq!((list.item_count(), top.item_ix, top.offset_in_item), (101, 60, gpui::px(12.)));
    }
    #[test]
    fn tells_when_it_was_done() {
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let t = d(2026, 12, 22).and_hms_opt(21, 6, 40).unwrap();
        assert_eq!(super::clock(t, d(2026, 12, 22)), "9:06 PM");
        assert_eq!(super::clock(t, d(2026, 12, 23)), "Dec 22, 9:06 PM");
        assert_eq!(super::clock(t, d(2027, 1, 1)), "Dec 22 2026, 9:06 PM");
        let mut v = super::Thread::default();
        v.apply(&serde_json::json!({ "k": "dur", "ms": 7000, "at": "2020-01-05T12:00:00.000Z" }));
        assert!(matches!(&v.items[0], super::Item::Took(x) if x.starts_with("Worked 7s | Jan ") && x.contains("2020")));
    }
    #[test]
    fn updates_are_shown_and_thinking_is_not() {
        let line = |show: serde_json::Value, v: &str| crate::m_transcript::slim(&serde_json::json!({ "type": "assistant", "thinkingDisplay": show, "message": { "model": "m", "content": [{ "type": "thinking", "thinking": v }] } }));
        let mut t = super::Thread::default();
        for r in [line("updates".into(), "The hall is done."), line("updates".into(), ""), line(serde_json::Value::Null, "secret")].into_iter().flatten() { t.apply(&r); }
        assert!(matches!(&t.items[..], [super::Item::Prose(x)] if x.as_ref() == "The hall is done."), "{:?}", t.items);
    }
    #[test]
    fn commands_left_running() {
        let line = |o: serde_json::Value| crate::m_transcript::slim(&o).unwrap();
        let mut t = super::Thread::default();
        let run = |t: &mut super::Thread, id: &str, tool: &str, input: serde_json::Value, said: &str| {
            t.apply(&line(serde_json::json!({ "type": "assistant", "message": { "model": "m", "content": [{ "type": "tool_use", "id": id, "name": tool, "input": input }] } })));
            t.apply(&line(serde_json::json!({ "type": "user", "timestamp": "2026-12-23T02:00:00.000Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": said }] } })));
        };
        run(&mut t, "a", "Bash", serde_json::json!({ "command": "npm run dev", "description": "Start the site" }), "Command running in background with ID: b1x. Output is being written to: C:\\t\\b1x.output. You will be notified");
        run(&mut t, "b", "Bash", serde_json::json!({ "command": "sleep 99" }), "Command was moved to the background (ID: b2x) so that a message can reach you. Output is being written to: /tmp/b2x.output");
        run(&mut t, "c", "Bash", serde_json::json!({ "command": "cat notes" }), "it says: Command running in background with ID: b3x");
        assert_eq!(t.shells.iter().map(|x| (x.id.as_str(), x.file.as_str())).collect::<Vec<_>>(), [("b1x", "C:\\t\\b1x.output"), ("b2x", "/tmp/b2x.output")]);
        assert!(t.shells[0].since > 0 && !t.shells[0].what.is_empty());
        t.apply(&line(serde_json::json!({ "type": "queue-operation", "operation": "enqueue", "content": "<task-notification>\n<task-id>b1x</task-id>\n<status>completed</status>\n</task-notification>" })));
        assert_eq!(t.shells.len(), 1);
        run(&mut t, "d", "TaskStop", serde_json::json!({ "task_id": "b2x" }), "Successfully stopped task: b2x");
        assert!(t.shells.is_empty());
        assert_eq!(crate::ui::shell_started("Command did not complete within its 118s timeout and was moved to the background (ID: b4x). Output is being written to: C:\\a b\\b4x.output. You").unwrap(), ("b4x", "C:\\a b\\b4x.output"));
    }
    #[test]
    fn pictures_fit() {
        let f = |w, h| fit(Some(imagesize::ImageSize { width: w, height: h }), 320., 180.);
        assert_eq!(f(60, 40), (60., 40.));
        let (w, h) = f(2400, 600);
        assert!((w - 320.).abs() < 0.01 && (h - 80.).abs() < 0.01);
        for (w, h) in [(614, 666), (300, 1400), (9000, 3), (1, 1), (4000, 4000)] {
            let (a, b) = f(w, h);
            assert!((1. ..=320.).contains(&a) && (1. ..=180.).contains(&b), "{a} {b}");
        }
        let (w, h) = fit(None, 320., 180.);
        assert!(w > 0. && h > 0. && h <= 180.);
    }
    fn run(rs: Vec<Value>) -> Thread { let mut t = Thread::default(); for r in rs { t.apply(&r); } t }
    #[test]
    fn to_do_list() {
        let mut t = Thread::default();
        let tool = |id: &str, name: &str, input: Value| json!({"k":"assistant","parts":[{"t":"tool","id":id,"name":name,"input":input}]});
        t.apply(&tool("a", "TaskCreate", json!({"subject":"One"})));
        t.apply(&json!({"k":"user","parts":[{"t":"result","id":"a","v":"Task #4 created successfully: One"}]}));
        t.apply(&tool("b", "TaskUpdate", json!({"taskId":"4","status":"in_progress"})));
        assert_eq!(t.todos, vec![("4".to_string(), "One".to_string(), "in_progress".to_string())]);
        t.apply(&tool("c", "TodoWrite", json!({"todos":[{"content":"Do","activeForm":"Doing","status":"in_progress"}]})));
        assert_eq!(t.todos[0].1, "Doing");
    }
    #[test]
    fn a_turn_with_tools_groups_steps_and_takes_results() {
        let t = run(vec![
            json!({"k":"user","parts":[{"t":"text","v":"fix it [Image #1]"}]}),
            json!({"k":"assistant","model":"claude-opus-5-6","parts":[{"t":"text","v":"On it."},{"t":"tool","id":"a","name":"Read","input":{"file_path":"C:\\x.rs"}},{"t":"tool","id":"b","name":"Bash","input":{"command":"ls"}}]}),
            json!({"k":"user","parts":[{"t":"result","id":"b","v":"nope\n","err":true}]}),
            json!({"k":"dur","ms":65000}),
        ]);
        assert!(matches!(&t.items[0], Item::You { text, .. } if text == "fix it"));
        let Item::Steps { ids, .. } = &t.items[2] else { panic!("{:?}", t.items) };
        assert_eq!(t.summary(ids), ("Read 1 file · Ran 1 command".into(), true, true));
        assert!(matches!(&t.items[3], Item::Took(x) if x == "Worked 1m 5s"));
        assert_eq!(t.model.as_deref(), Some("claude-opus-5-6"));
    }
    #[test]
    fn commands_and_their_output() {
        let t = run(vec![
            json!({"k":"user","parts":[{"t":"text","v":"<command-name>/add-dir</command-name><command-args>..\\x</command-args>"}]}),
            json!({"k":"user","parts":[{"t":"text","v":"<local-command-stdout>\u{1b}[1mAdded\u{1b}[0m</local-command-stdout>"}]}),
            json!({"k":"user","parts":[{"t":"text","v":"<local-command-stdout>Config dialog dismissed</local-command-stdout>"}]}),
            json!({"k":"user","parts":[{"t":"text","v":"<system-reminder>x</system-reminder>"}]}),
        ]);
        assert_eq!(t.items.len(), 2);
        assert!(matches!(&t.items[0], Item::Command(c) if c == "/add-dir ..\\x"));
        assert!(matches!(&t.items[1], Item::Out(c) if c == "Added"));
    }
    #[test]
    fn the_saved_message_replaces_the_instant_copy() {
        let mut t = Thread::default();
        t.items.push(Item::You { text: "hi".into(), images: vec![], pastes: vec![], files: vec![], sending: true });
        t.apply(&json!({"k":"user","parts":[{"t":"text","v":"hi"}]}));
        assert_eq!(t.items.len(), 1);
        assert!(matches!(&t.items[0], Item::You { sending: false, .. }));
    }
}
