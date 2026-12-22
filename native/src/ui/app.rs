// The window: session list, header, the open session (terminal and chat), limits, menus.
use super::backend::{ask, send};
use super::card::{Card, Moved};
use super::chat::{ChatEvent, ChatView};
use super::files::{Files, FilesEvent, PathDo};
use super::kit;
use super::pages::{Counts, PageEvent, Pages, Tab};
use super::terminal::{TermEvent, TermView};
use super::theme::{self, Heading};
use crate::util::Event;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use super::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Chat, Terminal, Split, Code }
/// `Skip`: the terminal was asked for, or has had its turn.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Early { Not, Shown, Skip }
impl Early {
    /// `text`: the chat can be shown. `typing`: something is written in the message box.
    fn next(self, up: bool, asking: bool, text: bool, typing: bool) -> Early {
        match self {
            Early::Not if up => Early::Skip,
            Early::Not if text => Early::Shown,
            // never takes the page away from under a half-written message, unless there is a question to answer
            Early::Shown if up && (asking || !typing) => Early::Skip,
            e => e,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum State { Needs, Working, Live, Idle }

#[derive(Clone, Debug, Default, PartialEq)]
struct Sess { id: String, title: String, dir: String, runtime: String, modified: i64, pinned: bool, shell: bool, messages: u64 }

struct Open {
    sess: Sess,
    term: Entity<TermView>,
    chat: Entity<ChatView>,
    card: Entity<Card>,
    files: Entity<Files>,
    started: Instant,
    /// the program itself is on screen (the loading animation is over)
    up: bool,
    /// Terminal view: the end of the chat stands in until the agent is on screen
    early: Early,
    text_at: Option<Instant>,
    closed: Option<String>,
    /// pasted into the terminal since the chat's picture number `.0`, so not sent yet
    pics: (usize, Vec<String>),
    _subs: Vec<Subscription>,
}
struct Meter { name: String, reset: String, pct: f32 }

pub struct Relay {
    folders: Vec<(String, Vec<Sess>)>,
    /// the page on screen, and the slide from the one before it
    seen: Option<(String, Mode)>,
    swipe: Option<Swipe>,
    /// sessions from top to bottom of the sidebar: a lower one comes in from the right
    listed: Vec<String>,
    pending: Vec<Sess>,
    open: HashMap<String, Open>,
    active: Option<String>,
    live: HashSet<String>,
    busy: HashSet<String>,
    attention: HashSet<String>,
    /// when a session was first seen: rows keep their place while you work
    order: HashMap<String, i64>,
    closed_secs: HashSet<String>,
    expanded: HashSet<String>,
    modes: HashMap<String, Mode>,
    mode: Mode,
    meters: Vec<Meter>,
    search: Entity<InputState>,
    /// sessions whose messages contain what is in the search box
    hits: HashSet<String>,
    search_no: u32,
    update: Value,
    composer: Entity<TextareaState>,
    drafts: HashMap<String, String>,
    files: HashMap<String, Vec<String>>,
    rename: Option<(String, Entity<InputState>)>,
    ask: Option<Ask>,
    toast: Option<(SharedString, Instant)>,
    zoom: Option<ImageSource>,
    kit: Option<Kit>,
    kit_q: Entity<InputState>,
    /// "+" is open: its buttons take the place of the model, effort and mode ones
    plus: bool,
    /// when that last changed, and how often: the buttons slide in and out
    plus_at: (u32, Instant),
    /// the "+" list a click outside just closed: the same click on its button must not open it again
    kit_shut: Option<(&'static str, Instant)>,
    /// which of the model/effort/mode/context lists is open
    /// the open menu of a button under the message box, and the one just closed (it fades out)
    drop: Option<Drop>,
    gone: Option<(Drop, Instant)>,
    drops: u32,
    /// what was just picked there, until the session reports it
    picked: HashMap<(String, &'static str), (String, Instant)>,
    side_w: Pixels,
    chat_w: f32,
    win_w: Pixels,
    drag: Option<Drag>,
    loaded: bool,
    power: Value,
    page: Option<(Entity<Pages>, Subscription)>,
    look: Value,
    fresh: Option<Fresh>,
    agents: Vec<(String, String)>,
    _subs: Vec<Subscription>,
}
#[derive(Clone, Copy, PartialEq)]
enum Drag { Side, Split }
/// The open "/" or "+" menu.
struct Kit { all: Vec<kit::Entry>, shown: Vec<kit::Entry>, sel: usize, slash: bool, cat: &'static str, loading: bool, scroll: ScrollHandle }
/// The "New session" window: which folder, which agent.
struct Fresh { dir: Option<String>, agent: String }
/// The menu of Model, Effort, Mode or Context.
#[derive(Clone, Copy, PartialEq)]
struct Drop { what: &'static str, n: u32, /// where the highlight is, and where it came from
    sel: Option<usize>, from: usize, moves: u32, /// chosen: flashes a moment before the menu closes
    picked: bool }
const DROP_OUT: Duration = Duration::from_millis(140);
const CHOICE: f32 = 54.;
fn choices_of(what: &str) -> kit::Choices { match what { "model" => kit::MODELS, "effort" => kit::EFFORTS, "mode" => kit::MODES, _ => &[] } }
/// Which one is in use now.
fn choice_now(what: &str, now: &str) -> Option<usize> { choices_of(what).iter().position(|&(v, label, _)| now.eq_ignore_ascii_case(v) || now.eq_ignore_ascii_case(label) || what == "model" && now.to_lowercase().starts_with(v)) }
/// One page pushing the other out sideways.
struct Swipe { from: Option<(String, Mode)>, /// 1: the new page comes from the right, -1: from the left
    dir: f32, ran: f32, last: Instant }
const SWIPE: f32 = 300.;
impl Swipe {
    /// Time goes on by what was really drawn: a chat that is slow to show for the first time does not eat up the slide.
    fn step(&mut self) -> bool { self.ran += (self.last.elapsed().as_secs_f32() * 1000.).min(24.); self.last = Instant::now(); self.ran < SWIPE }
    /// How far the new page is still away, in page widths.
    fn away(&self) -> f32 { let t = 1. - (self.ran / SWIPE).clamp(0., 1.); t * t * t }
}
impl Mode {
    /// What is left of the chat, and whether the chat is there.
    fn panes(self) -> (Option<Mode>, bool) { match self { Mode::Chat => (None, true), Mode::Terminal => (Some(Mode::Terminal), false), Mode::Split => (Some(Mode::Terminal), true), Mode::Code => (Some(Mode::Code), true) } }
}
const PLUS_OUT: Duration = Duration::from_millis(200);
/// Quick at first, then settling: the curve of all of Relay's small movements.
pub fn glide(t: f32) -> f32 { let t = 1. - t.clamp(0., 1.); 1. - t * t * t * t * t }
/// A question over the window with one action.
struct Ask { title: String, text: String, yes: String, danger: bool, run: Option<Box<dyn FnOnce(&mut Relay, &mut Window, &mut Context<Relay>)>> }

fn last_seg(p: &str) -> String { p.split(['/', '\\']).filter(|s| !s.is_empty()).next_back().unwrap_or(p).to_string() }
fn now_ms() -> i64 { chrono::Utc::now().timestamp_millis() }
fn time_of(v: &Value) -> i64 { v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis()).or_else(|| v.as_i64()).unwrap_or(0) }
fn ago(ms: i64) -> String {
    if ms == 0 { return String::new(); }
    let m = ((now_ms() - ms) / 60_000).max(0);
    match m { 0 => "now".into(), 1..=59 => format!("{m}m"), 60..=1439 => format!("{}h", m / 60), _ => format!("{}d", m / 1440) }
}
/// A chat that begins with a slash command is named after the command, without its markup.
fn clean_title(t: &str) -> String {
    let after = |tag: &str| t.split_once(tag).map(|x| x.1.split('<').next().unwrap_or("").trim().to_string());
    if let Some(c) = after("<command-name>") { return format!("{c} {}", after("<command-args>").unwrap_or_default()).trim().to_string(); }
    let t = t.trim_start_matches("Implement the following plan:");
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tag = rest[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match rest[i..].find('>') { Some(j) if tag => { out.push(' '); rest = &rest[i + j + 1..]; } _ => { out.push('<'); rest = &rest[i + 1..]; } }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// The name you gave a session, else Claude's title for it, else how it began.
pub fn title_of(v: &Value) -> String {
    let g = |k: &str| v.get(k).and_then(|x| x.as_str()).filter(|x| !x.trim().is_empty());
    let t = clean_title(g("name").or(g("aiTitle")).or(g("summary")).or(g("firstPrompt")).unwrap_or(""));
    if t.is_empty() { "New session".into() } else { t }
}
fn sess_of(v: &Value, dir: &str) -> Sess {
    let g = |k: &str| v.get(k).and_then(|x| x.as_str()).filter(|x| !x.trim().is_empty());
    Sess {
        id: g("sessionId").unwrap_or("").into(), title: title_of(v), dir: g("projectPath").unwrap_or(dir).into(),
        runtime: g("runtime").unwrap_or("claude").into(), modified: time_of(v.get("modified").or(v.get("created")).unwrap_or(&Value::Null)),
        pinned: v.get("starred").is_some_and(crate::util::truthy), shell: g("type") == Some("terminal"), messages: v["messageCount"].as_u64().unwrap_or(0),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen { Gone, Asking, Starting, Ready }
fn is_rule(l: &str) -> bool {
    let v = l.trim();
    let n = v.chars().filter(|c| *c == '─' || *c == '━').count();
    v.chars().take(3).filter(|c| *c == '─' || *c == '━').count() == 3 && n >= 8.max((v.chars().count() as f32 * 0.6) as usize)
}
/// Can the agent take a message? Not while it starts, asks something or has quit.
pub fn screen_state(rows: &[String]) -> Screen {
    let tail: Vec<&String> = rows.iter().filter(|r| !r.trim().is_empty()).rev().take(10).collect();
    let t = tail.iter().rev().map(|s| s.to_lowercase()).collect::<Vec<_>>().join("\n");
    if t.contains("session exited") || t.contains("didn't start because") { return Screen::Gone; }
    static ASK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"enter to (confirm|select)|to navigate|navigate\s*·\s*enter|space to (select|toggle)|enter\s+toggle|esc to (cancel|close|exit|go back)|\b1[.)]\s+(yes|no|allow)").unwrap());
    if ASK.is_match(&t) { return Screen::Asking; }
    if rows.iter().filter(|r| is_rule(r)).count() < 2 { return Screen::Starting; }
    Screen::Ready
}
/// What is typed in the agent's own box: the lines between the last two rules.
pub fn typed_text(rows: &[String]) -> String {
    let r: Vec<usize> = rows.iter().enumerate().filter(|(_, l)| is_rule(l)).map(|(i, _)| i).collect();
    if r.len() < 2 { return String::new(); }
    rows[r[r.len() - 2] + 1..r[r.len() - 1]].iter().map(|l| l.trim().trim_start_matches(['❯', '>', '›']).trim()).collect::<Vec<_>>().join(" ").trim().to_string()
}
fn squash(s: &str) -> String { s.chars().filter(|c| !c.is_whitespace()).collect() }

impl Relay {
    pub fn new(events: async_channel::Receiver<Event>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a session"));
        let composer = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 9).submit_on_enter(true).placeholder("Message Claude"));
        let kit_q = cx.new(|cx| InputState::new(window, cx).placeholder("Search commands, skills, agents and MCP servers"));
        let me = cx.weak_entity();
        let subs = vec![
            // before the text box's own keys, so Up, Tab and Esc can go to the session or the open menu
            cx.intercept_keystrokes(move |e, window, cx| { let _ = me.update(cx, |t, cx| t.keystroke(&e.keystroke, window, cx)); }),
            cx.subscribe(&kit_q, |t, q, e: &InputEvent, cx| if matches!(e, InputEvent::Change) { let q = q.read(cx).value().to_string(); t.kit_filter(&q, cx); }),
            cx.subscribe(&search, |t, _, e: &InputEvent, cx| { if matches!(e, InputEvent::Change) { t.find_messages(cx); } cx.notify(); }),
            cx.subscribe_in(&composer, window, |t, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { secondary: false, shift: false } => t.submit(window, cx),
                InputEvent::Change => t.typed(cx),
                _ => {}
            }),
        ];
        // Backend events, a burst at a time, so heavy output costs one redraw and not hundreds.
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(first) = events.recv().await {
                let mut batch = vec![first];
                while batch.len() < 256 { match events.try_recv() { Ok(e) => batch.push(e), Err(_) => break } }
                if this.update_in(cx, |t, window, cx| for (ch, a) in batch { t.event(&ch, a, window, cx); }).is_err() { break; }
            }
        }).detach();
        cx.spawn_in(window, async move |this, cx| {
            let mut n = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                n = n.wrapping_add(1);
                if this.update_in(cx, |t, window, cx| t.tick(n, window, cx)).is_err() { break; }
            }
        }).detach();
        let mut me = Self {
            folders: vec![], seen: None, swipe: None, listed: vec![], pending: vec![], open: HashMap::new(), active: None, live: HashSet::new(), busy: HashSet::new(), attention: HashSet::new(), order: HashMap::new(),
            closed_secs: HashSet::new(), expanded: HashSet::new(), modes: HashMap::new(), mode: Mode::Split, meters: vec![], search, hits: HashSet::new(), search_no: 0, update: Value::Null, composer, drafts: HashMap::new(), files: HashMap::new(),
            rename: None, ask: None, toast: None, zoom: None, kit: None, kit_q, plus: false, plus_at: (0, Instant::now() - PLUS_OUT), kit_shut: None, drop: None, gone: None, drops: 0, picked: HashMap::new(), side_w: px(340.), chat_w: 0.4, win_w: px(1400.), drag: None, loaded: false, power: Value::Null, page: None, look: Value::Null, fresh: None, agents: vec![], _subs: subs,
        };
        me.restore_prefs(cx);
        me.load(cx);
        me.poll_live(cx);
        me.load_meters(cx);
        me
    }

    // ---------------------------------------------------------------- saved choices
    fn restore_prefs(&mut self, cx: &mut Context<Self>) {
        let job = ask(cx, "get-setting", vec![json!("nativeUi")]);
        cx.spawn(async move |this, cx| {
            let p = job.await;
            let _ = this.update(cx, |t, cx| {
                let set = |k: &str| p[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<HashSet<_>>();
                t.closed_secs = set("closed");
                t.expanded = set("expanded");
                if let Some(w) = p["side"].as_f64() { t.side_w = px(w as f32); }
                if let Some(w) = p["chat"].as_f64() { t.chat_w = w as f32; }
                t.mode = mode_of(p["mode"].as_str()).unwrap_or(Mode::Split);
                for (k, v) in p["modes"].as_object().into_iter().flatten() { if let Some(m) = mode_of(v.as_str()) { t.modes.insert(k.clone(), m); } }
                cx.notify();
            });
        }).detach();
        let job = ask(cx, "get-setting", vec![json!("nativeLook")]);
        cx.spawn(async move |this, cx| {
            let look = job.await;
            let _ = this.update(cx, |t, cx| t.set_look(look, cx));
        }).detach();
    }
    fn set_look(&mut self, look: Value, cx: &mut Context<Self>) {
        if let Some(m) = mode_of(look["openIn"].as_str()).filter(|_| look["openIn"] != self.look["openIn"]) { self.mode = m; }
        super::theme::set(&look, cx);
        self.look = look;
        cx.notify();
    }
    fn open_page(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.active.as_ref().and_then(|a| self.open.get(a)).map(|o| o.sess.dir.clone());
        let (look, counts) = (self.look.clone(), self.counts());
        let page = cx.new(|cx| Pages::new(tab, dir, look, counts, self.update.clone(), window, cx));
        window.focus(&page.read(cx).focus.clone(), cx);
        let sub = cx.subscribe_in(&page, window, |t, _, e: &PageEvent, window, cx| match e {
            PageEvent::Close => { t.page = None; t.focus_input(window, cx); cx.notify(); }
            PageEvent::Say(s) => t.say(s.clone(), cx),
            PageEvent::Look(l) => { if let Some(m) = mode_of(l["openIn"].as_str()).filter(|_| l["openIn"] != t.look["openIn"]) { t.mode = m; } t.look = l.clone(); }
            PageEvent::Changed => t.load(cx),
            PageEvent::Session(id) => { t.page = None; t.open_session(id.clone(), window, cx); }
            PageEvent::Start { dir, project, text } => {
                t.page = None;
                let mut extra = Map::new();
                extra.insert("projectId".into(), json!(project));
                t.new_session(dir.clone(), "claude", extra, window, cx);
                if !text.is_empty() { t.put(text.clone(), window, cx); } // to read and send, not sent by itself
            }
            PageEvent::Open(p) => { ask(cx, "rl-open-in-editor", vec![json!(p)]).detach(); },
            PageEvent::Put(s) => if t.active.is_none() { t.say("Open a session first", cx) } else { t.page = None; let old = t.composer.read(cx).value().to_string(); t.put(format!("{s}{old}"), window, cx); },
        });
        self.page = Some((page, sub));
        cx.notify();
    }
    fn counts(&self) -> Counts {
        use chrono::{Datelike as _, Local, TimeZone as _};
        let all: Vec<&Sess> = self.folders.iter().flat_map(|f| f.1.iter()).collect();
        let today = Local::now().date_naive();
        let day = |ms: i64| Local.timestamp_millis_opt(ms).single().map(|d| (today - d.date_naive()).num_days());
        let days = (0..14).rev().map(|i| {
            let d = today - chrono::Duration::days(i);
            (if i == 0 { "Today".into() } else { format!("{}", d.day()) }, all.iter().filter(|s| day(s.modified) == Some(i)).count())
        }).collect();
        let mut top: HashMap<String, u64> = HashMap::new();
        for s in all.iter().filter(|s| day(s.modified).is_some_and(|d| d < 14)) { *top.entry(last_seg(&s.dir)).or_default() += s.messages.max(1); }
        let mut top: Vec<_> = top.into_iter().collect();
        top.sort_by_key(|x| std::cmp::Reverse(x.1));
        top.truncate(6);
        Counts { sessions: all.len(), messages: all.iter().map(|s| s.messages).sum(), days, top }
    }
    fn save_prefs(&self, cx: &App) {
        let name = |m: &Mode| match m { Mode::Chat => "chat", Mode::Terminal => "terminal", Mode::Split => "split", Mode::Code => "code" };
        let modes: Map<String, Value> = self.modes.iter().map(|(k, m)| (k.clone(), json!(name(m)))).collect();
        ask(cx, "set-setting", vec![json!("nativeUi"), json!({ "closed": self.closed_secs, "expanded": self.expanded, "side": f32::from(self.side_w), "chat": self.chat_w, "mode": name(&self.mode), "modes": modes })]).detach();
    }

    // ---------------------------------------------------------------- data
    fn load(&mut self, cx: &mut Context<Self>) {
        let job = ask(cx, "get-projects", vec![json!(false)]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                let Some(ps) = r.as_array() else { return };
                t.folders = ps.iter().map(|p| {
                    let dir = p["projectPath"].as_str().unwrap_or("").to_string();
                    let ss = p["sessions"].as_array().into_iter().flatten().filter(|s| !s.get("archived").is_some_and(crate::util::truthy)).map(|s| sess_of(s, &dir)).filter(|s| !s.id.is_empty()).collect();
                    (dir, ss)
                }).collect();
                t.loaded = true;
                let known: HashMap<&String, &Sess> = t.folders.iter().flat_map(|f| f.1.iter()).map(|s| (&s.id, s)).collect();
                t.pending.retain(|s| !known.contains_key(&s.id));
                for (id, o) in t.open.iter_mut() { if let Some(s) = known.get(id) { o.sess = (*s).clone(); } }
                cx.notify();
            });
        }).detach();
    }
    fn poll_live(&mut self, cx: &mut Context<Self>) {
        let job = ask(cx, "get-active-sessions", vec![]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                let now: HashSet<String> = r.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                if now != t.live { t.busy.retain(|b| now.contains(b)); t.live = now; cx.notify(); }
            });
        }).detach();
    }
    fn load_meters(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            let Ok(job) = this.update(cx, |_, cx| ask(cx, "get-usage", vec![])) else { break };
            let u = job.await;
            let rows: Vec<Meter> = u["limits"].as_array().into_iter().flatten().map(|r| {
                let g = |k: &str| r[k].as_str().unwrap_or("").to_string();
                let name = match g("kind").as_str() { "session" => "5 hours".into(), "weekly_all" => "Week".into(), _ => if g("model").is_empty() { g("label") } else { g("model") } };
                let reset = g("reset").split(" (").next().unwrap_or("").to_string();
                Meter { name, reset, pct: r["percent"].as_f64().unwrap_or(0.).clamp(0., 100.) as f32 }
            }).collect();
            let got = !rows.is_empty();
            let wait = if got { 60 } else if u["_rateLimited"].as_bool() == Some(true) { u["retryAfterSeconds"].as_u64().unwrap_or(20).clamp(10, 120) } else { 15 };
            if this.update(cx, |t, cx| if got { t.meters = rows; cx.notify(); }).is_err() { break; }
            cx.background_executor().timer(Duration::from_secs(wait)).await;
        }).detach();
    }

    fn event(&mut self, ch: &str, a: Vec<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let st = |i: usize| a.get(i).and_then(|x| x.as_str()).unwrap_or("").to_string();
        match ch {
            "terminal-data" => if let (Some(o), Some(d)) = (self.open.get(&st(0)), a.get(1).and_then(|d| d.as_str())) { o.term.update(cx, |t, cx| t.feed(d, cx)); },
            "cli-busy-state" => { if a.get(1).is_some_and(crate::util::truthy) { self.busy.insert(st(0)); self.attention.remove(&st(0)); } else { self.busy.remove(&st(0)); } cx.notify(); }
            "terminal-notification" => {
                match st(2).as_str() { "attention" => { self.attention.insert(st(0)); } "idle" => { self.busy.remove(&st(0)); } _ => {} }
                cx.notify();
            }
            "session-detected" | "session-forked" => self.rekey(&st(0), &st(1), window, cx),
            "process-exited" => {
                let (id, code) = (st(0), a.get(1).and_then(|c| c.as_i64()).unwrap_or(0));
                let by_you = a.get(3).is_some_and(crate::util::truthy);
                self.live.remove(&id); self.busy.remove(&id); self.attention.remove(&id);
                if let Some(o) = self.open.get_mut(&id) {
                    o.closed = Some(if by_you || code == 0 { String::new() } else { format!("It stopped with code {code}.") });
                    o.term.update(cx, |t, cx| { t.closed = true; cx.notify(); });
                }
                self.load(cx);
                cx.notify();
            }
            "mcp-open-diff" => if let Some(o) = self.open.get(&st(0)) {
                let d = a.get(2).cloned().unwrap_or(Value::Null);
                o.files.clone().update(cx, |f, cx| f.propose(st(1), &d, cx));
                self.modes.insert(st(0), Mode::Code);
                self.attention.insert(st(0));
                cx.notify();
            },
            "mcp-close-tab" => if let Some(o) = self.open.get(&st(0)) { o.files.clone().update(cx, |f, cx| f.withdraw(Some(&st(1)), cx)); },
            "mcp-close-all-diffs" => if let Some(o) = self.open.get(&st(0)) { o.files.clone().update(cx, |f, cx| f.withdraw(None, cx)); },
            "updater-event" => {
                let d = a.get(1).cloned().unwrap_or(Value::Null);
                let v = d["version"].clone();
                match st(0).as_str() {
                    "update-available" => self.update = json!({ "state": "loading", "percent": 0, "version": v }),
                    "download-progress" => self.update["percent"] = d["percent"].clone(),
                    "update-downloaded" => self.update = json!({ "state": "ready", "version": v }),
                    "update-not-available" => self.update = json!({ "state": "none" }),
                    "error" => self.update = json!({ "state": "error" }),
                    _ => {}
                }
                if let Some(p) = &self.page { let u = self.update.clone(); p.0.update(cx, |p, cx| { p.update = u; cx.notify(); }); }
                cx.notify();
            }
            "projects-changed" => self.load(cx),
            "rl-shutdown-state" => { self.power = a.into_iter().next().unwrap_or(Value::Null); cx.notify(); }
            "app-quit" => window.remove_window(),
            _ => {}
        }
    }
    fn rekey(&mut self, old: &str, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut o) = self.open.remove(old) else { return };
        o.sess.id = new.into();
        o.files.update(cx, |f, _| f.rekey(new.into()));
        o.term.update(cx, |t, cx| { t.id = new.into(); t.attach(cx); });
        o.chat = cx.new(|cx| ChatView::new(new.into(), cx));
        o._subs.push(cx.subscribe_in(&o.chat, window, Self::on_chat));
        self.open.insert(new.into(), o);
        for p in self.pending.iter_mut().filter(|p| p.id == old) { p.id = new.into(); }
        for set in [&mut self.live, &mut self.busy, &mut self.attention] { if set.remove(old) { set.insert(new.into()); } }
        if let Some(v) = self.order.remove(old) { self.order.insert(new.into(), v); }
        if let Some(v) = self.modes.remove(old) { self.modes.insert(new.into(), v); }
        if let Some(v) = self.files.remove(old) { self.files.insert(new.into(), v); }
        if self.active.as_deref() == Some(old) { self.active = Some(new.into()); }
        if let Some(v) = self.seen.as_mut().filter(|v| v.0 == old) { v.0 = new.into(); }
        self.load(cx);
        cx.notify();
    }

    fn tick(&mut self, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        // loading: is the program itself on screen yet?
        let mut redraw = false;
        for o in self.open.values_mut().filter(|o| !o.up) {
            let t = o.term.read(cx);
            let rows = if t.got_output { t.screen() } else { vec![] };
            let has = rows.iter().any(|r| !r.trim().is_empty());
            if has && o.text_at.is_none() { o.text_at = Some(Instant::now()); }
            // text that stays without an input box (an error, a login message) is there to be read
            let settled = o.text_at.is_some_and(|t| t.elapsed() > Duration::from_secs(if o.sess.shell { 0 } else { 4 }));
            if o.closed.is_some() || (has && (screen_state(&rows) != Screen::Starting || settled)) {
                o.up = true; redraw = true;
                let all = o.started.elapsed().as_millis();
                log::info!("[launch] {} on screen after {all} ms (first text after {} ms)", o.sess.id, all - o.text_at.map_or(0, |t| t.elapsed().as_millis()));
            }
        }
        if self.own_mode() == Mode::Terminal {
            let typing = !self.composer.read(cx).value().trim().is_empty();
            if let Some(o) = self.active.as_ref().and_then(|a| self.open.get_mut(a)).filter(|o| !o.sess.shell && o.early != Early::Skip) {
                let up = o.up || o.closed.is_some();
                let asking = up && screen_state(&o.term.read(cx).screen()) == Screen::Asking;
                let next = o.early.next(up, asking, !o.chat.read(cx).thread.items.is_empty(), typing);
                if next != o.early {
                    let shown = o.early == Early::Shown;
                    o.early = next; redraw = true;
                    if next == Early::Shown { log::info!("[launch] {} chat shown after {} ms", o.sess.id, o.started.elapsed().as_millis()); }
                    if shown || next == Early::Shown { self.focus_input(window, cx); }
                }
            }
        }
        if let Some((_, at)) = &self.toast { if at.elapsed() > Duration::from_millis(2600) { self.toast = None; redraw = true; } }
        if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)).filter(|o| o.closed.is_none() && o.sess.runtime == "claude") { o.card.update(cx, |c, cx| c.refresh(window, cx)); }
        if n % 5 == 0 {
            if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) {
                let working = self.busy.contains(&o.sess.id);
                o.chat.update(cx, |c, cx| { if c.working != working { c.working = working; cx.notify(); } c.poll(cx); if n % 20 == 0 { c.poll_agents(cx); } });
            }
        }
        if self.page.is_none() && self.mode() == Mode::Code { if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) { o.files.clone().update(cx, |f, cx| if n % 20 == 0 || f.empty() { f.refresh(window, cx) }); } }
        if n % if self.live.is_empty() { 300 } else { 30 } == 0 { self.poll_live(cx); }
        if n % 300 == 0 { redraw = true; } // "5m" ages
        if redraw { cx.notify(); }
    }

    // ---------------------------------------------------------------- sessions
    fn find(&self, id: &str) -> Option<Sess> {
        self.folders.iter().flat_map(|f| f.1.iter()).chain(self.pending.iter()).find(|s| s.id == id).cloned().or_else(|| self.open.get(id).map(|o| o.sess.clone()))
    }
    fn state_of(&self, id: &str) -> State {
        if self.attention.contains(id) { State::Needs } else if self.busy.contains(id) { State::Working } else if self.live.contains(id) { State::Live } else { State::Idle }
    }
    fn say(&mut self, t: impl Into<SharedString>, cx: &mut Context<Self>) { self.toast = Some((t.into(), Instant::now())); cx.notify(); }
    fn mode(&self) -> Mode {
        if self.active.as_ref().and_then(|a| self.open.get(a)).is_some_and(|o| o.early == Early::Shown) { return Mode::Chat; }
        self.own_mode()
    }
    fn own_mode(&self) -> Mode { self.active.as_ref().and_then(|a| self.modes.get(a)).copied().unwrap_or(self.mode) }

    fn show(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.as_deref() != Some(id) {
            if let Some(old) = self.active.take() { self.drafts.insert(old, self.composer.read(cx).value().to_string()); }
            let draft = self.drafts.remove(id).unwrap_or_default();
            let name = self.find(id).map(|s| agent_label(&s.runtime)).unwrap_or("Claude");
            self.composer.update(cx, |c, cx| { c.set_value(draft, window, cx); c.set_placeholder(format!("Message {name}"), window, cx); });
            self.active = Some(id.into());
            (self.plus, self.kit) = (false, None);
        }
        self.attention.remove(id);
        self.focus_input(window, cx);
        cx.notify();
    }
    fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) else { return };
        if matches!(self.mode(), Mode::Chat | Mode::Code) && !o.sess.shell { self.composer.update(cx, |c, cx| c.focus(window, cx)); } else { let f = o.term.read(cx).focus.clone(); window.focus(&f, cx); }
    }
    fn mount(&mut self, sess: Sess, window: &mut Window, cx: &mut Context<Self>) {
        let term = cx.new(|cx| TermView::new(sess.id.clone(), cx));
        let chat = cx.new(|cx| ChatView::new(sess.id.clone(), cx));
        let card = cx.new(|cx| Card::new(term.clone(), window, cx));
        let files = cx.new(|cx| Files::new(sess.id.clone(), sess.dir.clone(), window, cx));
        let subs = vec![cx.subscribe_in(&files, window, |t, _, e: &FilesEvent, window, cx| match e {
            FilesEvent::Say(s) => t.say(s.clone(), cx),
            FilesEvent::Ask(q) => { let old = t.composer.read(cx).value().trim_end().to_string(); t.put(if old.is_empty() { q.clone() } else { format!("{old}\n\n{q}") }, window, cx); }
        }), cx.subscribe_in(&card, window, |t, card, _: &Moved, window, cx| {
            // closed: back to where you type
            if card.read(cx).panel.is_none() && card.read(cx).focus.contains_focused(window, cx) { t.composer.update(cx, |c, cx| c.focus(window, cx)); }
            cx.notify();
        }), cx.subscribe_in(&chat, window, Self::on_chat), cx.subscribe_in(&term, window, |t, _, e: &TermEvent, window, cx| match e { TermEvent::Pasted => t.saw_picture(cx), TermEvent::Act(d, p) => t.path_do(*d, p.clone(), window, cx), TermEvent::Link(l) => if let Some(n) = picture_no(l) { t.show_picture(n, cx) } else if l.starts_with("http") { ask(cx, "open-external", vec![json!(l)]).detach() } else { t.open_path(l.clone(), window, cx) } })];
        self.open.insert(sess.id.clone(), Open { sess, term, chat, card, files, started: Instant::now(), up: false, early: Early::Not, text_at: None, closed: None, pics: (0, vec![]), _subs: subs });
    }
    fn on_chat(&mut self, _: &Entity<ChatView>, e: &ChatEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e { ChatEvent::Open(p) => self.open_path(p.clone(), window, cx), ChatEvent::Act(d, p) => self.path_do(*d, p.clone(), window, cx), ChatEvent::Zoom(i) => { self.zoom = Some(i.clone().into()); cx.notify(); } }
    }
    /// The whole path of one seen in the open session, and its line.
    fn full(&self, p: &str) -> (String, Option<u32>) {
        let (p, line) = split_line(p);
        let base = self.active.as_ref().and_then(|a| self.open.get(a)).map(|o| o.sess.dir.clone()).unwrap_or_default();
        (if std::path::Path::new(&p).is_absolute() { p } else { std::path::Path::new(&base).join(p).to_string_lossy().into_owned() }, line)
    }
    fn path_do(&mut self, d: PathDo, p: String, window: &mut Window, cx: &mut Context<Self>) {
        let web = p.starts_with("http");
        let full = if web { p.clone() } else { self.full(&p).0 };
        match d {
            PathDo::Open if web => ask(cx, "open-external", vec![json!(p)]).detach(),
            PathDo::Open => self.open_path(p, window, cx),
            PathDo::Folder if !std::path::Path::new(&full).exists() => self.say("That file is not there any more", cx),
            PathDo::Folder => ask(cx, "cl-reveal", vec![json!(full)]).detach(),
            PathDo::Copy => { cx.write_to_clipboard(ClipboardItem::new_string(full)); self.say(if web { "Link copied" } else { "Path copied" }, cx); }
        }
    }
    /// A path clicked in the chat or terminal ("src/a.rs:12"): pictures zoom, folders open, files show in the Code view.
    fn open_path(&mut self, p: String, window: &mut Window, cx: &mut Context<Self>) {
        let (path, line) = self.full(&p);
        if super::chat::is_image(&path) && std::path::Path::new(&path).is_file() { self.zoom = Some(std::path::PathBuf::from(path).into()); cx.notify(); return; }
        let file = std::path::Path::new(&path).is_file();
        if !file && !std::path::Path::new(&path).is_dir() { return self.say("That file is not there any more", cx); }
        if !file { ask(cx, "open-path", vec![json!(path)]).detach(); return; }
        let Some(a) = self.active.clone().filter(|_| self.look["fileOpen"] != "app") else { ask(cx, "rl-open-file", vec![json!(path)]).detach(); return };
        let Some(o) = self.open.get(&a) else { return };
        o.files.clone().update(cx, |f, cx| f.show(path, line, window, cx));
        self.modes.insert(a, Mode::Code);
        self.save_prefs(cx);
        cx.notify();
    }

    /// A picture was pasted into the terminal: keep it, so "[Image #N]" can show it before the message is sent.
    fn saw_picture(&mut self, cx: &mut Context<Self>) {
        let (Some(id), job) = (self.active.clone(), ask(cx, "rl-clipboard-image", vec![])) else { return };
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |t, cx| if let (Some(p), Some(o)) = (r.as_str(), t.open.get_mut(&id)) {
            let sent = o.chat.read(cx).thread.pics.keys().max().copied().unwrap_or(0);
            if sent != o.pics.0 { o.pics = (sent, vec![]); }
            o.pics.1.push(p.to_string());
        }); }).detach();
    }
    fn show_picture(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) else { return };
        let known = &o.chat.read(cx).thread.pics;
        let last = known.keys().max().copied().unwrap_or(0);
        self.zoom = match known.get(&n) { Some(i) => Some(i.clone().into()), None => n.checked_sub(last + 1).and_then(|i| o.pics.1.get(i)).map(|p| std::path::PathBuf::from(p).into()) };
        if self.zoom.is_none() { self.say(format!("Image #{n} is not in this chat's saved history"), cx); }
        cx.notify();
    }
    fn open_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = self.find(&id) else { return };
        if self.open.get(&id).is_some_and(|o| o.closed.is_none()) { return self.show(&id, window, cx); }
        self.open.remove(&id);
        self.mount(sess.clone(), window, cx);
        self.show(&id, window, cx);
        self.start(sess, false, Map::new(), cx);
    }
    /// Starts the agent (or continues its chat) with the same defaults as Settings.
    fn start(&mut self, sess: Sess, fresh: bool, extra: Map<String, Value>, cx: &mut Context<Self>) {
        let (id, dir) = (sess.id.clone(), sess.dir.clone());
        let eff = ask(cx, "get-effective-settings", vec![json!(dir)]);
        cx.spawn(async move |this, cx| {
            let mut opts = match eff.await { Value::Object(o) => o, _ => Map::new() };
            opts.insert("runtime".into(), json!(sess.runtime));
            let review = opts.get("reviewEdits").is_some_and(|v| v == "on");
            opts.insert("mcpEmulation".into(), json!(review));
            opts.extend(extra);
            let Ok(job) = this.update(cx, |_, cx| ask(cx, "open-terminal", vec![json!(id), json!(dir), json!(fresh), Value::Object(opts)])) else { return };
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                let Some(o) = t.open.get_mut(&id) else { return };
                if r["ok"].as_bool() == Some(true) { o.term.update(cx, |x, cx| x.attach(cx)); t.live.insert(id.clone()); }
                else {
                    let e = r["error"].as_str().unwrap_or("The agent could not be started.").to_string();
                    o.term.update(cx, |x, cx| { x.closed = true; x.feed(&format!("\r\nError: {e}\r\n"), cx); });
                    o.closed = Some(e);
                }
                cx.notify();
            });
        }).detach();
    }
    fn new_session(&mut self, dir: String, runtime: &str, extra: Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) {
        let sess = Sess { id: uuid::Uuid::new_v4().to_string(), title: "New session".into(), dir, runtime: runtime.into(), modified: now_ms(), ..Default::default() };
        self.pending.push(sess.clone());
        self.mount(sess.clone(), window, cx);
        self.show(&sess.id, window, cx);
        self.start(sess, true, extra, cx);
    }
    fn new_elsewhere(&mut self, _: &mut Window, cx: &mut Context<Self>) { let dir = self.active.as_ref().and_then(|a| self.find(a)).map(|s| s.dir); self.ask_new(dir, cx); }
    fn ask_new(&mut self, dir: Option<String>, cx: &mut Context<Self>) {
        let dir = dir.or_else(|| self.recent().into_iter().next());
        self.fresh = Some(Fresh { dir, agent: "claude".into() });
        let job = ask(cx, "get-harnesses", vec![]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                t.agents = r.as_array().into_iter().flatten().filter(|h| h["enabled"] == true && h["available"] == true).filter_map(|h| Some((h["id"].as_str()?.to_string(), agent_label(h["id"].as_str()?).to_string()))).collect();
                if let Some(f) = t.fresh.as_mut().filter(|f| !t.agents.iter().any(|a| a.0 == f.agent)) { if let Some(a) = t.agents.first() { f.agent = a.0.clone(); } }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn recent(&self) -> Vec<String> {
        let mut v: Vec<(i64, &String)> = self.folders.iter().filter(|f| !f.0.is_empty()).map(|f| (f.1.iter().map(|s| s.modified).max().unwrap_or(0), &f.0)).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.0));
        v.into_iter().map(|x| x.1.clone()).collect()
    }
    fn browse_new(&mut self, cx: &mut Context<Self>) {
        let job = ask(cx, "browse-folder", vec![]);
        cx.spawn(async move |this, cx| {
            let Some(dir) = job.await.as_str().map(String::from) else { return };
            let _ = this.update(cx, |t, cx| { if let Some(f) = t.fresh.as_mut() { f.dir = Some(dir); } cx.notify(); });
        }).detach();
    }
    fn start_fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Fresh { dir: Some(dir), agent }) = self.fresh.take() else { return };
        if !self.folders.iter().any(|f| f.0 == dir) { ask(cx, "add-project", vec![json!(dir)]).detach(); }
        self.new_session(dir, &agent, Map::new(), window, cx);
    }
    fn fresh_window(&self, f: &Fresh, cx: &Context<Self>) -> AnyElement {
        let mut dirs = self.recent();
        dirs.truncate(8);
        if let Some(d) = f.dir.as_ref().filter(|d| !dirs.contains(d)) { dirs.insert(0, d.clone()); }
        let head = |t: &str| div().pt(px(18.)).pb(px(8.)).label(px(16.)).text_color(theme::t4()).child(theme::up(t));
        let big = |id: &'static str, t: &str| div().id(id).h(px(38.)).px(px(16.)).flex().items_center().rounded(px(5.)).cursor_pointer().label(px(16.)).child(theme::up(t));
        div().absolute().inset_0().occlude().bg(hsla(0., 0., 0., 0.6)).flex().items_center().justify_center()
            .child(div().w(px(560.)).p(px(24.)).rounded(px(8.)).bg(theme::plate()).border_1().border_color(theme::line2()).on_mouse_down_out(cx.listener(|t, _, _, cx| { t.fresh = None; cx.notify(); }))
                .child(div().heading(px(28.)).text_color(theme::t1()).child(theme::up("New session")))
                .child(head("Folder"))
                .child(div().id("dirs").max_h(px(290.)).overflow_y_scroll().children(dirs.into_iter().enumerate().map(|(i, d)| {
                    let on = f.dir.as_ref() == Some(&d);
                    div().id(("dir", i)).px(px(12.)).py(px(6.)).rounded(px(5.)).cursor_pointer().when(on, |x| x.bg(theme::plate3())).hover(|s| s.bg(theme::plate2())).flex().items_baseline().gap(px(12.)).child(div().flex_none().text_color(theme::t1()).font_weight(FontWeight::MEDIUM).child(last_seg(&d))).child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(theme::t4()).child(d.clone()))
                        .on_click(cx.listener(move |t, e: &ClickEvent, window, cx| { if let Some(f) = t.fresh.as_mut() { f.dir = Some(d.clone()); } if e.click_count() > 1 { t.start_fresh(window, cx); } cx.notify(); }))
                })))
                .child(div().id("other").mt(px(4.)).px(px(12.)).py(px(6.)).rounded(px(5.)).cursor_pointer().text_color(theme::t3()).hover(|s| s.bg(theme::plate2()).text_color(theme::t1())).child("Another folder…").on_click(cx.listener(|t, _, _, cx| t.browse_new(cx))))
                .children((self.agents.len() > 1).then(|| div().child(head("Agent")).child(div().flex().flex_wrap().gap(px(8.)).children(self.agents.iter().enumerate().map(|(i, (id, name))| {
                    let (on, id) = (*id == f.agent, id.clone());
                    div().id(("agent", i)).h(px(36.)).px(px(12.)).flex().items_center().gap(px(8.)).rounded(px(5.)).cursor_pointer().font_weight(FontWeight::MEDIUM).when(on, |d| d.bg(theme::paper()).text_color(theme::ink())).when(!on, |d| d.bg(theme::plate2()).text_color(theme::t2()).hover(|s| s.bg(theme::plate3())))
                        .child(Self::icon(&format!("agent-{id}"), 15., if on { theme::ink() } else { theme::t2() })).child(name.clone()).on_click(cx.listener(move |t, _, _, cx| { if let Some(f) = t.fresh.as_mut() { f.agent = id.clone(); } cx.notify(); }))
                })))))
                .child(div().pt(px(24.)).flex().justify_end().gap(px(10.)).child(big("fresh-no", "Cancel").bg(theme::plate3()).text_color(theme::t1()).on_click(cx.listener(|t, _, _, cx| { t.fresh = None; cx.notify(); })))
                    .child(big("fresh-yes", "Start").when(f.dir.is_none(), |d| d.opacity(0.4)).bg(theme::paper()).text_color(theme::ink()).on_click(cx.listener(|t, _, window, cx| t.start_fresh(window, cx)))))).into_any_element()
    }

    /// Stops sessions and waits until their processes are gone, then runs `then` (told whether they all stopped).
    fn stop_then(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static) {
        cx.spawn_in(window, async move |this, cx| {
            let mut left = ids.clone();
            for i in 0..100 {
                let Ok(job) = this.update(cx, |_, cx| ask(cx, "get-active-sessions", vec![])) else { return };
                let live = job.await;
                left.retain(|id| live.as_array().is_some_and(|l| l.iter().any(|x| x == id.as_str())));
                if left.is_empty() { break; }
                if i == 0 { for id in &left { let Ok(j) = this.update(cx, |_, cx| ask(cx, "stop-session", vec![json!(id)])) else { return }; j.await; } }
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            let _ = this.update_in(cx, |t, window, cx| {
                for id in ids.iter().filter(|i| !left.contains(i)) { t.live.remove(id); t.busy.remove(id); }
                then(t, left.is_empty(), window, cx);
                cx.notify();
            });
        }).detach();
    }
    fn stop(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_then(vec![id], window, cx, |t, ok, _, cx| if !ok { t.say("It did not stop. Try again", cx); });
    }
    fn restart(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let i = id.clone();
        self.stop_then(vec![id], window, cx, move |t, ok, window, cx| {
            if !ok { return t.say("It did not stop. Try again", cx); }
            if let Some(o) = t.open.get_mut(&i) { o.closed = Some(String::new()); }
            t.open_session(i, window, cx);
        });
    }
    fn delete(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let all = ids.clone();
        self.stop_then(ids, window, cx, move |t, ok, _, cx| {
            if !ok { return t.say("A session did not stop, so nothing was deleted", cx); }
            let job = ask(cx, "cl-trash-sessions", vec![json!(all)]);
            cx.spawn(async move |this, cx| {
                let r = job.await;
                let _ = this.update(cx, |t, cx| {
                    let n = r["trashed"].as_u64().unwrap_or(0);
                    if n == 0 { return t.say("Could not delete", cx); }
                    for id in &all { t.forget(id); }
                    t.load(cx);
                    t.say(if n == 1 { "Session moved to the Recycle Bin".to_string() } else { format!("{n} sessions moved to the Recycle Bin") }, cx);
                });
            }).detach();
        });
    }
    fn forget(&mut self, id: &str) {
        self.open.remove(id); self.modes.remove(id); self.drafts.remove(id); self.files.remove(id);
        self.pending.retain(|p| p.id != id);
        for f in &mut self.folders { f.1.retain(|s| s.id != id); }
        if self.active.as_deref() == Some(id) { self.active = None; }
    }
    fn act(&mut self, ch: &'static str, args: Vec<Value>, cx: &mut Context<Self>) {
        let job = ask(cx, ch, args);
        cx.spawn(async move |this, cx| { job.await; let _ = this.update(cx, |t, cx| t.load(cx)); }).detach();
    }
    fn confirm(&mut self, title: impl Into<String>, text: impl Into<String>, yes: &str, run: impl FnOnce(&mut Relay, &mut Window, &mut Context<Relay>) + 'static, cx: &mut Context<Self>) {
        self.ask = Some(Ask { title: title.into(), text: text.into(), yes: yes.into(), danger: true, run: Some(Box::new(run)) });
        cx.notify();
    }
    fn start_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.find(&id).map(|s| s.title).unwrap_or_default();
        let inp = cx.new(|cx| InputState::new(window, cx).default_value(title));
        self._subs.push(cx.subscribe_in(&inp, window, |t, inp, e: &InputEvent, _, cx| if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            if let Some((id, _)) = t.rename.take() { let v = inp.read(cx).value().trim().to_string(); if !v.is_empty() { t.act("rename-session", vec![json!(id), json!(v)], cx); } cx.notify(); }
        }));
        inp.update(cx, |i, cx| { i.focus(window, cx); });
        self.rename = Some((id, inp));
        cx.notify();
    }

    // ---------------------------------------------------------------- sending a message
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let Some(o) = self.open.get(&id).filter(|o| o.closed.is_none()) else { return };
        let text = self.composer.read(cx).value().to_string();
        let body = text.trim_end_matches('\n').to_string();
        let files = self.files.get(&id).cloned().unwrap_or_default();
        if o.card.read(cx).panel.as_ref().is_some_and(|p| !p.side) || o.up && screen_state(&o.term.read(cx).screen()) == Screen::Asking {
            if body.trim().is_empty() { return send("terminal-input", vec![json!(id), json!("\r")]); }
            return self.say("Finish or close the open panel first", cx);
        }
        if body.trim().is_empty() && files.is_empty() { return send("terminal-input", vec![json!(id), json!("\r")]); }
        self.files.remove(&id);
        self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        let shown = if body.is_empty() { files.iter().map(|f| last_seg(f)).collect::<Vec<_>>().join(", ") } else { body.clone() };
        o.chat.update(cx, |c, cx| c.sent(shown, cx));
        o.term.update(cx, |t, cx| t.scroll_to_bottom(cx));
        cx.spawn_in(window, async move |this, cx| {
            let wait = |ms| cx.background_executor().timer(Duration::from_millis(ms));
            let screen = |cx: &mut AsyncWindowContext| this.read_with(cx, |t, cx| t.open.get(&id).filter(|o| o.closed.is_none()).map(|o| o.term.read(cx).screen())).ok().flatten();
            // ready twice in a row: the screen has settled
            let (mut seen, mut ok) = (0, false);
            for _ in 0..480 {
                let Some(rows) = screen(&mut cx.clone()) else { break };
                if screen_state(&rows) == Screen::Ready { seen += 1; if seen == 2 { ok = true; break; } } else { seen = 0; }
                wait(250).await;
            }
            if !ok {
                let _ = this.update_in(&mut cx.clone(), |t, window, cx| {
                    if let Some(o) = t.open.get(&id) { o.chat.update(cx, |c, cx| c.unsent(cx)); }
                    if t.active.as_ref() == Some(&id) && t.composer.read(cx).value().is_empty() { t.composer.update(cx, |c, cx| c.set_value(text.clone(), window, cx)); }
                    t.say("The message was not sent", cx);
                });
                return;
            }
            let put = |s: String| send("terminal-input", vec![json!(id), json!(s)]);
            // each file goes in as its own paste of its path; line breaks inside a paste don't send
            let paste = |v: &str| format!("\x1b[200~{}\x1b[201~", v.replace("\x1b[201~", "").replace('\n', "\r"));
            let gap = if files.is_empty() { 150 } else { 350 };
            for f in &files { put(paste(f)); wait(gap).await; put(" ".into()); wait(gap).await; }
            if !body.is_empty() { put(if body.contains('\n') { paste(&body) } else { body.clone() }); wait(gap).await; }
            put("\r".into());
            // Enter can be swallowed while a long paste settles: look, and press it again if the text is still there
            let probe: String = squash(body.lines().next().unwrap_or("")).chars().take(24).collect();
            for _ in 0..6 {
                wait(1300).await;
                let Some(rows) = screen(&mut cx.clone()) else { return };
                if screen_state(&rows) != Screen::Ready { continue; }
                let now = typed_text(&rows);
                if now.is_empty() || !((!probe.is_empty() && squash(&now).contains(&probe)) || now.contains("[Pasted text") || now.contains("[Image")) { return; }
                put("\r".into());
            }
        }).detach();
    }
    fn attach(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let l = self.files.entry(id).or_default();
        for p in paths { if l.len() < 12 && !l.contains(&p) { l.push(p); } }
        cx.notify();
    }
    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let job = ask(cx, "cl-pick-files", vec![]);
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |t, cx| t.attach(r.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(), cx)); }).detach();
    }
    // ---------------------------------------------------------------- "/" and "+" menu, model, effort, mode
    fn typed(&mut self, cx: &mut Context<Self>) {
        let v = self.composer.read(cx).value().to_string();
        if v.starts_with('/') && !v.contains(char::is_whitespace) {
            if self.kit.as_ref().is_some_and(|k| k.slash) { self.kit_filter(&v, cx); } else { self.kit_open(true, "", cx); }
        } else if self.kit.as_ref().is_some_and(|k| k.slash) { self.kit = None; }
        cx.notify();
    }
    fn kit_open(&mut self, slash: bool, cat: &'static str, cx: &mut Context<Self>) {
        let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) else { return };
        let (dir, claude) = (o.sess.dir.clone(), o.sess.runtime == "claude");
        let used = o.chat.read(cx).thread.used.clone();
        self.close_drop(cx);
        if !slash { self.kit = Some(Kit { all: vec![], shown: vec![], sel: 0, slash, cat, loading: true, scroll: ScrollHandle::new() }); }
        let plugs = (cat == "plugins").then(|| ask(cx, "rl-plugins", vec![]));
        let jobs = [ask(cx, "rl-cmds", vec![json!(dir)]), ask(cx, "rl-skills", vec![]), ask(cx, "rl-mcps", vec![json!(dir)])];
        cx.spawn(async move |this, cx| {
            let [a, b, c] = jobs;
            let (a, b, c) = (a.await, b.await, c.await);
            let p = match plugs { Some(p) => p.await, None => Value::Null };
            let _ = this.update(cx, |t, cx| {
                let v = t.composer.read(cx).value().to_string();
                if slash && !(v.starts_with('/') && !v.contains(char::is_whitespace)) { return; }
                // closed, or another one opened, while this was loading
                if !slash && !t.kit.as_ref().is_some_and(|k| !k.slash && k.cat == cat) { return; }
                let mut all = kit::entries(&a, &b, &c, &p, &used, slash, claude);
                if !slash { all.retain(|e| e.cat == cat); }
                t.kit = Some(Kit { all, shown: vec![], sel: 0, slash, cat, loading: false, scroll: ScrollHandle::new() });
                let q = if slash { v } else { t.kit_q.read(cx).value().to_string() };
                t.kit_filter(&q, cx);
            });
        }).detach();
    }
    fn kit_filter(&mut self, q: &str, cx: &mut Context<Self>) {
        if let Some(k) = &mut self.kit { k.shown = kit::filter(&k.all, q); k.sel = 0; k.scroll.set_offset(point(px(0.), px(0.))); }
        cx.notify();
    }
    fn open_drop(&mut self, what: &'static str, now: &str, cx: &mut Context<Self>) {
        // the press that closed it is the first half of a click on its own button
        let again = self.drop.is_some_and(|d| d.what == what) || self.gone.as_ref().is_some_and(|(d, at)| d.what == what && at.elapsed() < Duration::from_millis(400));
        self.close_drop(cx);
        self.kit = None;
        if again { self.gone = self.gone.filter(|g| g.1.elapsed() < DROP_OUT); return cx.notify(); }
        self.gone = None;
        self.drops += 1;
        let sel = choice_now(what, now);
        self.drop = Some(Drop { what, n: self.drops, sel, from: sel.unwrap_or(0), moves: 0, picked: false });
        cx.notify();
    }
    fn close_drop(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.drop.take() else { return };
        self.gone = Some((d, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| { cx.background_executor().timer(DROP_OUT).await; let _ = this.update(cx, |_, cx| cx.notify()); }).detach();
    }
    fn point(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        let Some(d) = self.drop.as_mut().filter(|d| d.sel != to && !d.picked) else { return };
        (d.from, d.sel, d.moves) = (d.sel.or(to).unwrap_or(0), to, d.moves + 1);
        cx.notify();
    }
    /// Shows the choice for a moment, closes the menu, then switches.
    fn choose(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(d) = self.drop.as_mut().filter(|d| !d.picked) else { return };
        (d.sel, d.picked) = (Some(i), true);
        let (what, n, id) = (d.what, d.n, self.active.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(170)).await;
            let _ = this.update(cx, |t, cx| {
                if !t.drop.is_some_and(|d| d.n == n) || t.active != id { return; }
                t.close_drop(cx);
                let (v, label, _) = choices_of(what)[i];
                if t.now_of(what, cx).and_then(|now| choice_now(what, &now)) != Some(i) { t.switch(what, v, label, cx); }
            });
        }).detach();
    }
    /// What the button of a menu says.
    fn now_of(&self, what: &'static str, cx: &App) -> Option<String> {
        let id = self.active.clone()?;
        if let Some(p) = self.picked.get(&(id.clone(), what)).filter(|p| p.1.elapsed() < Duration::from_secs(30)) { return Some(p.0.clone()); }
        let t = &self.open.get(&id)?.chat.read(cx).thread;
        match what { "model" => t.model.as_deref().filter(|m| !m.is_empty()).map(model_name), "effort" => t.effort.clone(), "mode" => kit::mode(&self.rows(&id, cx)).map(String::from), _ => None }
    }
    fn set_plus(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.plus == on { return; }
        self.plus = on;
        self.plus_at = (self.plus_at.0 + 1, Instant::now());
        cx.notify();
        // the model, effort and mode buttons come back once the others are gone
        if !on { cx.spawn(async move |this, cx| { cx.background_executor().timer(PLUS_OUT).await; let _ = this.update(cx, |_, cx| cx.notify()); }).detach(); }
    }
    /// One of the "+" buttons.
    fn kit_cat(&mut self, cat: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if cat == "files" { self.kit = None; self.set_plus(false, cx); return self.pick_files(cx); }
        let shut = self.kit_shut.take().is_some_and(|k| k.0 == cat && k.1.elapsed() < Duration::from_millis(500));
        if shut || self.kit.as_ref().is_some_and(|k| k.cat == cat) { self.kit = None; return cx.notify(); }
        let hint = kit::CATS.iter().find(|c| c.0 == cat).map(|c| c.3).unwrap_or("");
        self.kit_q.update(cx, |q, cx| { q.set_placeholder(hint, window, cx); q.set_value("", window, cx); q.focus(window, cx); });
        self.kit_open(false, cat, cx);
        cx.notify();
    }
    fn kit_pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.kit.take().and_then(|k| k.shown.get(i).cloned()) else { return };
        if let kit::Pick::Plugin(p) = &e.pick {
            // its skills, or its commands when it has no skills
            self.kit_cat(if e.sub == kit::ITS_COMMANDS { "commands" } else { "skills" }, window, cx);
            return self.kit_q.update(cx, |q, cx| q.set_value(format!("{p}:"), window, cx));
        }
        self.set_plus(false, cx);
        match e.pick {
            kit::Pick::Plugin(_) => {}
            kit::Pick::File(f) => { if let Some(a) = self.active.clone() { let l = self.files.entry(a).or_default(); if !l.contains(&f) { l.push(f); } } self.composer.update(cx, |c, cx| c.focus(window, cx)); }
            kit::Pick::Command(c) => self.put(format!("/{c} "), window, cx),
            kit::Pick::Text(t) => { let had = self.composer.read(cx).value().to_string(); self.put(format!("{had}{t}"), window, cx); }
        }
        cx.notify();
    }
    fn put(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |c, cx| { c.set_value(text, window, cx); c.focus(window, cx); });
    }
    fn rows(&self, id: &str, cx: &App) -> Vec<String> { self.open.get(id).map(|o| o.term.read(cx).screen()).unwrap_or_default() }
    /// Changes model, effort or mode the way you would: with Claude's own command or key.
    fn switch(&mut self, what: &'static str, v: &'static str, label: &'static str, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let rows = self.rows(&id, cx);
        if kit::status(&rows).is_some() || screen_state(&rows) != Screen::Ready { return self.say("Wait until Claude is done", cx); }
        let ctx = self.open.get(&id).map(|o| o.chat.read(cx).thread.ctx).unwrap_or(0);
        if what == "model" && ctx > 0 {
            // Claude warns about this only in the terminal
            self.ask = Some(Ask { title: format!("Switch to {label}?"), text: format!("Claude re-reads the whole chat ({} tokens) on the new model, without the usual cache discount. On a long chat that uses a lot of credits.", kit::short(ctx)), yes: "Switch".into(), danger: false, run: Some(Box::new(move |t, _, cx| t.switch_now(id, what, v, label, cx))) });
            return;
        }
        self.switch_now(id, what, v, label, cx);
    }
    fn switch_now(&mut self, id: String, what: &'static str, v: &'static str, label: &'static str, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let wait = |ms| cx.background_executor().timer(Duration::from_millis(ms));
            let put = |s: &str| send("terminal-input", vec![json!(id), json!(s)]);
            let rows = |cx: &AsyncApp| this.read_with(cx, |t, cx| t.rows(&id, cx)).unwrap_or_default();
            let mut said = None;
            if what == "mode" {
                let start = kit::mode(&rows(cx)).unwrap_or("Manual");
                for want in [v, start] {
                    for _ in 0..6 { if kit::mode(&rows(cx)).unwrap_or("Manual") == want { break; } put("\x1b[Z"); wait(450).await; }
                    if kit::mode(&rows(cx)).unwrap_or("Manual") == v { break; }
                    said = Some(format!("{label} is not available in this session"));
                }
            } else {
                put("\x15"); wait(150).await; // clear Claude's own input line
                put(&format!("/{what} {v}")); wait(250).await;
                put("\r"); wait(1100).await;
                if what == "model" && rows(cx).iter().any(|r| r.contains("Switch model?")) { put("\r"); wait(900).await; }
            }
            let _ = this.update(cx, |t, cx| {
                if said.is_none() && what != "mode" { t.picked.insert((id.clone(), what), (label.to_string(), Instant::now())); }
                t.say(said.unwrap_or(format!("{}: {label}", what[..1].to_uppercase() + &what[1..])), cx);
            });
        }).detach();
    }
    fn keystroke(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let (in_box, in_search) = (self.composer.read(cx).focus_handle(cx).is_focused(window), self.kit_q.read(cx).focus_handle(cx).is_focused(window));
        if k.key == "escape" && (self.zoom.is_some() || self.ask.is_some() || self.drop.is_some()) { self.zoom = None; self.ask = None; self.close_drop(cx); cx.notify(); cx.stop_propagation(); return; }
        if let Some(d) = self.drop.filter(|d| !d.picked && self.ask.is_none() && self.page.is_none() && (d.what != "context")) {
            let n = choices_of(d.what).len();
            let on = match (k.key.as_str(), d.what) { ("down", "effort") | ("left", "effort") | ("up", "model" | "mode") => Some(false), ("up" | "right", "effort") | ("down", "model" | "mode") => Some(true), _ => None };
            if let Some(on) = on {
                let to = match (d.sel, on) { (None, true) => 0, (None, false) => n - 1, (Some(i), true) => (i + 1) % n, (Some(i), false) => (i + n - 1) % n };
                self.point(Some(to), cx);
                return cx.stop_propagation();
            }
            if k.key == "enter" { if let Some(i) = d.sel { self.choose(i, cx); return cx.stop_propagation(); } }
        }
        if in_box && self.plus && self.kit.is_none() && k.key == "escape" { self.set_plus(false, cx); return cx.stop_propagation(); }
        if (in_box || in_search) && self.kit.as_ref().is_some_and(|k| !k.shown.is_empty() || !k.slash) {
            let Some(kit) = &mut self.kit else { return };
            let n = kit.shown.len();
            match k.key.as_str() {
                "escape" => { self.kit = None; if in_search { self.composer.update(cx, |c, cx| c.focus(window, cx)); } }
                "down" | "up" if n > 0 => { kit.sel = (kit.sel + if k.key == "down" { 1 } else { n - 1 }) % n; kit.scroll.scroll_to_item(kit.sel); }
                "enter" | "tab" if n > 0 && !k.modifiers.shift => {
                    let i = kit.sel;
                    // the whole command is already typed: Enter sends it
                    let done = kit.slash && k.key == "enter" && kit.shown[i].label == self.composer.read(cx).value().trim();
                    if done { self.kit = None; return; }
                    self.kit_pick(i, window, cx);
                }
                _ => return,
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if in_box { self.composer_key(k, window, cx); }
    }
    /// Hands Claude the messages that wait for their turn right now, with Claude Code's own keys for it (Ctrl+X Ctrl+S).
    fn send_now(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        cx.spawn(async move |_, cx| {
            // apart, or they would arrive as pasted text
            send("terminal-input", vec![json!(id), json!("\x18")]);
            cx.background_executor().timer(Duration::from_millis(80)).await;
            send("terminal-input", vec![json!(id), json!("\x13")]);
        }).detach();
    }
    fn can_send_now(&self, cx: &App) -> bool {
        self.active.as_ref().and_then(|a| self.open.get(a)).is_some_and(|o| o.sess.runtime == "claude" && o.closed.is_none() && o.chat.read(cx).waiting() && kit::status(&o.term.read(cx).screen()).is_some())
    }
    fn composer_key(&mut self, e: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let (k, m) = (e.key.as_str(), e.modifiers);
        // Ctrl+X still cuts when text is selected
        if m.control && (k == "x" || k == "enter") && self.can_send_now(cx) {
            let marked = self.composer.update(cx, |c, cx| c.selected_text_range(true, window, cx)).is_some_and(|s| !s.range.is_empty());
            if k == "enter" || !marked { self.send_now(cx); cx.stop_propagation(); return; }
        }
        let empty = self.composer.read(cx).value().is_empty();
        let bytes = match k {
            "escape" => Some("\x1b"),
            "tab" if m.shift => Some("\x1b[Z"),
            "tab" if empty => Some("\t"),
            "up" if empty => Some("\x1b[A"), "down" if empty => Some("\x1b[B"), "left" if empty => Some("\x1b[D"), "right" if empty => Some("\x1b[C"),
            "c" if m.control && empty => Some("\x03"), "o" if m.control => Some("\x0f"), "r" if m.control => Some("\x12"), "t" if m.control => Some("\x14"), "b" if m.control => Some("\x02"),
            _ => None,
        };
        if let Some(b) = bytes { send("terminal-input", vec![json!(id), json!(b)]); cx.stop_propagation(); return; }
        // a copied picture or copied files
        if k == "v" && m.control {
            let Some(item) = cx.read_from_clipboard() else { return };
            if item.text().is_some_and(|t| !t.is_empty()) { return; }
            for en in item.entries() {
                match en {
                    ClipboardEntry::Image(i) => {
                        let job = ask(cx, "cl-save-image", vec![json!(i.bytes()), json!("png")]);
                        cx.spawn(async move |this, cx| { if let Some(p) = job.await.as_str().map(String::from) { let _ = this.update(cx, |t, cx| t.attach(vec![p], cx)); } }).detach();
                        cx.stop_propagation();
                    }
                    ClipboardEntry::ExternalPaths(p) => { self.attach(p.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect(), cx); cx.stop_propagation(); }
                    _ => {}
                }
            }
        }
    }

    // ---------------------------------------------------------------- drawing: sidebar
    fn icon(name: &str, size: f32, c: Hsla) -> Svg { svg().path(SharedString::from(format!("ui/{name}.svg"))).size(px(size)).flex_none().text_color(c) }
    fn square(id: impl Into<ElementId>, icon: &str) -> Stateful<Div> {
        div().id(id).size(px(38.)).flex_none().flex().items_center().justify_center().rounded(px(5.)).bg(theme::plate2()).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(Self::icon(icon, 16., theme::t1()))
    }
    fn mark(&self, id: &str, on: bool) -> AnyElement {
        let st = self.state_of(id);
        let (i, c) = match st { State::Needs => ("dia", theme::paper()), State::Working => ("dia", theme::accent()), State::Live => ("diao", theme::accent()), State::Idle => ("diao", theme::t4()) };
        let c = if on { if st == State::Idle { theme::ink().opacity(0.5) } else { theme::ink() } } else { c };
        let v = Self::icon(i, 12., c);
        if st == State::Working { v.with_animation("blink", Animation::new(Duration::from_millis(1400)).repeat(), |v, t| v.opacity(if t < 0.5 { 1. } else { 0.25 })).into_any_element() } else { v.into_any_element() }
    }
    fn row(&mut self, s: &Sess, cx: &mut Context<Self>) -> AnyElement {
        let (id, me) = (s.id.clone(), cx.entity());
        let on = self.active.as_deref() == Some(&s.id);
        if let Some((_, inp)) = self.rename.as_ref().filter(|r| r.0 == s.id) { return div().px(px(8.)).py(px(3.)).child(Input::new(inp).h(px(32.))).into_any_element(); }
        let sess = s.clone();
        let running = self.live.contains(&s.id);
        // the open session is a light card, as pressed keys are; the rest are plain lines
        let place: Rc<Cell<Bounds<Pixels>>> = Default::default();
        let (me2, sess2, at, id2, pinned) = (me.clone(), s.clone(), place.clone(), id.clone(), s.pinned);
        let back = if on { theme::paper() } else { theme::plate2() };
        let soft = if on { theme::ink().opacity(0.55) } else { theme::t4() };
        let act = |name: &'static str, icon: &'static str| div().id(name).size(px(26.)).flex().items_center().justify_center().rounded(px(4.)).hover(|s| s.bg(hsla(0., 0., 0.5, 0.2))).child(Self::icon(icon, 14., if on { theme::ink() } else { theme::t2() }));
        div().id(SharedString::from(format!("row-{id}"))).group("row").relative().flex().items_center().gap(px(12.)).h(px(34.)).pl(px(14.)).pr(px(8.)).rounded(px(5.)).overflow_hidden().cursor_pointer().text_size(px(15.)).font_weight(FontWeight::MEDIUM)
            .when(on, |d| d.bg(back).child(div().absolute().left_0().right_0().bottom_0().h(px(3.)).bg(hsla(0., 0., 0., 0.22)))).when(!on, |d| d.hover(|s| s.bg(theme::plate2())))
            .child(self.mark(&s.id, on))
            .children((s.runtime != "claude").then(|| div().flex_none().label(px(13.)).text_color(if on { soft } else { theme::t3() }).child(theme::up(agent_label(&s.runtime)))))
            .child(div().flex_1().min_w_0().truncate().text_color(if on { theme::ink() } else if running { theme::t1() } else { theme::t2() }).child(s.title.clone()))
            .child(div().flex_none().label(px(14.)).text_color(soft).child(ago(s.modified)))
            .child(div().absolute().right(px(6.)).top(px(4.)).pl(px(10.)).flex().gap(px(2.)).bg(back).invisible().group_hover("row", |s| s.visible())
                .child(act("pin", if pinned { "pinOn" } else { "pin" }).on_click(cx.listener(move |t, _, _, cx| { cx.stop_propagation(); t.act("toggle-star", vec![json!(id2)], cx) })))
                .child(act("more", "dots").on_click(move |e, window, cx| { cx.stop_propagation(); super::menu::open(session_menu(PopupMenu::default(), &sess2, running, &me2), e.position(), Some(at.get()), window, cx) })))
            .on_click({ let id = id.clone(); cx.listener(move |t, _, window, cx| t.open_session(id.clone(), window, cx)) })
            .row_menu(place, move |m, _, _| session_menu(m, &sess, running, &me)).into_any_element()
    }
    /// Looks through the messages of all sessions, a moment after you stop typing.
    fn find_messages(&mut self, cx: &mut Context<Self>) {
        self.search_no += 1;
        let (n, q) = (self.search_no, self.search.read(cx).value().trim().to_string());
        if q.chars().count() < 3 { self.hits.clear(); return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let Ok(Some(job)) = this.update(cx, |t, cx| (t.search_no == n).then(|| ask(cx, "search", vec![json!("session"), json!(q), json!(false)]))) else { return };
            let r = job.await;
            let _ = this.update(cx, |t, cx| if t.search_no == n { t.hits = r.as_array().into_iter().flatten().filter_map(|x| x["id"].as_str().map(String::from)).collect(); cx.notify(); });
        }).detach();
    }
    fn section(&mut self, key: &str, name: &str, dir: Option<String>, items: Vec<Sess>, cx: &mut Context<Self>) -> AnyElement {
        let q = !self.search.read(cx).value().is_empty();
        let shut = !q && self.closed_secs.contains(key);
        let all = q || dir.is_none() || self.expanded.contains(key);
        let n = items.len();
        let vis: Vec<Sess> = if shut { vec![] } else { items.iter().take(if all { usize::MAX } else { 5 }).cloned().collect() };
        let hidden = if shut { 0 } else { n - vis.len() };
        let (k1, k2) = (key.to_string(), key.to_string());
        let ids: Vec<String> = items.iter().map(|s| s.id.clone()).collect();
        let me = cx.entity();
        let head = div().id(SharedString::from(format!("sec-{key}"))).group("sec").flex().items_center().gap(px(8.)).h(px(28.)).px(px(8.)).cursor_pointer().label(px(14.)).text_color(theme::t3()).hover(|s| s.text_color(theme::t2()))
            .child(Self::icon("chev", 11., theme::t3()).with_transformation(Transformation::rotate(percentage(if shut { 0.75 } else { 0. }))))
            .child(div().flex_1().min_w_0().truncate().child(theme::up(name)))
            .children(dir.clone().map(|d| div().id("add").invisible().group_hover("sec", |s| s.visible()).px(px(4.)).child(Self::icon("plusS", 13., theme::t2()))
                .on_click(cx.listener(move |t, _, window, cx| { cx.stop_propagation(); t.new_session(d.clone(), "claude", Map::new(), window, cx); }))))
            .child(div().text_color(theme::t4()).child(n.to_string()))
            .on_click(cx.listener(move |t, _, _, cx| { if !t.closed_secs.remove(&k1) { t.closed_secs.insert(k1.clone()); } t.save_prefs(cx); cx.notify(); }));
        let head = match dir { Some(d) => head.row_menu(Default::default(), move |m, _, _| folder_menu(m, &d, &ids, &me)).into_any_element(), None => head.into_any_element() };
        let more = hidden > 0 || (!q && self.expanded.contains(key) && n > 5 && !shut);
        div().pt(px(10.)).child(head).children(vis.iter().map(|s| self.row(s, cx)).collect::<Vec<_>>())
            .children(more.then(|| div().id(SharedString::from(format!("more-{key}"))).h(px(28.)).pl(px(32.)).flex().items_center().text_size(px(14.)).text_color(theme::t4()).cursor_pointer().hover(|s| s.text_color(theme::t2()))
                .child(if hidden > 0 { format!("{hidden} more") } else { "Show less".into() })
                .on_click(cx.listener(move |t, _, _, cx| { if !t.expanded.remove(&k2) { t.expanded.insert(k2.clone()); } t.save_prefs(cx); cx.notify(); })))).into_any_element()
    }
    fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.search.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<Sess> = self.folders.iter().flat_map(|f| f.1.iter().cloned()).chain(self.pending.iter().cloned()).collect();
        for s in &rows { self.order.entry(s.id.clone()).or_insert(s.modified); }
        rows.retain(|s| q.is_empty() || format!("{} {}", s.title, last_seg(&s.dir)).to_lowercase().contains(&q) || self.hits.contains(&s.id));
        rows.sort_by_key(|s| std::cmp::Reverse(self.order[&s.id]));
        let mut out = vec![];
        let (needs, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(|s| self.attention.contains(&s.id));
        let (pinned, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|s| s.pinned);
        let needs_first: Vec<String> = needs.iter().chain(&pinned).map(|s| s.id.clone()).collect();
        if !needs.is_empty() { out.push(self.section("_needs", "Needs you", None, needs, cx)); }
        if !pinned.is_empty() { out.push(self.section("_pinned", "Pinned", None, pinned, cx)); }
        let mut dirs: Vec<(String, Vec<Sess>)> = vec![];
        for s in rest { match dirs.iter_mut().find(|d| d.0 == s.dir) { Some(d) => d.1.push(s), None => dirs.push((s.dir.clone(), vec![s])) } }
        self.listed = needs_first.into_iter().chain(dirs.iter().flat_map(|d| d.1.iter().map(|s| s.id.clone()))).collect();
        for (d, ss) in dirs { let n = last_seg(&d); out.push(self.section(&d, &n, Some(d.clone()), ss, cx)); }
        let none = out.is_empty() && self.loaded;
        div().relative().flex_none().w(self.side_w).h_full().flex().flex_col().border_r_1().border_color(theme::line())
            .child(div().p(px(16.)).pb(px(6.)).flex().gap(px(10.))
                .child(div().flex_1().min_w_0().h(px(38.)).pl(px(12.)).flex().items_center().rounded(px(5.)).bg(theme::plate()).border_1().border_color(theme::line()).child(Self::icon("find", 15., theme::t4())).child(div().flex_1().min_w_0().child(Input::new(&self.search).appearance(false).bordered(false))))
                .child(Self::square("projects", "folder").on_click(cx.listener(|t, _, window, cx| t.open_page(Tab::Projects, window, cx))))
                .child(Self::square("gear", "gear").on_click(cx.listener(|t, _, window, cx| t.open_page(Tab::Settings, window, cx))))
                .child(Self::square("new", "plusS").on_click(cx.listener(|t, _, window, cx| t.new_elsewhere(window, cx)))))
            .child(div().id("list").flex_1().min_h_0().overflow_y_scroll().px(px(12.)).pb(px(18.)).children(out)
                .children(none.then(|| div().p(px(12.)).text_color(theme::t3()).child(if q.is_empty() { "No sessions yet. Press + to start one.".to_string() } else { format!("No session matches \"{q}\".") }))))
            .children((self.update["state"] == "ready").then(|| div().id("update-ready").mx(px(16.)).mb(px(12.)).p(px(12.)).rounded(px(6.)).bg(theme::plate2()).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(div().text_color(theme::t1()).child("Update ready")).child(div().text_size(px(14.)).text_color(theme::t3()).child(format!("Click to restart into {}", self.update["version"].as_str().unwrap_or("it"))))
                .on_click(cx.listener(|t, _, _, cx| t.confirm("Restart and update?", "Running sessions stop. You can continue them afterwards.", "Restart", |_, _, cx| ask(cx, "updater-install", vec![]).detach(), cx)))))
            .children((!self.meters.is_empty()).then(|| div().p(px(20.)).pt(px(16.)).border_t_1().border_color(theme::line()).flex().flex_col().gap(px(14.)).children(self.meters.iter().map(|m| {
                let full = m.pct >= 100.;
                div().child(div().flex().items_center().gap(px(8.)).label(px(15.)).text_color(theme::t1()).child(theme::up(&m.name))
                    .child(div().flex_1().min_w_0().truncate().text_color(theme::t4()).children((!m.reset.is_empty()).then(|| theme::up(&format!("Resets {}", m.reset))))).child(format!("{}%", m.pct.round())))
                    .child(div().mt(px(6.)).h(px(6.)).rounded(px(2.)).bg(theme::plate3()).child(div().h_full().rounded(px(2.)).w(relative(m.pct / 100.)).bg(if full { theme::danger() } else { theme::paper() })))
            }))))
            .child(div().id("grip").absolute().top_0().right(px(-4.)).w(px(8.)).h_full().cursor_col_resize().on_mouse_down(MouseButton::Left, cx.listener(|t, _, _, cx| { t.drag = Some(Drag::Side); cx.notify(); })))
    }

    // ---------------------------------------------------------------- drawing: header and session
    fn header(&mut self, s: &Sess, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.state_of(&s.id);
        let (word, col) = match st { State::Needs => ("Needs you", theme::paper()), State::Working => ("Working", theme::accent()), State::Live => ("Running", theme::t3()), State::Idle => ("Not running", theme::t4()) };
        let mode = self.mode();
        // the light behind the chosen tab slides along
        let was = self.swipe.as_ref().and_then(|w| w.from.as_ref().filter(|f| f.0 == s.id).map(|f| (f.1, w.away())));
        let at = mode as u8 as f32 + was.map_or(0., |(m, away)| (m as u8 as f32 - mode as u8 as f32) * away);
        let tab = |m: Mode, name: &'static str, cx: &mut Context<Self>| {
            let on = (m as u8 as f32 - at).abs() < 0.5;
            div().id(name).w(px(92.)).h(px(32.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().label(px(16.)).when(on, |d| d.text_color(theme::ink())).when(!on, |d| d.text_color(theme::t3()).hover(|s| s.text_color(theme::t1())))
                .child(theme::up(name)).on_click(cx.listener(move |t, _, window, cx| {
                    if let Some(a) = t.active.clone() { if let Some(o) = t.open.get_mut(&a) { o.early = Early::Skip; } t.modes.insert(a, m); }
                    t.save_prefs(cx); t.focus_input(window, cx); cx.notify();
                }))
        };
        let thumb = div().absolute().top(px(3.)).left(px(3. + 92. * at)).w(px(92.)).h(px(32.)).rounded(px(4.)).bg(theme::paper());
        let armed = self.power["armed"].as_bool() == Some(true);
        let id = s.id.clone();
        div().flex_none().h(px(90.)).px(px(24.)).flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w_0().child(div().truncate().heading(px(28.)).text_color(theme::t1()).child(theme::up(&s.title)))
                .child(div().pt(px(4.)).flex().gap(px(8.)).label(px(15.)).text_color(theme::t3()).child(theme::up(&last_seg(&s.dir))).child("•").child(div().text_color(col).child(theme::up(word)))))
            .children((!s.shell).then(|| div().relative().flex_none().flex().p(px(3.)).rounded(px(6.)).bg(theme::inset()).border_1().border_color(theme::line()).child(thumb).child(tab(Mode::Chat, "Chat", cx)).child(tab(Mode::Terminal, "Terminal", cx)).child(tab(Mode::Split, "Split", cx)).child(tab(Mode::Code, "Code", cx))))
            .children((st != State::Idle).then(|| Self::square("stop", "stop").on_click(cx.listener(move |t, _, window, cx| {
                let id = id.clone();
                if t.busy.contains(&id) { t.confirm("Stop this session?", "It is still working. You can open the chat again later.", "Stop", move |t, w, cx| t.stop(id, w, cx), cx); } else { t.stop(id, window, cx); }
            }))))
            .child(Self::square("power", "power").when(armed, |d| d.bg(theme::accent())).on_click(cx.listener(move |t, _, _, cx| {
                let job = ask(cx, "rl-shutdown-set", vec![json!(!armed)]);
                cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |t, cx| { if r.is_object() { t.power = r; } cx.notify(); }); }).detach();
                t.say(if armed { "The PC stays on" } else { "The PC shuts down when all sessions finish" }, cx);
            })))
    }
    fn loading(o: &Open) -> impl IntoElement {
        let secs = o.started.elapsed().as_secs();
        div().absolute().inset_0().bg(theme::void()).flex().flex_col().items_center().justify_center().gap(px(6.))
            .child(div().relative().size(px(48.)).mb(px(10.))
                .child(svg().path("ui/diao.svg").absolute().inset_0().size(px(48.)).text_color(theme::accent()).with_animation("turn", Animation::new(Duration::from_millis(1800)).repeat().with_easing(ease_in_out), |v, t| v.with_transformation(Transformation::rotate(percentage(t)))))
                .child(div().absolute().inset_0().flex().items_center().justify_center().child(svg().path("ui/dia.svg").size(px(14.)).text_color(theme::accent()).with_animation("beat", Animation::new(Duration::from_millis(900)).repeat().with_easing(pulsating_between(0.35, 1.)), |v, t| v.opacity(t)))))
            .child(div().max_w(px(440.)).truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::t1()).child(o.sess.title.clone()))
            .child(div().text_size(px(15.)).text_color(theme::t3()).child(if secs < 6 { "Opening" } else { "Still reading the chat. Long ones take longer" }))
    }
    fn pop() -> Div { div().absolute().occlude().rounded(px(6.)).bg(theme::plate2()).border_1().border_color(theme::line2()).p(px(6.)).shadow_lg() }
    /// The menu of a button, over the row of buttons. `out`: it is closing.
    fn choices(&self, m: Drop, out: bool, now: &str, used: u64, raw: &str, cx: &Context<Self>) -> AnyElement {
        let what = m.what;
        let cur = choice_now(what, now);
        let list = choices_of(what);
        let head = |a: &str, b: &str| div().h(px(30.)).px(px(12.)).flex().items_center().justify_between().label(px(13.)).text_color(theme::t4()).child(theme::up(a)).child(div().text_color(theme::accent()).child(theme::up(b)));
        // each one comes in a moment after the one before it
        let step = move |i: usize, d: Div| { let all = 300. + i as f32 * 28.; d.relative().with_animation(SharedString::from(format!("in {} {i}", m.n)), Animation::new(Duration::from_millis(all as u64)), move |d, t| { let t = glide((t * all - i as f32 * 28.) / 300.); d.opacity(t).top(px(6. * (1. - t))) }) };
        let (tall, body): (f32, AnyElement) = match what {
            "context" => {
                let at = kit::compact_at(raw);
                (78., div().child(div().h(px(28.)).px(px(8.)).flex().items_center().label(px(12.)).text_color(theme::t4()).child(theme::up(&format!("{} of {} used", kit::short(used), kit::short(at)))))
                    .child(div().id("compact").h(px(34.)).px(px(8.)).flex().items_center().gap(px(8.)).rounded(px(4.)).cursor_pointer().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::t1()).hover(|s| s.bg(theme::plate3())).child(Self::icon("archive", 14., theme::t3())).child("Compact now").on_click(cx.listener(|t, _, _, cx| {
                        t.close_drop(cx);
                        let Some(id) = t.active.clone() else { return };
                        let rows = t.rows(&id, cx);
                        if kit::status(&rows).is_some() || screen_state(&rows) != Screen::Ready { return t.say("Wait until Claude is done", cx); }
                        send("terminal-input", vec![json!(id), json!("\x15/compact")]);
                        cx.spawn(async move |_, cx| { cx.background_executor().timer(Duration::from_millis(250)).await; send("terminal-input", vec![json!(id), json!("\r")]); }).detach();
                        t.say("Compacting…", cx);
                    }))).into_any_element())
            }
            "effort" => {
                let sel = m.sel.or(cur).unwrap_or(0);
                let full = sel + 1 == list.len();
                let bars = div().id("bars").px(px(12.)).pt(px(6.)).flex().gap(px(5.)).on_hover(cx.listener(move |t, on: &bool, _, cx| if !on { t.point(cur, cx) })).children(list.iter().enumerate().map(|(i, _)| {
                    let c = if m.picked || full { theme::accent() } else if i <= sel { theme::t1() } else { theme::t1().opacity(0.1) };
                    div().id(("bar", i)).flex_1().h(px(32.)).flex().items_end().cursor_pointer().on_hover(cx.listener(move |t, on: &bool, _, cx| if *on { t.point(Some(i), cx) })).on_click(cx.listener(move |t, _, _, cx| t.choose(i, cx)))
                        .child(step(i, div().w_full().h(px(10. + 5. * i as f32 + if i == sel { 2. } else { 0. })).rounded(px(3.)).bg(c)))
                }));
                let names = div().px(px(12.)).pt(px(7.)).flex().gap(px(5.)).label(px(12.)).children(list.iter().enumerate().map(|(i, l)| div().flex_1().min_w_0().flex().justify_center().text_color(if i == sel { theme::t1() } else { theme::t4() }).child(theme::up(l.1))));
                let about = div().mx(px(6.)).mt(px(12.)).mb(px(6.)).px(px(12.)).py(px(9.)).rounded(px(5.)).bg(theme::inset()).child(div().label(px(16.)).text_color(theme::accent()).child(theme::up(list[sel].1))).child(div().text_size(px(13.)).line_height(px(18.)).truncate().text_color(theme::t3()).child(list[sel].2));
                (190., div().child(head("Effort", now)).child(bars).child(names).child(about).into_any_element())
            }
            _ => {
                let (from, to) = (m.from as f32 * CHOICE, m.sel.unwrap_or(m.from) as f32 * CHOICE);
                let bar = m.sel.map(|_| div().absolute().left_0().right_0().h(px(CHOICE - 2.)).rounded(px(5.)).bg(if m.picked { theme::accent().opacity(0.14) } else { theme::plate3() }).child(div().absolute().left_0().top(px(10.)).bottom(px(10.)).w(px(3.)).rounded(px(2.)).bg(theme::accent()))
                    .with_animation(SharedString::from(format!("glide {} {}", m.n, m.moves)), Animation::new(Duration::from_millis(220)), move |d, t| d.top(px(from + (to - from) * glide(t)))));
                let items = list.iter().enumerate().map(|(i, &(_, label, about))| {
                    let (on, hot) = (cur == Some(i), m.sel == Some(i));
                    let mark = svg().path(if on || m.picked && hot { "ui/dia.svg" } else { "ui/diao.svg" }).size(px(12.)).flex_none().text_color(if on || hot { theme::accent() } else { theme::t4() });
                    div().id(("choice", i)).h(px(CHOICE - 2.)).cursor_pointer().on_hover(cx.listener(move |t, on: &bool, _, cx| if *on { t.point(Some(i), cx) })).on_click(cx.listener(move |t, _, _, cx| t.choose(i, cx)))
                        .child(step(i, div().size_full().px(px(12.)).flex().items_center().gap(px(12.))
                            .child(if hot { mark.with_animation(SharedString::from(format!("spin {}", m.moves)), Animation::new(Duration::from_millis(250)), |v, t| v.with_transformation(Transformation::rotate(percentage(0.25 * glide(t))))).into_any_element() } else { mark.into_any_element() })
                            .child(div().flex_1().min_w_0().child(div().label(px(17.)).text_color(theme::t1()).child(theme::up(label))).child(div().text_size(px(13.)).line_height(px(18.)).truncate().text_color(theme::t3()).child(about)))
                            .children(on.then(|| div().flex_none().px(px(7.)).h(px(20.)).flex().items_center().rounded(px(3.)).bg(theme::accent()).label(px(12.)).text_color(theme::ink()).child(theme::up("Now"))))))
                });
                (44. + CHOICE * list.len() as f32, div().child(head(if what == "model" { "Model" } else { "Mode" }, now)).child(div().relative().flex().flex_col().gap(px(2.)).children(bar).children(items)).into_any_element())
            }
        };
        // it unfolds upwards from the button
        let card = div().absolute().occlude().overflow_hidden().flex().flex_col().justify_end().rounded(px(8.)).bg(theme::plate2()).border_1().border_color(theme::line2()).shadow_lg()
            .map(|d| if what == "context" { d.right_0().w_full().min_w(px(176.)) } else { d.left_0().w_full().min_w(px(300.)) })
            .child(div().flex_none().p(px(if what == "context" { 5. } else { 6. })).child(body))
            .when(!out, |d| d.on_mouse_down_out(cx.listener(|t, _, _, cx| t.close_drop(cx))));
        let life = if out { Animation::new(DROP_OUT) } else { Animation::new(Duration::from_millis(320)) };
        deferred(div().absolute().left_0().right_0().bottom(relative(1.)).child(card.with_animation(SharedString::from(format!("drop {} {out}", m.n)), life, move |d, t| {
            let t = glide(t);
            if out { d.opacity(1. - t).bottom(px(10. - 6. * t)).max_h(px(tall * (1. - 0.3 * t) + 14.)) }
            else { let d = d.opacity((t * 1.4).min(1.)).bottom(px(10. * t)); if t < 1. { d.max_h(px((tall + 14.) * t)) } else { d } }
        }))).with_priority(2).into_any_element()
    }
    fn kit_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let k = self.kit.as_ref()?;
        if k.slash && k.shown.is_empty() { return None; }
        let mut group = "";
        let rows: Vec<_> = k.shown.iter().enumerate().map(|(i, e)| {
            let head = (e.group != group).then(|| div().px(px(10.)).pt(px(8.)).pb(px(3.)).label(px(14.)).text_color(theme::t4()).child(theme::up(e.group)));
            group = e.group;
            div().children(head).child(div().id(("kit", i)).px(px(10.)).py(px(5.)).rounded(px(4.)).cursor_pointer().when(i == k.sel, |d| d.bg(theme::plate3())).hover(|s| s.bg(theme::plate3())).flex().items_baseline().gap(px(12.))
                .child(div().flex_none().max_w(relative(0.5)).truncate().text_color(theme::t1()).font_weight(FontWeight::MEDIUM).child(e.label.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(theme::t3()).child(e.sub.lines().next().unwrap_or("").to_string()))
                .on_click(cx.listener(move |t, _, window, cx| t.kit_pick(i, window, cx))))
        }).collect();
        let none = rows.is_empty();
        Some(deferred(Self::pop().bottom(relative(1.)).mb(px(8.)).left(px(-1.)).right(px(-1.)).flex().flex_col()
            .children((!k.slash).then(|| div().h(px(38.)).mb(px(4.)).px(px(4.)).flex().items_center().border_b_1().border_color(theme::line()).child(div().flex_1().child(Input::new(&self.kit_q).appearance(false).bordered(false)))))
            .child(div().id("kit-list").max_h(px(340.)).overflow_y_scroll().track_scroll(&k.scroll).children(rows))
            .children(none.then(|| div().p(px(10.)).text_color(theme::t3()).child(if k.loading { "Loading…" } else if !k.all.is_empty() { "Nothing matches" } else { match k.cat { "agents" => "No agents yet. Add one in Settings, under Commands.", "artifacts" => "Files Claude makes or edits here, and pages it publishes, show up here.", _ => "Nothing here yet" } })))
            .on_mouse_down_out(cx.listener(|t, _, _, cx| if t.kit.as_ref().is_some_and(|k| !k.slash) { t.kit_shut = t.kit.take().map(|k| (k.cat, Instant::now())); cx.notify(); }))
            .with_animation(SharedString::from(format!("kit {}", k.cat)), Animation::new(Duration::from_millis(160)), |d, t| { let t = glide(t); d.opacity(t).mb(px(2. + 6. * t)) })).with_priority(1).into_any_element())
    }
    fn composer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.active.clone().unwrap_or_default();
        let files = self.files.get(&id).cloned().unwrap_or_default();
        let ready = !self.composer.read(cx).value().trim().is_empty() || !files.is_empty();
        let chat = self.open.get(&id).map(|o| { let c = o.chat.read(cx); (c.thread.model.clone(), c.thread.effort.clone()) });
        let rows = self.rows(&id, cx);
        let status = kit::status(&rows);
        self.picked.retain(|_, v| v.1.elapsed() < Duration::from_secs(30));
        let just = |w: &'static str| self.picked.get(&(id.clone(), w)).map(|v| v.0.clone());
        let raw = chat.as_ref().and_then(|c| c.0.clone()).unwrap_or_default();
        let model = just("model").or((!raw.is_empty()).then(|| model_name(&raw)));
        let effort = just("effort").or(chat.as_ref().and_then(|c| c.1.clone()));
        let used = self.open.get(&id).map(|o| o.chat.read(cx).thread.ctx).unwrap_or(0);
        let claude = self.open.get(&id).is_some_and(|o| o.sess.runtime == "claude");
        let pct = (used * 100 / kit::compact_at(&raw)).min(100);
        let vals = [("model", "Model", model), ("effort", "Effort", effort), ("mode", "Mode", kit::mode(&rows).map(String::from)), ("context", "Context", (used > 0).then(|| format!("{pct}%")))];
        // a narrow chat keeps the values and drops the names
        let narrow = (self.win_w - self.side_w) * if self.mode() == Mode::Split { self.chat_w } else { 1. } < px(640.);
        let (shown, out) = match (self.drop, self.gone) { (Some(d), _) => (Some(d), false), (_, Some((d, at))) if at.elapsed() < DROP_OUT => (Some(d), true), _ => (None, false) };
        let (mut open_list, mut ctx_list, mut ctx_pill) = (None, None, None);
        let mut pills: Vec<AnyElement> = vec![];
        let (opening, turn) = (self.plus, self.plus_at.0);
        // beside the "+" buttons there is only room for the values
        let room = (self.win_w - self.side_w) * if matches!(self.mode(), Mode::Split | Mode::Code) { self.chat_w } else { 1. };
        let (tight, bare) = (opening && room < px(1480.), room < px(1240.));
        for (k, name, v) in vals.into_iter().filter(|_| claude).filter_map(|(k, name, v)| v.map(|v| (k, name, v))) {
            let on = self.drop.is_some_and(|d| d.what == k);
            // Claude writes "opus-5-6" and "medium"; the menu's own spelling where it is the same thing
            let v = match choice_now(k, &v) { Some(i) if k != "model" || choices_of(k)[i].1.eq_ignore_ascii_case(&v) => choices_of(k)[i].1.to_string(), _ => { let mut c = v.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } };
            if let Some(d) = shown.filter(|d| d.what == k) { let l = Some(self.choices(d, out, &v, used, &raw, cx)); if k == "context" { ctx_list = l } else { open_list = l } }
            let warn = if pct >= 90 { theme::danger() } else { rgb(0xffb648).into() };
            let ctx = k == "context";
            let c = if on { theme::ink() } else if ctx && pct >= 70 { warn } else { theme::t1() };
            let now = v.clone();
            let pill = div().id(k).relative().h(px(34.)).px(px(12.)).flex_none().flex().items_center().gap(px(7.)).rounded(px(5.)).cursor_pointer().label(px(15.)).active(|s| s.top(px(1.)))
                .map(|d| if on { d.bg(theme::paper()) } else { d.bg(theme::plate2()).hover(|s| s.bg(theme::plate3())) })
                .children((!narrow).then(|| { let (hide, still) = (tight && !ctx, self.plus_at.1.elapsed() > Duration::from_millis(400)); div().flex_none().whitespace_nowrap().overflow_hidden().mr(px(if hide { -7. } else { 0. })).text_color(if on { theme::ink().opacity(0.55) } else { theme::t4() }).child(theme::up(name))
                    .with_animation(SharedString::from(format!("name {k} {hide}")), Animation::new(Duration::from_millis(280)), move |d, t| { let t = if still { 1. } else { glide(t) }; let t = if hide { 1. - t } else { t }; let d = d.opacity(t); if t < 1. { d.max_w(px(70. * t)) } else { d } }) }))
                // a new value rolls up into place
                .child(div().relative().text_color(c).child(theme::up(&v)).with_animation(SharedString::from(format!("roll {k} {v}")), Animation::new(Duration::from_millis(420)), |d, t| { let t = glide(t); d.opacity(t).top(px(11. * (1. - t))) }))
                .children(ctx.then(|| div().absolute().left(px(10.)).right(px(10.)).bottom(px(3.)).h(px(2.)).rounded(px(1.)).bg(if on { theme::ink().opacity(0.15) } else { theme::t1().opacity(0.08) }).child(div().h_full().rounded(px(1.)).w(relative(pct as f32 / 100.)).bg(if pct >= 70 { warn } else if on { theme::ink() } else { theme::accent() }))))
                // the tip that ties the open menu to its button
                .children((on && !ctx).then(|| deferred(div().absolute().left_0().right_0().top(px(-18.)).flex().justify_center().child(Self::icon("dia", 16., theme::plate2()).with_animation("tip", Animation::new(Duration::from_millis(320)), |v, t| v.opacity(if t < 0.4 { 0. } else { 1. })))).with_priority(3)))
                .on_click(cx.listener(move |t, _, _, cx| t.open_drop(k, &now, cx))).into_any_element();
            if ctx { ctx_pill = Some(pill) } else { pills.push(pill) }
        }
        let cats: Vec<AnyElement> = if !opening && self.plus_at.1.elapsed() >= PLUS_OUT { vec![] } else { kit::CATS.iter().enumerate().map(|(i, &(id, icon, name, _))| {
            let on = self.kit.as_ref().is_some_and(|k| k.cat == id);
            // each one unfolds from the left, a moment after the one before it
            let (delay, all) = if opening { (i as f32 * 30., 430.) } else { (0., PLUS_OUT.as_millis() as f32) };
            div().relative().flex_none().flex().overflow_hidden().whitespace_nowrap().child(div().id(id).flex_none().h(px(34.)).px(px(if narrow { 9. } else { 11. })).flex().items_center().gap(px(7.)).rounded(px(5.)).bg(if on { theme::plate3() } else { theme::inset() }).border_1().border_color(if on { theme::accent().opacity(0.5) } else { theme::line() }).cursor_pointer().hover(|s| s.bg(theme::plate3())).label(px(15.)).text_color(if on { theme::t1() } else { theme::t2() })
                .children((!bare).then(|| Self::icon(icon, 14., if on { theme::accent() } else { theme::t3() }))).child(div().flex_none().child(theme::up(name))).on_click(cx.listener(move |t, _, window, cx| t.kit_cat(id, window, cx))))
                .with_animation(SharedString::from(format!("{id} {turn}")), Animation::new(Duration::from_millis(all as u64)), move |d, t| {
                    let t = glide((t * all - delay) / if opening { 280. } else { all });
                    let t = if opening { t } else { 1. - t };
                    let d = d.opacity(t).left(px((t - 1.) * 10.)).mr(px(6. * t));
                    if t < 1. { d.max_w(px(130. * t)) } else { d }
                }).into_any_element()
        }).collect() };
        // over the buttons and exactly as wide as the row of them
        // the "+" buttons push them to the right
        let pills = div().flex().flex_wrap().gap_y(px(6.)).children(cats).child(div().relative().flex().flex_wrap().gap(px(6.)).children(open_list).children(pills));
        let kit = self.kit_menu(cx);
        let starting = self.open.get(&id).is_some_and(|o| !o.up);
        let working = self.busy.contains(&id);
        let sid = id.clone();
        let queued = self.can_send_now(cx);
        let line = status.map(|s| {
            let small = room < px(640.);
            let (what, mut facts) = kit::status_parts(&s, if small && queued { 16 } else if small { 28 } else { 45 });
            if small { facts.truncate(!queued as usize); }
            let letters: Vec<SharedString> = theme::up(&what).chars().map(|c| if c == ' ' { "\u{a0}".into() } else { c.to_string().into() }).collect();
            let n = letters.len() as f32;
            div().h(px(28.)).flex().items_center().gap(px(9.))
                // the mark of the loading screen, small
                .child(div().relative().flex_none().size(px(14.))
                    .child(svg().path("ui/diao.svg").absolute().inset_0().size(px(14.)).text_color(theme::accent()).with_animation("think-turn", Animation::new(Duration::from_millis(1800)).repeat().with_easing(ease_in_out), |v, t| v.with_transformation(Transformation::rotate(percentage(t)))))
                    .child(div().absolute().inset_0().flex().items_center().justify_center().child(svg().path("ui/dia.svg").size(px(5.)).text_color(theme::accent()).with_animation("think-beat", Animation::new(Duration::from_millis(900)).repeat().with_easing(pulsating_between(0.3, 1.)), |v, t| v.opacity(t)))))
                // light runs through the letters
                .child(div().flex().min_w_0().overflow_hidden().whitespace_nowrap().label(px(15.)).with_animation("think-light", Animation::new(Duration::from_millis(1700)).repeat(), move |d, t| {
                    let at = t * (n + 10.) - 5.;
                    d.children(letters.iter().enumerate().map(|(i, l)| { let far = (i as f32 - at) / 2.4; div().flex_none().text_color(theme::t1().opacity(0.42 + 0.58 * (-far * far).exp())).child(l.clone()) }))
                }))
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(8.)).overflow_hidden().whitespace_nowrap().text_size(px(13.)).text_color(theme::t3())
                    .children(facts.into_iter().enumerate().flat_map(|(i, f)| [(i > 0).then(|| div().flex_none().text_color(theme::t4()).child("•")), Some(div().flex_none().when(i == 0, |d| d.text_color(theme::t2())).child(f))]).flatten()))
                .children(queued.then(|| div().id("now").flex_none().px(px(6.)).h(px(22.)).flex().items_center().gap(px(6.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate2())).label(px(13.)).text_color(theme::accent())
                    .child(div().px(px(4.)).h(px(16.)).flex().items_center().rounded(px(3.)).border_1().border_color(theme::line2()).text_color(theme::t2()).label(px(11.)).child(theme::up("Ctrl X"))).child(theme::up("Send now"))
                    .on_click(cx.listener(|t, _, _, cx| t.send_now(cx)))))
                .child(div().id("halt").flex_none().px(px(6.)).h(px(22.)).flex().items_center().gap(px(6.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate2())).label(px(13.)).text_color(theme::t3())
                    .child(div().px(px(4.)).h(px(16.)).flex().items_center().rounded(px(3.)).border_1().border_color(theme::line2()).text_color(theme::t2()).label(px(11.)).child(theme::up("Esc"))).child(theme::up("Stop"))
                    .on_click(move |_, _, _| send("terminal-input", vec![json!(sid), json!("\x1b")])))
        });
        let todos = self.open.get(&id).map(|o| o.chat.read(cx).thread.todos.clone()).unwrap_or_default();
        let done = todos.iter().filter(|t| t.2 == "completed").count();
        let list = (done < todos.len()).then(|| div().id("todos").mb(px(8.)).max_h(px(170.)).overflow_y_scroll().px(px(14.)).py(px(10.)).rounded(px(6.)).bg(theme::plate()).flex().flex_col().gap(px(4.)).text_size(px(15.))
            .child(div().label(px(14.)).text_color(theme::t3()).child(theme::up(&format!("{done} of {} done", todos.len()))))
            .children(todos.iter().map(|t| div().flex().items_center().gap(px(9.)).child(svg().path(match t.2.as_str() { "completed" => "ui/check.svg", "in_progress" => "ui/dia.svg", _ => "ui/diao.svg" }).size(px(11.)).flex_none().text_color(if t.2 == "in_progress" { theme::accent() } else { theme::t4() })).child(div().min_w_0().text_color(match t.2.as_str() { "completed" => theme::t4(), "in_progress" => theme::t1(), _ => theme::t2() }).child(t.1.clone())))));
        div().flex_none().px(px(24.)).pb(px(18.)).pt(px(8.)).children(list).children(line).child(div().relative().rounded(px(6.)).bg(theme::plate()).border_1().border_color(theme::line2()).p(px(10.))
            .children(kit)
            .children((starting || working).then(|| div().absolute().top(px(-1.)).left(px(6.)).right(px(6.)).h(px(2.)).overflow_hidden().child(div().absolute().h_full().w(relative(0.25)).flex()
                // only along the straight part of the edge, and soft at both ends: the corners are round
                .children([(0., 1.), (1., 0.)].map(|(a, b)| div().h_full().flex_1().bg(linear_gradient(90., linear_color_stop(theme::accent().opacity(a), 0.), linear_color_stop(theme::accent().opacity(b), 1.))))).with_animation("run", Animation::new(Duration::from_millis(1300)).repeat().with_easing(ease_in_out), |d, t| d.left(relative(t * 1.25 - 0.25)).opacity((t * std::f32::consts::PI).sin().max(0.))))))
            .children((!files.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).pb(px(8.)).children(files.iter().enumerate().map(|(k, f)| {
                let pic = super::chat::is_image(f);
                div().id(("att", k)).relative().h(px(52.)).rounded(px(5.)).bg(theme::plate2()).flex().items_center().gap(px(8.)).px(px(8.)).cursor_pointer()
                    .map(|d| if pic { d.child(img(std::path::PathBuf::from(f)).h(px(40.)).max_w(px(80.)).rounded(px(3.))) } else { d.child(Self::icon("file", 15., theme::t3())).child(last_seg(f)) })
                    .child(Self::icon("x", 12., theme::t3())).on_click(cx.listener(move |t, _, _, cx| { if let Some(a) = t.active.clone() { if let Some(l) = t.files.get_mut(&a) { if k < l.len() { l.remove(k); } } } cx.notify(); }))
            }))))
            .child(div().child(Textarea::new(&self.composer).appearance(false).bordered(false)))
            .child(div().pt(px(6.)).flex().items_end().gap(px(8.))
                .child(div().id("attach").size(px(34.)).flex_none().flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().map(|d| if opening { d.bg(theme::paper()) } else { d.bg(theme::plate2()).hover(|s| s.bg(theme::plate3())) })
                    // the plus turns into a cross
                    .child(Self::icon("plusS", 14., if opening { theme::ink() } else { theme::t1() }).with_animation(SharedString::from(format!("turn {turn}")), Animation::new(Duration::from_millis(250)), move |v, t| { let t = glide(t); v.with_transformation(Transformation::rotate(percentage(0.125 * if opening { t } else { 1. - t }))) })).on_click(cx.listener(|t, _, window, cx| {
                    t.kit = None;
                    t.close_drop(cx);
                    t.set_plus(!t.plus, cx);
                    t.composer.update(cx, |c, cx| c.focus(window, cx));
                    cx.notify();
                })))
                .child(div().flex_1().min_w_0().child(pills))
                .child(div().relative().flex_none().flex().gap(px(8.)).children(ctx_list).children(ctx_pill).child(div().id("send").w(px(46.)).h(px(34.)).flex_none().flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().bg(if ready { theme::paper() } else { theme::plate2() }).child(Self::icon("send", 16., if ready { theme::ink() } else { theme::t4() })).on_click(cx.listener(|t, _, window, cx| t.submit(window, cx)))))))
    }
    fn asking(id: &str, lines: &[String]) -> impl IntoElement {
        let key = |name: &'static str, bytes: &'static str, main: bool| {
            let id = id.to_string();
            div().id(name).h(px(36.)).px(px(14.)).flex().items_center().rounded(px(5.)).cursor_pointer().label(px(15.)).bg(if main { theme::paper() } else { theme::plate3() }).text_color(if main { theme::ink() } else { theme::t1() }).child(name)
                .on_click(move |_, _, _| send("terminal-input", vec![json!(id), json!(bytes)]))
        };
        div().flex_none().mx(px(24.)).mb(px(18.)).p(px(16.)).rounded(px(6.)).bg(theme::plate()).border_1().border_color(theme::accent().opacity(0.5)).flex().flex_col().gap(px(12.))
            .child(div().label(px(14.)).text_color(theme::accent()).child(theme::up("Needs you")))
            .child(div().id("ask-text").overflow_x_scroll().font_family(theme::MONO).text_size(px(13.)).line_height(px(18.)).whitespace_nowrap().children(lines.iter().map(|l| div().text_color(if l.trim_start().starts_with(['❯', '›']) { theme::t1() } else { theme::t2() }).child(l.clone()))))
            .child(div().flex().gap(px(8.)).child(key("UP", "\x1b[A", false)).child(key("DOWN", "\x1b[B", false)).child(key("ENTER", "\r", true)).child(key("ESC", "\x1b", false)))
    }
    fn session(&mut self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(o) = self.open.get(id) else { return div().into_any_element() };
        let sess = o.sess.clone();
        let mode = if sess.shell { Mode::Terminal } else { self.mode() };
        let (term, chat, files) = (o.term.clone(), o.chat.clone(), o.files.clone());
        let has_text = !chat.read(cx).thread.items.is_empty();
        let cover_term = !o.up && o.closed.is_none();
        let cover = cover_term.then(|| Self::loading(o).into_any_element());
        let ended = o.closed.clone();
        let (card, panel, id2) = (o.card.clone(), o.card.read(cx).panel.as_ref().map(|p| p.side), id.to_string());
        // a question of a shape the cards don't know: its text, with the keys to answer it
        let screen = if o.up && panel.is_none() && !sess.shell { o.term.read(cx).screen() } else { vec![] };
        let asking: Vec<String> = if screen_state(&screen) == Screen::Asking { let l: Vec<String> = screen.into_iter().filter(|l| !l.trim().is_empty()).collect(); l[l.len().saturating_sub(16)..].to_vec() } else { vec![] };
        let head = self.header(&sess, cx).into_any_element();
        let stopped = ended.map(|why| {
            let id = id.to_string();
            div().flex_none().mx(px(24.)).mb(px(18.)).p(px(16.)).rounded(px(6.)).bg(theme::plate()).flex().items_center().gap(px(14.))
                .child(div().flex_1().min_w_0().child(div().heading(px(20.)).text_color(theme::t1()).child(theme::up("This session is stopped"))).child(div().pt(px(4.)).text_color(theme::t3()).child(if why.is_empty() { "The chat is saved. Continue it any time.".to_string() } else { why })))
                .child(div().id("again").flex_none().h(px(38.)).px(px(16.)).flex().items_center().rounded(px(5.)).bg(theme::paper()).cursor_pointer().label(px(16.)).text_color(theme::ink()).child(theme::up("Continue")).on_click(cx.listener(move |t, _, window, cx| t.open_session(id.clone(), window, cx)))).into_any_element()
        });
        let talk = |t: &mut Self, cover: Option<AnyElement>, cx: &mut Context<Self>| {
            let foot = match (stopped, panel) {
                (Some(s), _) => s,
                (None, Some(true)) => div().child(card).child(t.composer(cx)).into_any_element(),
                (None, Some(false)) => card.into_any_element(),
                (None, None) if !asking.is_empty() => Self::asking(&id2, &asking).into_any_element(),
                (None, None) => t.composer(cx).into_any_element(),
            };
            div().size_full().flex().flex_col().child(div().relative().flex_1().min_h_0().child(chat.clone()).children(cover)).child(foot)
        };
        let (side, talks) = mode.panes();
        // while it changes: how far the page, the left part and the chat are still away, and what is on its way out
        let wide = self.win_w - self.side_w;
        let lw = if talks { wide * (1. - self.chat_w) } else { wide };
        let (mut page_x, mut side_x, mut talk_x) = (px(0.), px(0.), px(0.));
        let (mut out_page, mut out_side, mut out_talk) = (None, None, None);
        if let Some((was, dir, away)) = self.swipe.as_ref().and_then(|w| w.from.as_ref().filter(|f| f.0 == id2).map(|f| (f.1, w.dir, w.away()))) {
            let (side0, talks0) = was.panes();
            let gone = away - 1.;
            if !(talks && talks0) && side != side0 {
                page_x = wide * (dir * away);
                out_page = Some(self.leaving(&id2, was, cx).left(wide * (dir * gone)));
            } else if side != side0 {
                // the chat stays; the part next to it changes
                side_x = if side0.is_some() { lw * (dir * away) } else { lw * -away };
                let w = wide * (1. - self.chat_w);
                if let Some(m) = side0 { out_side = Some(self.leaving(&id2, m, cx).w(w).left(if side.is_some() { w * (dir * gone) } else { w * gone })); }
            } else {
                // the terminal stays; the chat comes or goes
                let w = wide * self.chat_w;
                if talks { talk_x = w * away } else { out_talk = Some(self.leaving(&id2, Mode::Chat, cx).w(w).left(wide - w * away).border_l_1().border_color(theme::line())); }
            }
        }
        let cover_talk = !matches!(side, Some(Mode::Terminal)) && !has_text;
        let (cover_side, cover_talk) = if cover_talk { (None, cover) } else if side == Some(Mode::Terminal) { (cover, None) } else { (None, None) };
        let left = side.map(|m| div().relative().h_full().min_w_0().flex_1().overflow_hidden()
            .child(div().relative().left(side_x).size_full().map(|d| if m == Mode::Code { d.child(files) } else { d.child(term) }).children(cover_side)));
        let right = talks.then(|| div().relative().h_full().left(talk_x).map(|d| if side.is_some() { d.flex_none().w(relative(self.chat_w)).border_l_1().border_color(theme::line()) } else { d.flex_1().min_w_0() })
            .child(talk(self, cover_talk, cx))
            .children(side.map(|_| div().id("split-grip").absolute().top_0().left(px(-4.)).w(px(8.)).h_full().cursor_col_resize().on_mouse_down(MouseButton::Left, cx.listener(|t, _, _, cx| { t.drag = Some(Drag::Split); cx.notify(); })))));
        let body = div().relative().left(page_x).size_full().flex().children(left).children(right);
        div().size_full().flex().flex_col().child(head).child(div().relative().flex_1().min_h_0().overflow_hidden().border_t_1().border_color(theme::line()).children(out_page).child(body).children(out_side).children(out_talk)).into_any_element()
    }
    /// A page, or the part of one, that is sliding out: only to look at.
    fn leaving(&self, id: &str, mode: Mode, cx: &App) -> Stateful<Div> {
        let d = div().id("leaving").absolute().top_0().w_full().h_full().bg(theme::void()).flex().overflow_hidden();
        let Some(o) = self.open.get(id) else { return d };
        let (side, talks) = mode.panes();
        let chat = || div().size_full().flex().flex_col().child(div().flex_1().min_h_0().child(o.chat.clone()))
            .child(div().flex_none().px(px(24.)).pb(px(18.)).pt(px(8.)).child(div().h(px(96.)).rounded(px(6.)).bg(theme::plate()).border_1().border_color(theme::line2())));
        let empty = o.chat.read(cx).thread.items.is_empty() && !o.up;
        d.children(side.map(|m| div().h_full().min_w_0().flex_1().map(|d| if m == Mode::Code { d.child(o.files.clone()) } else { d.child(o.term.clone()) })))
            .children((talks && !empty).then(|| div().h_full().map(|d| if side.is_some() { d.flex_none().w(relative(self.chat_w)).border_l_1().border_color(theme::line()) } else { d.flex_1().min_w_0() }).child(chat())))
    }
    /// Notices that another session or view is shown, and moves the slide on.
    fn swiping(&mut self, now: Option<(String, Mode)>, window: &Window, cx: &App) {
        if now != self.seen {
            let from = std::mem::replace(&mut self.seen, now.clone());
            self.swipe = now.filter(|_| !cx.reduce_motion()).map(|n| {
                let at = |id: &str| self.listed.iter().position(|x| x == id);
                let back = from.as_ref().is_some_and(|f| if f.0 == n.0 { (n.1 as u8) < f.1 as u8 } else { at(&n.0).zip(at(&f.0)).is_some_and(|(a, b)| a < b) });
                Swipe { from, dir: if back { -1. } else { 1. }, ran: 0., last: Instant::now() }
            });
            if self.swipe.is_some() { window.request_animation_frame(); }
        } else if let Some(w) = &mut self.swipe {
            if w.step() { window.request_animation_frame(); } else { self.swipe = None; }
        }
    }
    fn overlays(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut v = vec![];
        if let Some((p, _)) = &self.page { v.push(p.clone().into_any_element()); }
        if let Some(f) = &self.fresh { v.push(self.fresh_window(f, cx)); }
        if let Some(a) = &self.ask {
            v.push(div().absolute().inset_0().occlude().bg(hsla(0., 0., 0., 0.6)).flex().items_center().justify_center()
                .child(div().w(px(440.)).p(px(24.)).rounded(px(8.)).bg(theme::plate()).border_1().border_color(theme::line2())
                    .child(div().heading(px(24.)).text_color(theme::t1()).child(theme::up(&a.title))).child(div().pt(px(10.)).text_color(theme::t2()).child(a.text.clone()))
                    .child(div().pt(px(20.)).flex().justify_end().gap(px(10.))
                        .child(div().id("no").h(px(38.)).px(px(16.)).flex().items_center().rounded(px(5.)).bg(theme::plate3()).cursor_pointer().label(px(16.)).text_color(theme::t1()).child(theme::up("Cancel")).on_click(cx.listener(|t, _, _, cx| { t.ask = None; cx.notify(); })))
                        .child(div().id("yes").h(px(38.)).px(px(16.)).flex().items_center().rounded(px(5.)).bg(if a.danger { theme::danger() } else { theme::paper() }).cursor_pointer().label(px(16.)).text_color(if a.danger { theme::t1() } else { theme::ink() }).child(theme::up(&a.yes))
                            .on_click(cx.listener(|t, _, window, cx| { if let Some(f) = t.ask.take().and_then(|mut a| a.run.take()) { f(t, window, cx); } cx.notify(); }))))).into_any_element());
        }
        if let Some(z) = self.zoom.clone() {
            v.push(div().id("zoom").absolute().inset_0().occlude().bg(hsla(0., 0., 0., 0.85)).flex().items_center().justify_center().p(px(40.)).cursor_pointer().child(img(z).max_w_full().max_h_full().object_fit(ObjectFit::Contain))
                .on_click(cx.listener(|t, _, _, cx| { t.zoom = None; cx.notify(); })).into_any_element());
        }
        if let Some(left) = self.power["countdown"].as_u64().or(self.power["secondsLeft"].as_u64()) {
            v.push(div().absolute().bottom(px(30.)).left_0().right_0().flex().justify_center().child(div().occlude().px(px(20.)).h(px(56.)).flex().items_center().gap(px(16.)).rounded(px(6.)).bg(theme::paper()).text_color(theme::ink()).child(format!("All sessions finished. Shutting down in {left}s"))
                .child(div().id("keep").h(px(34.)).px(px(14.)).flex().items_center().rounded(px(5.)).bg(theme::ink()).text_color(theme::t1()).cursor_pointer().label(px(15.)).child(theme::up("Cancel")).on_click(cx.listener(|_, _, _, cx| { ask(cx, "rl-shutdown-set", vec![json!(false)]).detach(); })))).into_any_element());
        }
        if let Some((t, _)) = &self.toast {
            v.push(div().absolute().bottom(px(30.)).left_0().right_0().flex().justify_center().child(div().px(px(18.)).h(px(42.)).flex().items_center().rounded(px(6.)).bg(theme::paper()).text_color(theme::ink()).font_weight(FontWeight::SEMIBOLD).child(t.clone())).into_any_element());
        }
        v
    }
}

fn picture_no(l: &str) -> Option<usize> { l.strip_prefix("[Image #")?.strip_suffix(']')?.parse().ok() }
/// "src/a.rs:12:5" -> ("src/a.rs", 12); the drive in "C:\a" is not a line
fn split_line(p: &str) -> (String, Option<u32>) {
    static AT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(.{2,}?):(\d+)(?::\d+)?$").unwrap());
    match AT.captures(p) { Some(c) => (c[1].to_string(), c[2].parse().ok()), None => (p.to_string(), None) }
}
fn mode_of(s: Option<&str>) -> Option<Mode> { match s? { "chat" => Some(Mode::Chat), "terminal" => Some(Mode::Terminal), "split" => Some(Mode::Split), "code" => Some(Mode::Code), _ => None } }
pub fn agent_label(r: &str) -> &'static str {
    match r { "codex" => "Codex", "gemini" => "Gemini", "opencode" => "OpenCode", "cursor" => "Cursor", "copilot" => "Copilot", "amp" => "Amp", "antigravity" => "Antigravity", "kiro" => "Kiro", _ => "Claude" }
}
/// "claude-opus-5-6[1m]" as people say it: "opus 5.6"
fn model_name(m: &str) -> String {
    let m = m.trim_start_matches("claude-").split('[').next().unwrap_or(m);
    let mut out = String::new();
    for p in m.split('-').filter(|p| !(p.len() == 8 && p.chars().all(|c| c.is_ascii_digit()))) {
        let num = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        if !out.is_empty() { out.push(if num(p) && out.chars().last().is_some_and(|c| c.is_ascii_digit()) { '.' } else { ' ' }); }
        out.push_str(p);
    }
    out
}
type Do = fn(&mut Relay, String, &mut Window, &mut Context<Relay>);
fn item(label: &str, me: &Entity<Relay>, id: &str, f: Do) -> PopupMenuItem {
    let (me, id) = (me.clone(), id.to_string());
    PopupMenuItem::new(label.to_string()).on_click(move |_, window, cx| me.update(cx, |t, cx| f(t, id.clone(), window, cx)))
}
fn session_menu(m: PopupMenu, s: &Sess, running: bool, me: &Entity<Relay>) -> PopupMenu {
    let id = s.id.as_str();
    let mut m = m;
    if running {
        m = m.item(item("Stop session", me, id, |t, id, w, cx| t.stop(id, w, cx))).item(item("Restart session", me, id, |t, id, w, cx| {
            if t.busy.contains(&id) { t.confirm("Restart this session?", "It is still working. What it is doing now will be cut off.", "Restart", move |t, w, cx| t.restart(id, w, cx), cx); } else { t.restart(id, w, cx); }
        }));
    }
    m.separator().item(item("Rename", me, id, |t, id, w, cx| t.start_rename(id, w, cx)))
        .item(item(if s.pinned { "Unpin" } else { "Pin" }, me, id, |t, id, _, cx| t.act("toggle-star", vec![json!(id)], cx)))
        .item(item("Archive", me, id, |t, id, _, cx| { t.act("archive-session", vec![json!(id), json!(1)], cx); t.say("Archived", cx); }))
        .separator().item(item("Open folder location", me, &s.dir, |_, d, _, cx| ask(cx, "open-path", vec![json!(d)]).detach()))
        .item(item("Copy session ID", me, id, |t, id, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(id)); t.say("Session ID copied", cx); }))
        .separator().item(item("Delete session", me, id, |t, id, _, cx| {
            let running = t.live.contains(&id);
            let name = t.find(&id).map(|s| s.title.chars().take(60).collect::<String>()).unwrap_or_default();
            t.confirm("Delete this session?", format!("\"{name}\" goes to the Recycle Bin.{}", if running { " It is still running and will be stopped first." } else { "" }), if running { "Stop and delete" } else { "Delete" }, move |t, w, cx| t.delete(vec![id], w, cx), cx);
        }).danger())
}
fn folder_menu(m: PopupMenu, dir: &str, ids: &[String], me: &Entity<Relay>) -> PopupMenu {
    let (all, me2, name) = (ids.to_vec(), me.clone(), last_seg(dir));
    m.item(item("New Claude session here", me, dir, |t, d, w, cx| t.new_session(d, "claude", Map::new(), w, cx)))
        .item(item("New session with another agent…", me, dir, |t, d, _, cx| t.ask_new(Some(d), cx)))
        .item(item("Open folder location", me, dir, |_, d, _, cx| ask(cx, "open-path", vec![json!(d)]).detach()))
        .separator().item(PopupMenuItem::new("Delete all sessions here").danger().on_click(move |_, _, cx| {
            let all = all.clone();
            me2.update(cx, |t, cx| {
                let run = all.iter().filter(|i| t.live.contains(*i)).count();
                t.confirm(format!("Delete {} session{}?", all.len(), if all.len() == 1 { "" } else { "s" }), format!("Everything in \"{name}\" goes to the Recycle Bin.{}", if run > 0 { format!(" {run} still running will be stopped first.") } else { String::new() }), "Delete all", move |t, w, cx| t.delete(all, w, cx), cx);
            });
        }))
}

impl Render for Relay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.win_w = window.viewport_size().width;
        let id = self.active.clone().filter(|a| self.open.contains_key(a));
        let now = id.clone().map(|i| { let shell = self.open[&i].sess.shell; (i, if shell { Mode::Terminal } else { self.mode() }) });
        self.swiping(now, window, cx);
        // another session: its whole page pushes the old one out
        let (mut main_x, mut old) = (px(0.), None);
        if let Some(w) = self.swipe.as_ref().filter(|w| !w.from.as_ref().is_some_and(|f| Some(&f.0) == id.as_ref())) {
            let wide = self.win_w - self.side_w;
            main_x = wide * (w.dir * w.away());
            old = w.from.as_ref().and_then(|(i, m)| self.open.get(i).map(|o| (i, *m, o))).map(|(i, m, o)| div().absolute().top_0().left(wide * (w.dir * (w.away() - 1.))).size_full().flex().flex_col()
                .child(div().flex_none().h(px(90.)).px(px(24.)).flex().items_center().child(div().min_w_0().child(div().truncate().heading(px(28.)).text_color(theme::t1()).child(theme::up(&o.sess.title))).child(div().pt(px(4.)).label(px(15.)).text_color(theme::t3()).child(theme::up(&last_seg(&o.sess.dir))))))
                .child(div().relative().flex_1().min_h_0().border_t_1().border_color(theme::line()).child(self.leaving(i, m, cx))));
        }
        let main = match id {
            Some(id) => self.session(&id, cx),
            None => {
                let any = !self.folders.iter().all(|f| f.1.is_empty());
                div().size_full().flex().items_center().justify_center().children(self.loaded.then(|| div().child(div().heading(px(54.)).text_color(theme::t1()).child(if any { "PICK A SESSION" } else { "NO SESSIONS YET" }))
                    .child(div().pt(px(10.)).text_color(theme::t3()).child(if any { "Choose one on the left, or start a new one in any folder." } else { "Pick a folder and Claude starts working there." }))
                    .child(div().pt(px(22.)).flex().child(div().id("first").h(px(46.)).px(px(18.)).flex().items_center().gap(px(10.)).rounded(px(5.)).bg(theme::paper()).cursor_pointer().label(px(18.)).text_color(theme::ink()).child(Self::icon("plusS", 14., theme::ink())).child(theme::up("New session"))
                        .on_click(cx.listener(|t, _, window, cx| t.new_elsewhere(window, cx))))))).into_any_element()
            }
        };
        let win = |id: &'static str, icon: &'static str, area: WindowControlArea| div().id(id).w(px(56.)).h_full().flex().items_center().justify_center().window_control_area(area).hover(move |s| s.bg(if icon == "close" { theme::danger() } else { theme::plate2() })).child(Self::icon(icon, 16., theme::t2()));
        div().relative().size_full().flex().flex_col().bg(theme::void()).font_family(theme::body()).text_size(px(16.)).text_color(theme::t2())
            .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, window, cx| {
                let Some(d) = t.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) { t.drag = None; t.save_prefs(cx); return; }
                let w = window.viewport_size().width;
                match d { Drag::Side => t.side_w = e.position.x.clamp(px(240.), px(560.)), Drag::Split => t.chat_w = ((w - e.position.x) / (w - t.side_w)).clamp(0.2, 0.75) }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _, _, cx| if t.drag.take().is_some() { t.save_prefs(cx); }))
            .on_drop(cx.listener(|t, p: &ExternalPaths, _, cx| t.attach(p.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect(), cx)))
            .child(div().flex_none().h(px(44.)).flex().items_center().border_b_1().border_color(theme::line())
                .child(div().id("bar").flex_1().h_full().flex().items_center().gap(px(10.)).pl(px(24.)).window_control_area(WindowControlArea::Drag).child(Self::icon("mark", 20., theme::accent())).child(div().heading(px(20.)).text_color(theme::t1()).child(theme::up("Relay"))))
                .children((!cfg!(target_os = "macos")).then(|| div().h_full().flex().child(win("min", "min", WindowControlArea::Min)).child(win("max", if window.is_maximized() { "restore" } else { "max" }, WindowControlArea::Max)).child(win("close", "close", WindowControlArea::Close)))))
            .child(div().flex_1().min_h_0().flex().child(self.sidebar(cx)).child(div().relative().flex_1().min_w_0().h_full().overflow_hidden().children(old).child(div().relative().left(main_x).size_full().child(main))))
            .children(self.overlays(cx))
            .children(super::menu::layer(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn titles() {
        assert_eq!(clean_title("<command-name>/add-dir</command-name>\n <command-message>add-dir</command-message> <co"), "/add-dir");
        assert_eq!(clean_title("<command-name>/loop</command-name> <command-args>5m check it</command-args>"), "/loop 5m check it");
        assert_eq!(clean_title("Fix <b>x</b> if a < b"), "Fix x if a < b");
    }
    #[test]
    fn paths_with_lines() {
        assert_eq!(split_line("src/a.rs:12:5"), ("src/a.rs".into(), Some(12)));
        assert_eq!(split_line("C:\\a\\b.txt"), ("C:\\a\\b.txt".into(), None));
        assert_eq!(split_line("C:\\a\\b.txt:7"), ("C:\\a\\b.txt".into(), Some(7)));
    }
    #[test]
    fn the_chat_stands_in_for_a_starting_terminal() {
        use Early::*;
        assert_eq!(Not.next(false, false, false, false), Not);
        assert_eq!(Not.next(false, false, true, false), Shown);
        assert_eq!(Not.next(true, false, true, false), Skip, "a quick start goes straight to the terminal");
        assert_eq!(Shown.next(false, false, true, false), Shown);
        assert_eq!(Shown.next(true, false, true, true), Shown, "stays while a message is being written");
        assert_eq!((Shown.next(true, false, true, false), Shown.next(true, true, true, true)), (Skip, Skip));
    }
    #[test]
    fn slides() {
        let mut w = Swipe { from: None, dir: 1., ran: 0., last: Instant::now() - Duration::from_secs(5) };
        assert_eq!(w.away(), 1.);
        assert!(w.step() && w.ran <= 24., "one slow picture does not skip the slide");
        w.ran = SWIPE;
        assert!(!w.step() && w.away() == 0.);
        assert_eq!(Mode::Split.panes(), (Some(Mode::Terminal), true));
        assert_eq!((Mode::Chat as u8, Mode::Code as u8), (0, 3));
    }
    #[test]
    fn model_names() {
        assert_eq!(model_name("claude-opus-5-6[1m]"), "opus 5.6");
        assert_eq!(model_name("claude-haiku-5-5-20260901"), "haiku 5.5");
        assert_eq!(model_name("Opus 5.6"), "Opus 5.6");
    }
    #[test]
    fn screens() {
        let v = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
        let rule = "─".repeat(60);
        let ready = v(&format!("hi\n{rule}\n❯ hello there\n{rule}\n  ? for shortcuts"));
        assert_eq!(screen_state(&ready), Screen::Ready);
        assert_eq!(typed_text(&ready), "hello there");
        assert_eq!(screen_state(&v("loading")), Screen::Starting);
        assert_eq!(screen_state(&v("Do you trust?\n❯ No, exit\n  Yes\nenter to confirm · esc to cancel")), Screen::Asking);
        assert!(is_rule(&format!("{} My session ─", "─".repeat(40))));
        assert!(!is_rule("── a sentence with a dash in front of it"));
    }
}
